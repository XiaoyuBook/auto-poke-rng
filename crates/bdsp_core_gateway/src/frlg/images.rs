//! FRLG-01：把本机已有的 .IL 解析成只含区域、算子和原图的本地库。运行只读这份快照。
use super::{GatewayError, check_label_bytes, init::Template};
use base64::{Engine, engine::general_purpose::STANDARD};
use ecs_assets::{ImageLabel, atomic_write_bytes, is_link};
use frlg_automation::package::{MAX_SCRIPT_FILE_BYTES, image_label_files};
use serde::{Deserialize, Serialize};
use std::{
    collections::{BTreeMap, HashMap},
    fs,
    io::Read,
    path::Path,
};

const SIGNATURE: &[u8] = b"FRLG-IMAGES-1\n";
pub(super) const FILE: &str = "images.frlg";
// 0.0.3 的完整索引和去重图像约 8.2 MiB。导入与读取对整库使用同一容量，避免损坏的文件耗尽内存。
const MAX_LIBRARY: u64 = 128 * 1024 * 1024;

#[derive(Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
struct Entry {
    method: i32,
    area: [i32; 4],
    start: usize,
    end: usize,
}

pub(super) struct Images {
    index: BTreeMap<String, Entry>,
    data: Vec<u8>,
}

fn invalid(reason: impl ToString) -> GatewayError {
    GatewayError::coded("IMAGES_INVALID", reason.to_string())
}

// 已验证的 0.0.3 标签按文件名排序、去重后生成的本机库摘要，同样适用于已有快照。
fn verified_library(digest: &[u8]) -> Result<(), GatewayError> {
    const EXPECTED: [u8; 32] = [
        0x02, 0x33, 0x50, 0x0d, 0xc2, 0x96, 0xfb, 0x7f, 0x19, 0x45, 0x2d, 0xd0, 0x87, 0x56, 0xea,
        0x03, 0x65, 0xdd, 0xcc, 0xc6, 0x3e, 0x57, 0x12, 0x4d, 0xe5, 0x9d, 0xc7, 0xe3, 0x23, 0x3e,
        0x92, 0x30,
    ];
    if digest != EXPECTED {
        return Err(invalid("识图库与 0.0.3 不符，请重新导入完整的 ImgLabel"));
    }
    Ok(())
}

impl Images {
    // FR-66：仅列出 ImgLabel 直接子级。文件名是流程使用的标识，内部 name 可能是别名。
    pub(super) fn import(source: &Path, directory: &Path) -> Result<(usize, usize), GatewayError> {
        frlg_automation::package::verify_labels(source).map_err(invalid)?;
        let files = image_label_files(source).map_err(invalid)?;
        let mut index = BTreeMap::new();
        let mut unique = HashMap::new();
        let mut data = Vec::new();
        for path in files {
            let name = path
                .file_stem()
                .and_then(|s| s.to_str())
                .ok_or_else(|| invalid("图像名无效"))?;
            let mut input = Vec::new();
            fs::File::open(&path)
                .map_err(invalid)?
                .take(MAX_SCRIPT_FILE_BYTES + 1)
                .read_to_end(&mut input)
                .map_err(invalid)?;
            if input.len() as u64 > MAX_SCRIPT_FILE_BYTES {
                return Err(invalid(format!("图像标签 {name} 过大")));
            }
            let mut label =
                ImageLabel::decode(&input).map_err(|e| invalid(format!("{name}：{e}")))?;
            label.image_base64.retain(|ch| !ch.is_ascii_whitespace());
            let raw = STANDARD
                .decode(&label.image_base64)
                .map_err(|_| invalid(format!("{name} 的图像编码无效")))?;
            if check_label_bytes(name, &label, Some(&raw))
                .map_err(invalid)?
                .is_none()
            {
                return Err(invalid(format!("文字标签 {name} 不能作为图像导入")));
            }
            let raw_len = raw.len();
            let start = if let Some(&existing) = unique.get(&raw) {
                existing
            } else {
                let offset = data.len();
                if (offset + raw_len) as u64 > MAX_LIBRARY {
                    return Err(invalid("本机识图库超过 128 MiB"));
                }
                data.extend_from_slice(&raw);
                unique.insert(raw, offset);
                offset
            };
            let entry = Entry {
                method: label.search_method,
                area: [
                    label.range_x,
                    label.range_y,
                    label.range_width,
                    label.range_height,
                ],
                start,
                end: start + raw_len,
            };
            if index.insert(name.to_owned(), entry).is_some() {
                return Err(invalid(format!("图像名重复：{name}")));
            }
        }
        if index.is_empty() {
            return Err(invalid("请指定含有 .IL 文件的 ImgLabel 目录或其上级目录"));
        }
        let images = Self { index, data };
        // CFG.2：完成全量解码和所用路线的名称检查之后才原子替换。运行中的图像独立于磁盘。
        super::native::validate_images(&images).map_err(invalid)?;
        let mut encoded = SIGNATURE.to_vec();
        let start = encoded.len() + 32;
        encoded.resize(start, 0);
        serde_json::to_writer(&mut encoded, &images.index).map_err(invalid)?;
        encoded.push(b'\n');
        encoded.extend_from_slice(&images.data);
        if encoded.len() as u64 > MAX_LIBRARY {
            return Err(invalid("本机识图库超过 128 MiB"));
        }
        let digest = frlg_automation::content_digest(&encoded[start..]);
        // FR-72：验证实际导入字节，防止标签在核对来源与读取之间被替换。
        verified_library(&digest)?;
        encoded[SIGNATURE.len()..start].copy_from_slice(&digest);
        fs::create_dir_all(directory).map_err(invalid)?;
        atomic_write_bytes(directory.join(FILE), &encoded).map_err(invalid)?;
        Ok((images.index.len(), unique.len()))
    }

    pub(super) fn load(directory: &Path) -> Result<Self, GatewayError> {
        let path = directory.join(FILE);
        let meta = fs::symlink_metadata(&path).map_err(|e| {
            if e.kind() == std::io::ErrorKind::NotFound {
                invalid("请先导入一次火叶识图资源")
            } else {
                invalid(e)
            }
        })?;
        if is_link(&meta) || !meta.is_file() {
            return Err(invalid("识图库必须是本机普通文件"));
        }
        let mut encoded = Vec::new();
        fs::File::open(path)
            .map_err(invalid)?
            .take(MAX_LIBRARY + 1)
            .read_to_end(&mut encoded)
            .map_err(invalid)?;
        if encoded.len() as u64 > MAX_LIBRARY {
            return Err(invalid("本机识图库超过 128 MiB"));
        }
        let images = Self::decode(&encoded).map_err(invalid)?;
        verified_library(&encoded[SIGNATURE.len()..SIGNATURE.len() + 32])?;
        Ok(images)
    }

    fn decode(encoded: &[u8]) -> Result<Self, String> {
        let invalid = "识图库格式有误，请重新导入";
        let payload = encoded.strip_prefix(SIGNATURE).ok_or(invalid)?;
        let (expected, body) = payload.split_at_checked(32).ok_or(invalid)?;
        if frlg_automation::content_digest(body) != expected {
            return Err("识图库校验失败，请重新导入".into());
        }
        let split = body.iter().position(|x| *x == b'\n').ok_or(invalid)?;
        let index: BTreeMap<String, Entry> =
            serde_json::from_slice(&body[..split]).map_err(|_| invalid)?;
        let data = &body[split + 1..];
        if index.is_empty()
            || index.values().any(|v| {
                v.start >= v.end
                    || v.end > data.len()
                    || (v.end - v.start) as u64 > MAX_SCRIPT_FILE_BYTES
            })
        {
            return Err(invalid.into());
        }
        Ok(Self {
            index,
            data: data.to_vec(),
        })
    }

    pub(super) fn contains(&self, key: &str) -> bool {
        self.index.contains_key(key)
    }

    pub(super) fn names(&self) -> impl Iterator<Item = &str> {
        self.index.keys().map(String::as_str)
    }

    pub(super) fn template(&self, name: &str) -> Result<Template, String> {
        let entry = self
            .index
            .get(name)
            .ok_or_else(|| format!("识图库缺少 {name}"))?;
        let [x, y, w, h] = entry.area;
        let label = ImageLabel {
            name: name.to_string(),
            search_method: entry.method,
            image_base64: String::new(),
            range_x: x,
            range_y: y,
            range_width: w,
            range_height: h,
            target_x: x,
            target_y: y,
            target_width: w,
            target_height: h,
            extra: Default::default(),
        };
        Template::from_label(name, &label, Some(&self.data[entry.start..entry.end]))
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use vision_ops::pixel::{RgbaImage, encode_png};

    fn fixture(area: [i32; 4], method: i32, alpha: u8, delta: i32) -> Vec<u8> {
        let png =
            encode_png(&RgbaImage::new(2, 1, vec![111, 22, 33, alpha, 15, 35, 94, 0]).unwrap())
                .unwrap();
        let entry = Entry {
            area,
            method,
            start: 0,
            end: png.len().saturating_add_signed(delta as isize),
        };
        let mut body = serde_json::to_vec(&BTreeMap::from([("图像", entry)])).unwrap();
        body.push(b'\n');
        body.extend(png);
        [SIGNATURE, &frlg_automation::content_digest(&body), &body].concat()
    }

    // CFG.2：任一处截断或损坏都在读库时拒绝；包括合法文件头之后的索引和图像末尾。
    #[test]
    fn damaged_snapshot_is_not_a_template() {
        let bytes = fixture([0, 0, 2, 1], 14, 255, 0);
        assert!(Images::decode(&bytes).unwrap().template("图像").is_ok());
        for i in 0..bytes.len() {
            assert!(Images::decode(&bytes[..i]).is_err(), "{i}");
            let mut damaged = bytes.clone();
            damaged[i] ^= 1;
            assert!(Images::decode(&damaged).is_err(), "{i}");
        }
        for delta in [-500, 1, 1500] {
            let images = Images::decode(&fixture([0, 0, 2, 1], 14, 255, delta));
            assert!(images.is_err());
        }
    }

    // FR-50：本地库与 ECS 必须共用边界、模板尺寸、方法与透明像素规则。
    #[test]
    fn local_images_recheck_range_and_alpha() {
        for area in [
            [0, 0, 2, 1],
            [1918, 1079, 2, 1],
            [0, 0, 1, 1],
            [1919, 1079, 2, 1],
            [0, -1, 3, 2],
            [0, 0, i32::MAX, 1],
        ] {
            for method in [1, 14, 107, -1] {
                for alpha in [0, 255] {
                    let images = Images::decode(&fixture(area, method, alpha, 0)).unwrap();
                    let valid = area[2] == 2
                        && area[0] <= 1918
                        && (method == 1 || (method == 14 && alpha == 255));
                    assert_eq!(
                        images.template("图像").is_ok(),
                        valid,
                        "{area:?} {method} {alpha}"
                    );
                }
            }
        }
    }
}
