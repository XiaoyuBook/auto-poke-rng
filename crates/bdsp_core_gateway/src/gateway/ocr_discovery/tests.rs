use super::*;

#[test]
fn fresh_ocr_directory_reports_all_missing_assets_and_uses_chinese_resource_path() {
    let path = std::env::temp_dir().join(format!("bdsp-ocr-discovery-{}", std::process::id()));
    let _ = fs::remove_dir_all(&path);
    let writable = path.join("新用户");
    let resources = path.join("应用资源");
    let exe = path.join("程序目录");
    fs::create_dir_all(&writable).unwrap();
    let roots = [&writable, &resources, &exe].map(PathBuf::as_path);
    let logs = LogHub::new(10);
    assert!(
        discover_ocr::<()>(roots.into_iter(), &logs, |_| panic!(
            "缺失文件时不得启动运行时"
        ))
        .is_none()
    );
    let entries = logs.query(Default::default()).entries;
    let diagnostic = &entries.last().unwrap().message.summary;
    for name in ["det.onnx", "rec.onnx", "dict.txt", OCR_RUNTIME_NAME] {
        assert!(diagnostic.contains(name), "{diagnostic}");
    }
    assert!(diagnostic.contains("新用户"));
    for root in [&writable, &resources] {
        fs::create_dir_all(root.join("ocr")).unwrap();
        for name in ["det.onnx", "rec.onnx", "dict.txt", OCR_RUNTIME_NAME] {
            fs::write(root.join("ocr").join(name), "fixture").unwrap();
        }
    }
    fs::write(writable.join("ocr/det.onnx"), []).unwrap();
    let selected = discover_ocr(roots.into_iter(), &logs, |dir| Ok(dir.to_path_buf())).unwrap();
    assert_eq!(selected, resources.join("ocr"));
    assert!(
        logs.query(Default::default())
            .entries
            .last()
            .unwrap()
            .message
            .summary
            .contains("det.onnx 空文件")
    );
    fs::write(writable.join("ocr/det.onnx"), "fixture").unwrap();
    let selected = discover_ocr(roots.into_iter(), &logs, |dir| {
        if dir.starts_with(&writable) {
            Err("rec.onnx 损坏".into())
        } else {
            Ok(dir.to_path_buf())
        }
    })
    .unwrap();
    assert_eq!(selected, resources.join("ocr"));
    assert!(
        logs.query(Default::default())
            .entries
            .last()
            .unwrap()
            .message
            .summary
            .contains("rec.onnx 损坏")
    );
    fs::remove_dir_all(path).unwrap();
}

#[cfg(windows)]
#[test]
fn windows_verbatim_and_plain_ocr_roots_deduplicate_in_diagnostics() {
    let path = std::env::temp_dir().join(format!("bdsp-ocr-verbatim-dedup-{}", std::process::id()));
    let _ = fs::remove_dir_all(&path);
    let plain = path.join("TargetDir");
    let verbatim = PathBuf::from(format!(r"\\?\{}", plain.display()));
    let lower_slash = PathBuf::from(
        plain
            .display()
            .to_string()
            .replace('\\', "/")
            .to_lowercase(),
    );
    let roots = [&verbatim, &plain, &lower_slash].map(PathBuf::as_path);
    let logs = LogHub::new(10);
    assert!(
        discover_ocr::<()>(roots.into_iter(), &logs, |_| panic!(
            "缺失文件时不得启动运行时"
        ))
        .is_none()
    );
    let entries = logs.query(Default::default()).entries;
    let diagnostic = &entries.last().unwrap().message.summary;
    let expected_dir = plain.join("ocr").display().to_string();
    assert!(!diagnostic.contains(r"\\?\"), "{diagnostic}");
    assert_eq!(diagnostic.matches(&expected_dir).count(), 1, "{diagnostic}");
}
