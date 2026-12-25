//! 用户安装的 2.0 脚本包与生成工程的读取。
//!
//! 原版运行在伊机控 1.6.4a 上，入口所在目录 `lib/` 下的全部 `.ecs` 按不区分大小写的文件名顺序
//! 自动加载，`ImgLabel/` 下的 `.IL` 是搜图标签。这里按同样的规则组装成 [`ScriptBundle`]。

use std::{
    fs, io,
    path::{Path, PathBuf},
};

use ecs_assets::{ScriptBundle, ScriptRepository, TextDocument, is_link};
use serde::Serialize;
use sha2::{Digest, Sha256};

use crate::project::Entry;

/// 读取不跟随链接的元数据；符号链接或目录联接点直接拒绝（FR-29）。
///
/// 指纹、文件数与生成、加载必须看同一批真实文件。跟随链接复制或加载会让包外文件绕过
/// 33 文件与 0.0.3 指纹校验，所以检查、复制与加载共用这一处判断。
pub(crate) fn no_link(path: &Path) -> io::Result<fs::Metadata> {
    let meta = fs::symlink_metadata(path)?;
    if is_link(&meta) {
        return Err(io::Error::new(
            io::ErrorKind::PermissionDenied,
            format!("脚本包含符号链接或目录联接点：{}", path.display()),
        ));
    }
    Ok(meta)
}

/// 目录下（含子目录）第一个符号链接或目录联接点。
fn find_link(dir: &Path) -> io::Result<Option<PathBuf>> {
    let mut pending = vec![dir.to_path_buf()];
    while let Some(dir) = pending.pop() {
        if is_link(&fs::symlink_metadata(&dir)?) {
            return Ok(Some(dir));
        }
        for entry in fs::read_dir(&dir)? {
            let path = entry?.path();
            let meta = fs::symlink_metadata(&path)?;
            if is_link(&meta) {
                return Ok(Some(path));
            }
            if meta.is_dir() {
                pending.push(path);
            }
        }
    }
    Ok(None)
}

/// 脚本包检查结果，供界面在生成前提示缺失项。
#[derive(Clone, Debug, PartialEq, Eq, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct PackageInfo {
    pub dir: String,
    /// 两个入口是否存在，顺序为正式版、时间轴版。
    pub formal: bool,
    pub timeline: bool,
    pub libraries: usize,
    pub labels: usize,
    /// 无法使用时的原因，`None` 表示可以生成工程。
    pub problem: Option<String>,
}

/// 检查脚本包目录。只读取文件名，不解析脚本。
pub fn inspect_package(dir: &Path) -> PackageInfo {
    // 只数真正的文件（同名目录不算）；目录不存在记 0，其他读取错误如实报告，不当成“缺少”（FR-42）。
    let count = |name: &str, ext: &str| -> Result<usize, String> {
        let read = |error: io::Error| format!("读取 {name} 目录失败：{error}");
        let entries = match fs::read_dir(dir.join(name)) {
            Ok(entries) => entries,
            Err(error) if error.kind() == io::ErrorKind::NotFound => return Ok(0),
            Err(error) => return Err(read(error)),
        };
        let mut n = 0;
        for entry in entries {
            let entry = entry.map_err(read)?;
            let path = entry.path();
            if path
                .extension()
                .and_then(|e| e.to_str())
                .is_some_and(|e| e.eq_ignore_ascii_case(ext))
                && fs::symlink_metadata(&path).map_err(read)?.is_file()
            {
                n += 1;
            }
        }
        Ok(n)
    };
    let formal = dir.join(Entry::Formal.file_name()).is_file();
    let timeline = dir.join(Entry::Timeline.file_name()).is_file();
    let (libraries, library_error) = match count("lib", "ecs") {
        Ok(n) => (n, None),
        Err(error) => (0, Some(error)),
    };
    let (labels, label_error) = match count("ImgLabel", "IL") {
        Ok(n) => (n, None),
        Err(error) => (0, Some(error)),
    };
    let link = [
        dir.join("lib"),
        dir.join("ImgLabel"),
        dir.join(Entry::Formal.file_name()),
        dir.join(Entry::Timeline.file_name()),
    ]
    .iter()
    .filter(|path| fs::symlink_metadata(path).is_ok())
    .find_map(|path| find_link(path).ok().flatten());
    let problem = if !dir.is_dir() {
        Some("脚本包目录不存在".to_owned())
    } else if let Some(link) = link {
        Some(format!("脚本包含符号链接或目录联接点：{}", link.display()))
    } else if let Some(error) = library_error.or(label_error) {
        Some(error)
    } else if !formal && !timeline {
        Some("目录中没有 2.0 入口脚本".to_owned())
    } else if libraries == 0 {
        Some("脚本包缺少 lib 目录或其中没有 .ecs".to_owned())
    } else if labels == 0 {
        Some("脚本包缺少 ImgLabel 目录或其中没有 .IL".to_owned())
    } else {
        None
    };
    PackageInfo {
        dir: dir.display().to_string(),
        formal,
        timeline,
        libraries,
        labels,
        problem,
    }
}

/// 原版生成器要求的主脚本与 `lib` 文件数（两个入口加 31 个库，见 frlg-auto-rng `5a5383f`
/// `EXPECTED_SCRIPT_FILE_COUNT`）。数量不符说明不是本应用对齐的 2.0 版本，拒绝生成。
pub const EXPECTED_SCRIPT_FILE_COUNT: usize = 33;

/// 计入指纹的单个文件上限。0.0.3 最大的文件不到 1 MB；超过上限说明不是脚本包，不再读下去。
pub const MAX_SCRIPT_FILE_BYTES: u64 = 16 * 1024 * 1024;

/// 已核对的脚本指纹与对应脚本包版本。网关拒绝未登记版本及与标签不配套的版本。
pub const KNOWN_SCRIPT_CORPORA: &[(&str, &str)] = &[(
    "b4bef3a3fe178bb37eb6b66adada6bd1113a8f81d4efb8248143b1a62062f2e7",
    "0.0.3",
)];

/// 主脚本与 `lib` 的指纹（原版 `inspect_script_corpus`）。
#[derive(Clone, Debug, PartialEq, Eq, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct ScriptCorpus {
    pub count: usize,
    pub bytes: u64,
    pub sha256: String,
    /// 指纹已登记时的脚本包版本。
    pub version: Option<&'static str>,
}

/// 按原版规则计算指纹：先是两个入口，再是 `lib` 下除 `seed_backup` 以外的全部文件
/// （按相对路径排序）；每个文件依次写入名称长度（4 字节大端）、名称、内容长度（8 字节大端）、内容。
pub fn script_corpus(dir: &Path) -> io::Result<ScriptCorpus> {
    let mut files: Vec<(String, PathBuf)> = [Entry::Formal, Entry::Timeline]
        .iter()
        .map(|entry| (entry.file_name().to_owned(), dir.join(entry.file_name())))
        .collect();
    for (_, path) in &files {
        no_link(path)?;
    }
    let lib = dir.join("lib");
    no_link(&lib)?;
    let mut libraries = Vec::new();
    collect_files(&lib, &lib, &mut libraries)?;
    libraries.retain(|(parts, _)| parts.first().is_none_or(|first| first != "seed_backup"));
    // Python 的 Path 排序逐段比较。
    libraries.sort();
    files.extend(
        libraries
            .into_iter()
            .map(|(parts, path)| (format!("lib/{}", parts.join("/")), path)),
    );
    let (sha256, bytes) = files_digest(&files)?;
    let version = KNOWN_SCRIPT_CORPORA
        .iter()
        .find(|(known, _)| *known == sha256)
        .map(|(_, version)| *version);
    // 测试包与真实入口的编译能力不同，仅测试工具链登记完整的固定样本。
    #[cfg(feature = "testkit")]
    let version = version.or_else(|| {
        (sha256 == "832ec9d597833292d56898c17d13a80e153715528f18bb46662c9516c6991bc0")
            .then_some("testkit")
    });
    Ok(ScriptCorpus {
        count: files.len(),
        bytes,
        sha256,
        version,
    })
}

/// FR-72：按固定顺序核对 0.0.3 标签的相对文件名、字节长度和完整内容。
/// 参数为 ImgLabel 或其上级目录，任意额外、缺失或被替换的标签均拒绝。
pub fn verify_labels(source: &Path) -> Result<&'static str, String> {
    let files = image_label_files(source)
        .map_err(|e| e.to_string())?
        .into_iter()
        .map(|path| {
            let name = path
                .file_name()
                .and_then(|n| n.to_str())
                .ok_or("标签文件名无效")?;
            Ok((format!("ImgLabel/{name}"), path))
        })
        .collect::<Result<Vec<_>, String>>()?;
    let (digest, _) = files_digest(&files).map_err(|e| e.to_string())?;
    if digest == "e2ea2537bca62ef97ef27c53a36b82cdb4e144a694ea16836e2e7e853fbc0303" {
        return Ok("0.0.3");
    }
    #[cfg(feature = "testkit")]
    if digest == "bbc6ce74ffe5f60f40d2a9c6a84de5ff2055048f485391238223ab11388610af" {
        return Ok("testkit");
    }
    Err("ImgLabel 标签内容与 0.0.3 不符，请重新解压完整脚本包".into())
}

fn files_digest(files: &[(String, PathBuf)]) -> io::Result<(String, u64)> {
    let mut digest = Sha256::new();
    let mut bytes = 0u64;
    for (name, path) in files {
        // 边读边算，不把整个文件读进内存；长度先写入，读到的字节数须与之相同（FR-42）。
        let mut file = fs::File::open(path)?;
        let len = file.metadata()?.len();
        if len > MAX_SCRIPT_FILE_BYTES {
            return Err(io::Error::new(
                io::ErrorKind::InvalidData,
                format!("脚本文件过大（{len} 字节）：{name}"),
            ));
        }
        digest.update((name.len() as u32).to_be_bytes());
        digest.update(name.as_bytes());
        digest.update(len.to_be_bytes());
        let mut read = 0u64;
        let mut buffer = [0u8; 64 * 1024];
        let mut limited = io::Read::take(&mut file, len);
        loop {
            let n = io::Read::read(&mut limited, &mut buffer)?;
            if n == 0 {
                break;
            }
            digest.update(&buffer[..n]);
            read += n as u64;
        }
        if read != len {
            return Err(io::Error::new(
                io::ErrorKind::UnexpectedEof,
                format!("脚本文件在读取时发生变化：{name}"),
            ));
        }
        bytes += len;
    }
    Ok((crate::hex(&digest.finalize()), bytes))
}

fn collect_files(root: &Path, dir: &Path, out: &mut Vec<(Vec<String>, PathBuf)>) -> io::Result<()> {
    for entry in fs::read_dir(dir)? {
        let path = entry?.path();
        let meta = no_link(&path)?;
        if meta.is_dir() {
            collect_files(root, &path, out)?;
        } else if meta.is_file() {
            let parts = path
                .strip_prefix(root)
                .expect("目录项在根目录下")
                .components()
                .map(|part| part.as_os_str().to_string_lossy().into_owned())
                .collect();
            out.push((parts, path));
        }
    }
    Ok(())
}

/// 按伊机控 1.6.4a 的加载规则把工程目录组装为脚本包：入口为 `main.ecs`，
/// `lib/*.ecs` 按不区分大小写的文件名排序作为库，`ImgLabel/*.IL` 作为标签。
pub fn load_bundle(project_dir: &Path, entry: &str) -> io::Result<ScriptBundle> {
    // 生成的工程不提供覆盖层；指向不存在的目录即只读原工程。
    let repository = ScriptRepository::new(project_dir, project_dir.join(".no-overrides"));
    let mut bundle = repository.bundle(entry)?;
    let lib = project_dir.join("lib");
    no_link(&lib)?;
    let mut libraries = Vec::new();
    for entry in fs::read_dir(&lib)? {
        let path = entry?.path();
        // 链接一律拒绝，不能借它加载未经指纹校验的包外脚本（FR-29）。
        if no_link(&path)?.is_file()
            && path
                .extension()
                .and_then(|e| e.to_str())
                .is_some_and(|e| e.eq_ignore_ascii_case("ecs"))
        {
            libraries.push(path);
        }
    }
    libraries.sort_by_key(|p| {
        p.file_name()
            .map(|n| n.to_string_lossy().to_lowercase())
            .unwrap_or_default()
    });
    for path in libraries {
        let name = format!(
            "lib/{}",
            path.file_name().expect("目录项有文件名").to_string_lossy()
        );
        // `IMPORT` 已经载入的库不再追加，否则同一份库加载两次（FR-42）。
        if bundle
            .libraries
            .iter()
            .any(|(loaded, _)| loaded.eq_ignore_ascii_case(&name))
        {
            continue;
        }
        // 与主脚本相同的编码检测（UTF-8 或 GB18030，去掉 BOM）。
        bundle.libraries.push((name, TextDocument::read(&path)?));
    }
    Ok(bundle)
}

fn check_file(rel: &Path, path: &Path) -> io::Result<()> {
    let meta = no_link(path)?;
    if meta.len() > MAX_SCRIPT_FILE_BYTES {
        return Err(io::Error::new(
            io::ErrorKind::InvalidData,
            format!("脚本文件过大（{} 字节）：{}", meta.len(), rel.display()),
        ));
    }
    Ok(())
}

/// 列出运行期实际使用的脚本包文件清单 `(包内相对路径, 源绝对路径)`（FR-66、R.3、CFG.5）：
/// - 两个入口文件（存在即纳入）；
/// - `lib/` 下跳过顶层 `seed_backup` 的全部普通文件（与 [`script_corpus`] 口径一致）；
/// - `ImgLabel/` 下仅直接子级 `.IL`（不区分大小写）普通文件（与 `inspect_package` / `labels_in` 一致）。
///
/// 逐项执行 [`no_link`] 防护并统一核对 [`MAX_SCRIPT_FILE_BYTES`] 上限，供包检、资格检查与快照共用，
/// 忽略无关的备份压缩包或子目录。
pub fn runtime_package_files(dir: &Path) -> io::Result<Vec<(PathBuf, PathBuf)>> {
    fn collect_lib(
        root: &Path,
        current: &Path,
        top_level: bool,
        out: &mut Vec<(PathBuf, PathBuf)>,
    ) -> io::Result<()> {
        no_link(current)?;
        for entry in fs::read_dir(current)? {
            let entry = entry?;
            let path = entry.path();
            let meta = no_link(&path)?;
            // 与 `script_corpus` 共用筛选口径（FR-61）：跳过无关的 `lib/seed_backup`。
            if top_level && entry.file_name() == "seed_backup" {
                continue;
            }
            if meta.is_dir() {
                collect_lib(root, &path, false, out)?;
            } else if meta.is_file() {
                let rel = Path::new("lib").join(path.strip_prefix(root).expect("目录项在根目录下"));
                check_file(&rel, &path)?;
                out.push((rel, path));
            }
        }
        Ok(())
    }

    let mut files = Vec::new();
    for entry in [Entry::Formal, Entry::Timeline] {
        let name = entry.file_name();
        let path = dir.join(name);
        match fs::symlink_metadata(&path) {
            Ok(_) => {
                let rel = PathBuf::from(name);
                check_file(&rel, &path)?;
                files.push((rel, path));
            }
            Err(error) if error.kind() == io::ErrorKind::NotFound => {}
            Err(error) => return Err(error),
        }
    }
    let lib = dir.join("lib");
    if !no_link(&lib)?.is_dir() {
        return Err(io::Error::new(
            io::ErrorKind::NotFound,
            "脚本包缺少 lib 目录",
        ));
    }
    collect_lib(&lib, &lib, true, &mut files)?;

    for path in label_files(&dir.join("ImgLabel"))? {
        let rel = Path::new("ImgLabel").join(path.file_name().expect("图像文件名"));
        files.push((rel, path));
    }
    files.sort_by(|a, b| a.0.cmp(&b.0));
    Ok(files)
}

/// 读取 ImgLabel 本身或其上级目录，返回按文件名排序的直接子级 .IL；拒绝链接和超限文件。
/// 图像导入与运行快照使用同一筛选规则。导入阶段无需脚本入口或库。
pub fn image_label_files(source: &Path) -> io::Result<Vec<PathBuf>> {
    no_link(source)?;
    let img_label = if source
        .file_name()
        .is_some_and(|n| n.eq_ignore_ascii_case("ImgLabel"))
    {
        source.to_owned()
    } else {
        source.join("ImgLabel")
    };
    label_files(&img_label)
}

fn label_files(img_label: &Path) -> io::Result<Vec<PathBuf>> {
    let mut files = Vec::new();
    if !no_link(img_label)?.is_dir() {
        return Err(io::Error::new(
            io::ErrorKind::NotFound,
            "脚本包缺少 ImgLabel 目录",
        ));
    }
    // FR-66：仅纳入 ImgLabel 直接子级 `.IL` 文件，与 `inspect_package` / `labels_in` 一致；
    // 忽略无关备份压缩包及子目录，但直接子级符号链接仍由 `inspect_package::find_link` 与 `no_link` 拦截。
    for entry in fs::read_dir(img_label)? {
        let entry = entry?;
        let path = entry.path();
        let meta = no_link(&path)?;
        if meta.is_file()
            && path
                .extension()
                .and_then(|e| e.to_str())
                .is_some_and(|e| e.eq_ignore_ascii_case("IL"))
        {
            let rel = Path::new("ImgLabel").join(entry.file_name());
            check_file(&rel, &path)?;
            files.push(path);
        }
    }
    files.sort();
    Ok(files)
}

/// 将源脚本包的运行文件清单一次性快照到 `dest`（FR-49、FR-61、FR-66）。
/// 共用 [`runtime_package_files`] 的文件筛选、链接防护与单文件上限，并采用有界读取防止复制期间被撑大；
/// 后续包检、补丁、编译与运行均读取此快照。
pub fn snapshot_package(source: &Path, dest: &Path) -> io::Result<()> {
    fn copy_bounded(rel: &Path, from: &Path, to: &Path) -> io::Result<()> {
        let meta = no_link(from)?;
        if meta.len() > MAX_SCRIPT_FILE_BYTES {
            return Err(io::Error::new(
                io::ErrorKind::InvalidData,
                format!("脚本文件过大（{} 字节）：{}", meta.len(), rel.display()),
            ));
        }
        if let Some(parent) = to.parent() {
            fs::create_dir_all(parent)?;
        }
        // 有界读取（最多读 MAX_SCRIPT_FILE_BYTES + 1 字节），防止 TOCTOU 并发把文件撑超上限。
        let file = fs::File::open(from)?;
        let mut reader = io::Read::take(file, MAX_SCRIPT_FILE_BYTES + 1);
        let mut out = fs::File::create(to)?;
        let copied = io::copy(&mut reader, &mut out)?;
        if copied > MAX_SCRIPT_FILE_BYTES {
            drop(out);
            let _ = fs::remove_file(to);
            return Err(io::Error::new(
                io::ErrorKind::InvalidData,
                format!("脚本文件过大（超过 {MAX_SCRIPT_FILE_BYTES} 字节）：{}", rel.display()),
            ));
        }
        Ok(())
    }

    let files = runtime_package_files(source)?;
    fs::create_dir_all(dest.join("lib"))?;
    fs::create_dir_all(dest.join("ImgLabel"))?;
    for (rel, src_path) in files {
        copy_bounded(&rel, &src_path, &dest.join(&rel))?;
    }
    Ok(())
}

#[cfg(test)]
mod tests {
    use super::*;

    /// FR-61：`script_corpus` 与 `snapshot_package` 对非备份文件共用 16 MiB 上限及上限加一边界，
    /// 对 `lib/seed_backup` 一律忽略。
    #[test]
    fn fr61_corpus_and_snapshot_share_size_limit_and_skip_seed_backup() {
        let nanos = std::time::SystemTime::now()
            .duration_since(std::time::UNIX_EPOCH)
            .unwrap()
            .as_nanos();
        let root =
            std::env::temp_dir().join(format!("frlg-pkg-fr61-{}-{nanos}", std::process::id()));
        let src = root.join("src");
        let dst = root.join("dst");
        fs::create_dir_all(src.join("lib/seed_backup")).unwrap();
        fs::create_dir_all(src.join("ImgLabel")).unwrap();
        fs::write(src.join(Entry::Formal.file_name()), "WAIT 1\n").unwrap();
        fs::write(src.join(Entry::Timeline.file_name()), "WAIT 1\n").unwrap();
        fs::write(src.join("ImgLabel/a.IL"), "{}").unwrap();
        let big_backup = src.join("lib/seed_backup/table.bak");
        fs::File::create(&big_backup)
            .unwrap()
            .set_len(MAX_SCRIPT_FILE_BYTES + 1)
            .unwrap();
        // 恰好等于上限：两处都通过。
        let data = src.join("lib/data.bin");
        fs::File::create(&data)
            .unwrap()
            .set_len(MAX_SCRIPT_FILE_BYTES)
            .unwrap();
        assert!(script_corpus(&src).is_ok());
        snapshot_package(&src, &dst).unwrap();
        assert!(!dst.join("lib/seed_backup").exists());
        assert!(dst.join("lib/data.bin").is_file());
        // 上限加一：两处都拒绝。
        fs::File::create(&data)
            .unwrap()
            .set_len(MAX_SCRIPT_FILE_BYTES + 1)
            .unwrap();
        assert!(script_corpus(&src).is_err());
        let _ = fs::remove_dir_all(&dst);
        assert!(snapshot_package(&src, &dst).is_err());
        // FRLG-01：原生校准只读取图像，与旁边脚本库是否可用无关。
        for source in [&src, &src.join("ImgLabel")] {
            assert_eq!(
                image_label_files(source).unwrap(),
                [src.join("ImgLabel/a.IL")]
            );
        }
        let _ = fs::remove_dir_all(&root);
    }

    /// FR-66：ImgLabel 下无关备份文件与子目录不参与运行，超限也不阻断快照且不会被复制；
    /// 必要文件（直接子级 `.IL`）在 16 MiB 上限与上限加一边界上统一判定。
    #[test]
    fn fr66_snapshot_ignores_unrelated_label_backups_and_bounds_direct_il_files() {
        let nanos = std::time::SystemTime::now()
            .duration_since(std::time::UNIX_EPOCH)
            .unwrap()
            .as_nanos();
        let root =
            std::env::temp_dir().join(format!("frlg-pkg-fr66-{}-{nanos}", std::process::id()));
        let src = root.join("src");
        let dst = root.join("dst");
        fs::create_dir_all(src.join("lib")).unwrap();
        fs::create_dir_all(src.join("ImgLabel/backup")).unwrap();
        fs::write(src.join(Entry::Formal.file_name()), "WAIT 1\n").unwrap();
        fs::write(src.join(Entry::Timeline.file_name()), "WAIT 1\n").unwrap();
        fs::write(src.join("lib/a.ecs"), "WAIT 1\n").unwrap();
        // 恰好等于上限的必要标签文件。
        fs::File::create(src.join("ImgLabel/a.IL"))
            .unwrap()
            .set_len(MAX_SCRIPT_FILE_BYTES)
            .unwrap();
        // 最小反例：ImgLabel 下超限无关 ZIP 备份与子目录备份。
        fs::File::create(src.join("ImgLabel/labels-backup.zip"))
            .unwrap()
            .set_len(MAX_SCRIPT_FILE_BYTES + 1)
            .unwrap();
        fs::File::create(src.join("ImgLabel/backup/old.IL"))
            .unwrap()
            .set_len(MAX_SCRIPT_FILE_BYTES + 1)
            .unwrap();
        for source in [&src, &src.join("ImgLabel")] {
            assert_eq!(
                image_label_files(source).unwrap(),
                [src.join("ImgLabel/a.IL")]
            );
        }
        snapshot_package(&src, &dst).unwrap();
        assert!(dst.join("ImgLabel/a.IL").is_file());
        assert!(!dst.join("ImgLabel/labels-backup.zip").exists());
        assert!(!dst.join("ImgLabel/backup").exists());
        // 必要 .IL 文件超限时拒绝。
        fs::File::create(src.join("ImgLabel/a.IL"))
            .unwrap()
            .set_len(MAX_SCRIPT_FILE_BYTES + 1)
            .unwrap();
        let _ = fs::remove_dir_all(&dst);
        assert!(snapshot_package(&src, &dst).is_err());
        for source in [&src, &src.join("ImgLabel")] {
            assert!(image_label_files(source).is_err());
        }
        let _ = fs::remove_dir_all(&root);
    }
}
