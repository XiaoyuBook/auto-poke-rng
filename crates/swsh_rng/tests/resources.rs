//! 入库的上游数据必须与登记的来源逐字节相同（`resources/owoow/SOURCE.md`）。

use sha2::{Digest, Sha256};

#[test]
fn upstream_files_match_the_recorded_hashes() {
    let directory = std::path::Path::new(env!("CARGO_MANIFEST_DIR")).join("resources/owoow");
    let source = std::fs::read_to_string(directory.join("SOURCE.md")).unwrap();
    let mut recorded = 0;
    for entry in std::fs::read_dir(&directory).unwrap() {
        let name = entry.unwrap().file_name().into_string().unwrap();
        if name == "SOURCE.md" {
            continue;
        }
        let digest = Sha256::digest(std::fs::read(directory.join(&name)).unwrap());
        let digest: String = digest.iter().map(|byte| format!("{byte:02x}")).collect();
        let row = source
            .lines()
            .find(|line| line.contains(&format!("`{name}`")));
        let row = row.unwrap_or_else(|| panic!("{name} 没有登记"));
        assert!(
            row.contains(&digest),
            "{name} 的内容与登记的哈希不符：{digest}"
        );
        recorded += 1;
    }
    assert_eq!(recorded, 10, "九个 JSON 加许可全文");
}
