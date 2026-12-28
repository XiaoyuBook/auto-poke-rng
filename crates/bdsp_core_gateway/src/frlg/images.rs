//! FRLG-01：火红／叶绿原生流程内置的去重纯 PNG 识图库，运行期不读取磁盘或外部脚本包。
use super::{GatewayError, init::Template};
use ecs_assets::ImageLabel;
use std::{collections::HashMap, sync::OnceLock};

// 整库内存容量上限，与内置去重 PNG 资产核对保持一致。
const MAX_LIBRARY: u64 = 128 * 1024 * 1024;

struct EmbeddedLibrary {
    // R.1 例外：仅缓存编译期不可变 0.0.3 内置标签的解码结果；单一所有者按需初始化，删掉只损失耗时。
    decoded: Vec<OnceLock<Result<Template, String>>>,
}

pub(super) struct Images(&'static EmbeddedLibrary);

fn decode_template(
    name: &str,
    method: i32,
    area: [i32; 4],
    bytes: &[u8],
) -> Result<Template, String> {
    let [x, y, w, h] = area;
    let label = ImageLabel {
        name: name.to_string(),
        search_method: method,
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
    Template::from_label(name, &label, Some(bytes))
}

fn invalid(reason: impl ToString) -> GatewayError {
    GatewayError::coded("IMAGES_INVALID", reason.to_string())
}

impl Images {
    /// 从编译内置的纯 PNG 静态表构造识图库，不读取磁盘或外部脚本包，零别名、零 `.IL` 解码。
    pub(super) fn embedded() -> Result<Self, GatewayError> {
        static CACHE: OnceLock<Result<EmbeddedLibrary, String>> = OnceLock::new();
        let library = CACHE
            .get_or_init(|| {
                let labels = frlg_automation::builtin_images::builtin_labels();
                if labels.is_empty() {
                    return Err("内置识图库为空".into());
                }
                let mut unique = HashMap::new();
                let mut total_bytes: u64 = 0;
                let mut prev: Option<&str> = None;
                for item in labels {
                    if item.bytes.is_empty() {
                        return Err(format!("内置图像 {} 为空", item.name));
                    }
                    if let Some(last) = prev {
                        match last.cmp(item.name) {
                            std::cmp::Ordering::Equal => {
                                return Err(format!("内置图像名重复：{}", item.name));
                            }
                            std::cmp::Ordering::Greater => {
                                return Err(format!("内置图像顺序无效：{}", item.name));
                            }
                            std::cmp::Ordering::Less => {}
                        }
                    }
                    prev = Some(item.name);
                    if unique.insert(item.image_sha256, ()).is_none() {
                        total_bytes += item.bytes.len() as u64;
                        if total_bytes > MAX_LIBRARY {
                            return Err("内置识图库超过 128 MiB".into());
                        }
                    }
                }
                let decoded = (0..labels.len()).map(|_| OnceLock::new()).collect();
                Ok(EmbeddedLibrary { decoded })
            })
            .as_ref()
            .map_err(|reason| invalid(reason.as_str()))?;
        Ok(Self(library))
    }

    pub(super) fn names(&self) -> impl Iterator<Item = &str> {
        frlg_automation::builtin_images::builtin_labels()
            .iter()
            .map(|item| item.name)
    }

    pub(super) fn template(&self, name: &str) -> Result<Template, String> {
        let labels = frlg_automation::builtin_images::builtin_labels();
        let pos = labels
            .binary_search_by_key(&name, |item| item.name)
            .map_err(|_| format!("识图库缺少 {name}"))?;
        let item = &labels[pos];
        self.0.decoded[pos]
            .get_or_init(|| decode_template(item.name, item.method, item.area, item.bytes))
            .clone()
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use frlg_automation::console::Console;
    use vision_ops::pixel::{RgbaImage, encode_png};

    // FR-50：内置模板解码必须复用同一套 1920×1080 区域、模板尺寸、方法与不透明像素约束。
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
                    let png = encode_png(
                        &RgbaImage::new(2, 1, vec![111, 22, 33, alpha, 15, 35, 94, 0]).unwrap(),
                    )
                    .unwrap();
                    let valid = area[2] == 2
                        && area[0] <= 1918
                        && (method == 1 || (method == 14 && alpha == 255));
                    assert_eq!(
                        decode_template("图像", method, area, &png).is_ok(),
                        valid,
                        "{area:?} {method} {alpha}"
                    );
                }
            }
        }
    }

    // Issue #10 P2：无脚本包、无外部导入文件时，内置 780 条标签全部通过 Template::from_label
    // （含 1920×1080 边界、方法编号与方法 14 非空透明遮罩），且关键标签绝非占位副本。
    #[test]
    fn embedded_decodes_all_780_templates_without_external_package() {
        let images = Images::embedded().unwrap();
        let names: Vec<String> = images.names().map(str::to_owned).collect();
        assert_eq!(
            names.len(),
            frlg_automation::builtin_images::TOTAL_LABEL_COUNT
        );
        for name in &names {
            let _tpl = images
                .template(name)
                .unwrap_or_else(|e| panic!("内置标签 {name} 解码失败：{e}"));
        }
        // 核实原生初始化与原生草丛读取器在零外部文件下均可完整加载。
        super::super::native::validate_images(&images).unwrap();
        for console in [Console::Switch2, Console::Switch] {
            for key in frlg_automation::initialization::vision::labels(console) {
                images.template(key).unwrap();
            }
        }
        let decode_raw = |key: &str| {
            let item = frlg_automation::builtin_images::find_label(key).unwrap();
            vision_ops::pixel::decode_image(item.bytes).unwrap()
        };
        let base = decode_raw("001_妙蛙种子");
        for other in [
            "时差检测",
            "野生出现",
            "HOME_BUFFER正确退出_NS2",
            "性格Brave",
            "HP_个位_0",
            "001_妙蛙种子_闪",
        ] {
            let decoded = decode_raw(other);
            assert_ne!(
                decoded.bytes(),
                base.bytes(),
                "{other} 像素不得等同于 001_妙蛙种子"
            );
        }
    }
}
