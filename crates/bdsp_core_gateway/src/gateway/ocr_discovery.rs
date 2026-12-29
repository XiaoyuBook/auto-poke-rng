//! OCR 资源目录探测、去重和运行库加载。

use super::*;

const OCR_RUNTIME_NAME: &str = if cfg!(target_os = "windows") {
    "onnxruntime.dll"
} else if cfg!(target_os = "macos") {
    "libonnxruntime.dylib"
} else {
    "libonnxruntime.so"
};

pub(super) fn load_ocr<'a>(
    roots: impl Iterator<Item = &'a Path>,
    logs: &LogHub,
) -> Option<Arc<dyn OcrEngine>> {
    #[cfg(all(test, windows))]
    let _probe = super::bench::OcrProbe::start();
    discover_ocr(roots, logs, |dir| {
        OrtPaddleOcrEngine::open(dir, dir.join(OCR_RUNTIME_NAME), OcrBackend::DirectMl)
            .map(|engine| Arc::new(engine) as Arc<dyn OcrEngine>)
            .map_err(|error| error.to_string())
    })
}

fn discover_ocr<'a, T>(
    roots: impl Iterator<Item = &'a Path>,
    logs: &LogHub,
    open: impl Fn(&Path) -> Result<T, String>,
) -> Option<T> {
    let mut checked = Vec::new();
    let mut failures = Vec::new();
    for dir in roots.map(|root| root.join("ocr")) {
        let key = ocr_dir_dedup_key(&dir);
        if checked.contains(&key) {
            continue;
        }
        checked.push(key);
        let display_dir = display_ocr_dir(&dir);
        let errors: Vec<_> = ["det.onnx", "rec.onnx", "dict.txt", OCR_RUNTIME_NAME]
            .into_iter()
            .filter_map(|name| match fs::metadata(dir.join(name)) {
                Ok(info) if info.is_file() && info.len() != 0 => None,
                Ok(_) => Some(format!("{name} 空文件或无效文件")),
                Err(error) => Some(format!("{name}: {error}")),
            })
            .collect();
        let result = if errors.is_empty() {
            open(&dir)
        } else {
            Err(errors.join("，"))
        };
        match result {
            Ok(engine) => {
                if !failures.is_empty() {
                    logs.publish(LogMessage::new(
                        wall_ms(),
                        LogLevel::Warn,
                        "ocr",
                        format!("OCR 已从 {display_dir} 加载；跳过 {}", failures.join("；")),
                    ));
                }
                return Some(engine);
            }
            Err(error) => failures.push(format!("{display_dir}: {error}")),
        }
    }
    logs.publish(LogMessage::new(
        wall_ms(),
        LogLevel::Warn,
        "ocr",
        format!("本地 OCR 不可用；{}", failures.join("；")),
    ));
    None
}

/// 规范化 OCR 候选目录用于去重：
/// Windows 下 Tauri `resource_dir()` 常带 `\\?\` 扩展前缀，而 `current_exe().parent()` 为普通盘符路径，
/// 保持底层文件访问使用原始路径（兼容超长路径），去重和日志展示则归一为同一标准形式，避免重复检查与重复报错。
fn ocr_dir_dedup_key(dir: &Path) -> String {
    #[cfg(windows)]
    {
        normalize_windows_ocr_dir(dir)
            .to_string_lossy()
            .to_lowercase()
    }
    #[cfg(not(windows))]
    {
        dir.components()
            .filter(|component| !matches!(component, std::path::Component::CurDir))
            .collect::<PathBuf>()
            .to_string_lossy()
            .into_owned()
    }
}

fn display_ocr_dir(dir: &Path) -> String {
    #[cfg(windows)]
    {
        normalize_windows_ocr_dir(dir).display().to_string()
    }
    #[cfg(not(windows))]
    {
        dir.display().to_string()
    }
}

#[cfg(windows)]
fn normalize_windows_ocr_dir(dir: &Path) -> PathBuf {
    use std::path::{Component, Prefix};
    let mut components = dir.components().peekable();
    let mut normalized = PathBuf::new();
    if let Some(Component::Prefix(prefix)) = components.peek().copied() {
        components.next();
        let rewritten = match prefix.kind() {
            Prefix::VerbatimDisk(drive) | Prefix::Disk(drive) => {
                if matches!(components.peek(), Some(Component::RootDir)) {
                    components.next();
                    Some(format!("{}:\\", drive as char))
                } else {
                    Some(format!("{}:", drive as char))
                }
            }
            Prefix::VerbatimUNC(server, share) | Prefix::UNC(server, share) => {
                if matches!(components.peek(), Some(Component::RootDir)) {
                    components.next();
                }
                Some(format!(
                    r"\\{}\{}\",
                    server.to_string_lossy(),
                    share.to_string_lossy()
                ))
            }
            _ => None,
        };
        match rewritten {
            Some(base) => normalized.push(base),
            None => normalized.push(prefix.as_os_str()),
        }
    }
    for component in components {
        if !matches!(component, Component::CurDir) {
            normalized.push(component.as_os_str());
        }
    }
    normalized
}

#[cfg(test)]
mod tests;
