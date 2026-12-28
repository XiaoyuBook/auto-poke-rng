//! 火红／叶绿原生流程内置的去重 PNG 识图库与集中式物种名称映射。
//!
//! 资产来自已验签的 0.0.3 脚本包 `ImgLabel/`（仅含去重纯 PNG 与最小元数据，不含 `.IL` / `.ecs` 原文），
//! 本模块不依赖 `ecs_assets` 或 `vision_ops`，便于后续 P5 剥离旧脚本入口时零改动复用。

#[rustfmt::skip]
mod catalog;

use frlg_rng::data;

/// 内置图库对应的上游脚本包版本。
pub const SOURCE_VERSION: &str = "0.0.3";

/// 0.0.3 `ImgLabel/` 经 [`crate::package::verify_labels`] 核验的整库 SHA-256。
pub const SOURCE_LABELS_SHA256: &str =
    "e2ea2537bca62ef97ef27c53a36b82cdb4e144a694ea16836e2e7e853fbc0303";

/// Issue #10 P2 核心标签数（不含 P10 前过渡标签 `时差检测`）。
pub const CORE_LABEL_COUNT: usize = 779;

/// 当前内置标签总数（779 核心 + 1 过渡 `时差检测`）。
pub const TOTAL_LABEL_COUNT: usize = 780;

/// 当前内容去重后的内置纯 PNG 图像总数。
pub const UNIQUE_IMAGE_COUNT: usize = 504;

/// 单条内置识图标签元数据与静态 PNG 字节切片。
///
/// `area` 单位为 1920×1080 源画面像素 `[x, y, width, height]`，
/// `method` 为伊机控 1.6.4a 匹配算法编号。
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct BuiltinLabel {
    pub name: &'static str,
    pub method: i32,
    pub area: [i32; 4],
    pub image_file: &'static str,
    pub image_sha256: &'static str,
    pub transitional: bool,
    pub bytes: &'static [u8],
}

/// 返回全部编译内置的去重 PNG 识图标签（按标签名 UTF-8 序稳定排列）。
pub fn builtin_labels() -> &'static [BuiltinLabel] {
    &catalog::BUILTIN_LABELS
}

/// 按名称查找内置标签（二分查找，时间复杂度 O(log n)）。
pub fn find_label(name: &str) -> Option<&'static BuiltinLabel> {
    catalog::BUILTIN_LABELS
        .binary_search_by_key(&name, |item| item.name)
        .ok()
        .map(|index| &catalog::BUILTIN_LABELS[index])
}

/// 将物种全国图鉴编号按字符位映射为内置名称识别标签（R.3 单一事实源）。
///
/// - 英文大小写字母 `A`–`Z` 映射为 `抓捕名称第{:02}位_{CH}`；
/// - 尼多兰（29）的 `♀` 映射为 `抓捕名称第{:02}位_母`，尼多朗（32）的 `♂` 映射为 `抓捕名称第{:02}位_公`；
/// - 含未内置字符的物种（例如 250 凤王 `Ho-Oh` 的 `'-'`）或未知图鉴编号返回明确错误，禁止近似替换。
pub fn species_name_labels(species_id: u16) -> Result<Vec<String>, String> {
    let names = data::species_names();
    let Some(&raw_name) = names
        .get(usize::from(species_id))
        .filter(|_| species_id > 0)
    else {
        return Err(format!("不支持的物种图鉴编号：{species_id}"));
    };
    let mut labels = Vec::with_capacity(raw_name.chars().count());
    for (index, ch) in raw_name.chars().enumerate() {
        let pos = index + 1;
        let suffix = match ch {
            'a'..='z' | 'A'..='Z' => {
                let upper = ch.to_ascii_uppercase();
                format!("{upper}")
            }
            // Issue #10 P2：0.0.3 将尼多兰(29) ♀ 与尼多朗(32) ♂ 存为第 08 位「母」「公」标签。
            '♀' => "母".to_owned(),
            '♂' => "公".to_owned(),
            // Issue #10 P2 / R.5：凤王(250) 含 '-' 尚无实机截图，补齐前在首个控制器输入前明确拒绝。
            other => {
                return Err(format!(
                    "物种 {raw_name} ({species_id}) 暂不支持：缺少字符 '{other}' 的内置识图标签和精灵图，须在战斗画面截取"
                ));
            }
        };
        labels.push(format!("抓捕名称第{pos:02}位_{suffix}"));
    }
    Ok(labels)
}

/// 校验物种是否已具备完整的内置名称识别支持（R.5：在首个控制器输入前拒绝凤王等未支持物种）。
pub fn is_supported_species(species_id: u16) -> Result<(), String> {
    species_name_labels(species_id).map(|_| ())
}
