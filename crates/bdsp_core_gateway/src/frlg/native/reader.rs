//! FRLG-01：在一个采集帧内比较精灵、性格或整页数字。沿用伊机控 1.6.4a 的分数定义。
use super::super::{
    images::Images,
    init::{self, Template, match_template},
};
use frlg_automation::{
    console::Console,
    flow::{Battle, Flaw, Header, Place, Route, StatItems, Unread, labels, outside},
    initialization::vision,
};
use frlg_rng::data;
use std::collections::{BTreeMap, BTreeSet};
use vision_ops::pixel::ImageView;

const STATS: [&str; 6] = ["HP", "ATK", "DEF", "SPA", "SPD", "SPE"];
const THRESHOLD: i32 = 85;

pub(super) struct Reader {
    route: &'static Route,
    labels: BTreeMap<String, Template>,
    sprites: BTreeMap<u16, String>,
    // FR-85：只汇总当帧实际计算过的标签，独立于识别判定。
    scores: std::cell::RefCell<Option<BTreeMap<String, i32>>>,
}

// 测试用虚拟识图时不载入模板，其余路径都经过 load。
#[cfg(test)]
impl Default for Reader {
    fn default() -> Self {
        Self {
            route: &frlg_automation::flow::ROUTES[0],
            labels: Default::default(),
            sprites: Default::default(),
            scores: Default::default(),
        }
    }
}

// 图像和配置名称都是固定清单。目录只在导入时读取，运行前一次性验证本路线所需的全部标签。
// available 是图库里的全部标签名。
fn needed(
    available: &BTreeSet<&str>,
    route: &Route,
) -> Result<(BTreeSet<String>, BTreeMap<u16, String>), String> {
    let console = Console::for_game(route.game);
    let mut names: BTreeSet<String> = labels(route)
        // #104：图库里没有而路线另有走法的，不载入也能启动，流程用 Port::knows 询问。
        .filter(|label| available.contains(label) || !route.may_lack(label))
        .chain(["野生出现", "公图标", "母图标", "LV_个位_空"])
        .map(str::to_owned)
        .collect();
    for nature in data::NATURES {
        names.insert(format!("性格{nature}"));
    }
    for stat in STATS.into_iter().chain(["LV"]) {
        for digit in 0..=9 {
            names.insert(format!("{stat}_个位_{digit}"));
            if digit > 0 || stat != "LV" {
                names.insert(format!("{stat}_十位_{digit}"));
            }
        }
        if stat != "LV" {
            for digit in 1..=if stat == "HP" { 4 } else { 3 } {
                names.insert(format!("{stat}_百位_{digit}"));
            }
        }
    }
    let mut sprites = BTreeMap::new();
    for id in route.battle_species() {
        let prefix = format!("{id:03}_");
        let mut normal = available
            .iter()
            .copied()
            .filter(|n| n.starts_with(&prefix) && !n.ends_with("_闪"));
        let (Some(key), None) = (normal.next(), normal.next()) else {
            return Err(format!("图鉴 {id} 缺少唯一的普通精灵图"));
        };
        sprites.insert(id, key.to_owned());
        names.insert(key.to_owned());
        names.insert(format!("{key}_闪"));
        // R.3：统一由 builtin_images::species_name_labels 负责逐字符名称映射（含尼多兰/尼多朗与凤王拒绝）。
        for label in frlg_automation::builtin_images::species_name_labels(id)? {
            names.insert(label);
        }
    }
    let missing = names
        .iter()
        .map(String::as_str)
        .find(|key| !available.contains(key))
        .or_else(|| vision::labels(console).find(|key| !available.contains(key)));
    if let Some(key) = missing {
        return Err(format!("缺少识图资源 {key}"));
    }
    Ok((names, sprites))
}

#[cfg(test)]
pub(super) fn validate_images(images: &Images) -> Result<(), String> {
    let available = images.names().collect();
    frlg_automation::flow::ROUTES
        .iter()
        // 凤王缺精灵图和名称图片，启动前即被拒绝，见 each_target_needs_every_one_of_its_labels。
        .filter(|route| route.target.species(route.game) != [250])
        .try_for_each(|route| needed(&available, route).map(|_| ()))
}

impl Reader {
    pub(super) fn load(images: &Images, route: &'static Route) -> Result<Self, String> {
        let (keys, sprites) = needed(&images.names().collect(), route)?;
        let labels = keys
            .into_iter()
            .map(|name| Ok((name.clone(), images.template(&name)?)))
            .collect::<Result<_, String>>()?;
        Ok(Self {
            route,
            labels,
            sprites,
            scores: Default::default(),
        })
    }

    /// 本次载入了这张标签。
    pub(super) fn knows(&self, label: &str) -> bool {
        #[cfg(test)]
        if let Some(known) = crate::frlg::sim::knows(label) {
            return known;
        }
        self.labels.contains_key(label)
    }

    pub(super) fn begin_scores(&self) {
        self.scores.replace(Some(BTreeMap::new()));
    }

    pub(super) fn take_scores(&self) -> BTreeMap<String, i32> {
        self.scores.take().unwrap_or_default()
    }

    pub(super) fn score(
        &self,
        frame: ImageView<'_>,
        name: &str,
        check: impl Fn() -> Result<(), String>,
    ) -> Result<i32, String> {
        #[cfg(test)]
        if let Some(score) = crate::frlg::sim::score(name) {
            return Ok(score);
        }
        let label = self
            .labels
            .get(name)
            .ok_or_else(|| format!("未载入图像 {name}"))?;
        let score = match_template(frame, label, check)?;
        if let Some(scores) = self.scores.borrow_mut().as_mut() {
            scores.insert(name.to_owned(), score);
        }
        Ok(score)
    }

    // FRLG-01：普通或闪光两张图分别保留透明遮罩。精灵胜出仍须核对同帧名称。
    // 低分或并列时等待下一帧，绝不能把无法识别的精灵归作普通。
    pub(super) fn battle(
        &self,
        frame: ImageView<'_>,
        check: impl Fn() -> Result<(), String>,
    ) -> Result<Option<Battle>, String> {
        #[cfg(test)]
        if let Some(battle) = crate::frlg::sim::battle() {
            return Ok(battle);
        }
        recognize_battle(&self.sprites, |key| self.score(frame, key, &check))
    }

    pub(super) fn header(
        &self,
        frame: ImageView<'_>,
        id: u16,
        check: impl Fn() -> Result<(), String>,
    ) -> Result<Option<Header>, String> {
        #[cfg(test)]
        if let Some(header) = crate::frlg::sim::header() {
            return Ok(header);
        }
        let score = |name: &str| self.score(frame, name, &check);
        // H22：淡入中相关度已接近满分，必须在信息页签亮起后才能授权 RIGHT。
        if vision::summary_page(init::thumbnail(frame)?.bytes()) != Some(vision::SummaryPage::Info)
        {
            return Ok(None);
        }
        let mut natures = Vec::new();
        for (index, name) in data::NATURES.iter().enumerate() {
            natures.push((score(&format!("性格{name}"))?, index as u8));
        }
        let Some(nature) = winner(natures) else {
            return Ok(None);
        };
        let gender = match data::personal(id, Some(self.route.game)).gender_ratio {
            255 => 2,
            0 => 0,
            254 => 1,
            _ => match winner([(score("公图标")?, 0), (score("母图标")?, 1)]) {
                Some(v) => v,
                None => return Ok(None),
            },
        };
        let Ok(level) = number("LV", score)? else {
            return Ok(None);
        };
        // 等级是否属于刚得到的个体由流程核对，见 `Flow::read_page`。
        Ok(Some(Header {
            nature,
            gender,
            level: level as u8,
        }))
    }

    // 遇到第一项没读出来就停，见 `Port::stats`。
    pub(super) fn stats(
        &self,
        frame: ImageView<'_>,
        id: u16,
        read: Header,
        check: impl Fn() -> Result<(), String>,
    ) -> Result<Result<[u16; 6], Unread>, String> {
        #[cfg(test)]
        if let Some(stats) = crate::frlg::sim::stats() {
            return Ok(stats);
        }
        if !stats_page(frame)? {
            return Ok(Err(Unread::OtherPage));
        }
        let mut result = [0; 6];
        for (i, stat) in STATS.iter().enumerate() {
            let value = match number(stat, |k| self.score(frame, k, &check))? {
                Ok(value) => value,
                Err(flaw) => return Ok(Err(Unread::Item(i, flaw))),
            };
            if let Some(flaw) = outside(self.route.game, id, read, i, value) {
                return Ok(Err(Unread::Item(i, flaw)));
            }
            result[i] = value;
        }
        Ok(Ok(result))
    }

    // 读完六项，不核对取值范围，见 `Port::stat_items`。
    pub(super) fn items(
        &self,
        frame: ImageView<'_>,
        check: impl Fn() -> Result<(), String>,
    ) -> Result<Option<StatItems>, String> {
        #[cfg(test)]
        if let Some(items) = crate::frlg::sim::stat_items() {
            return Ok(items);
        }
        if !stats_page(frame)? {
            return Ok(None);
        }
        let mut items = [Ok(0); 6];
        for (item, stat) in items.iter_mut().zip(STATS) {
            *item = number(stat, |k| self.score(frame, k, &check))?;
        }
        Ok(Some(items))
    }
}

fn stats_page(frame: ImageView<'_>) -> Result<bool, String> {
    let page = vision::summary_page(init::thumbnail(frame)?.bytes());
    Ok(page == Some(vision::SummaryPage::Stats))
}

fn recognize_battle(
    sprites: &BTreeMap<u16, String>,
    score: impl Fn(&str) -> Result<i32, String>,
) -> Result<Option<Battle>, String> {
    // H19：甜甜香气的蓝色过场能让闪光百变怪图达到 92 分。
    // 只认战斗文字出现且完整物种名与胜出图像一致的帧，普通与闪光都要过此检查。
    if score("野生出现")? < THRESHOLD {
        return Ok(None);
    }
    let mut matches = Vec::new();
    for (&id, name) in sprites {
        let normal = score(name)?;
        let shiny = score(&format!("{name}_闪"))?;
        matches.push((normal.max(shiny), (id, normal, shiny)));
    }
    let Some((id, normal, shiny)) = winner(matches) else {
        return Ok(None);
    };
    if normal == shiny {
        return Ok(None);
    }
    for label in frlg_automation::builtin_images::species_name_labels(id)? {
        if score(&label)? < THRESHOLD {
            return Ok(None);
        }
    }
    Ok(Some(if shiny > normal {
        Battle::Shiny(id)
    } else {
        Battle::Ordinary(id)
    }))
}

// 同一项有多个模板超过阈值时取唯一最高分，完全并列时交给下一张新帧。
fn winner<T>(items: impl IntoIterator<Item = (i32, T)>) -> Option<T> {
    let mut best = THRESHOLD - 1;
    let mut selected = None;
    for (score, value) in items {
        if score > best {
            best = score;
            selected = Some(value)
        } else if score == best {
            selected = None
        }
    }
    selected
}

// 一位数字，读不出来时写明最高分。
fn digit(place: Place, group: &[(i32, u16)]) -> Result<u16, Flaw> {
    let best = group.iter().map(|&(score, _)| score).max().unwrap_or(0);
    winner(group.iter().copied()).ok_or(if best < THRESHOLD {
        Flaw::Low { place, best }
    } else {
        Flaw::Tie { place, score: best }
    })
}

// 等级从左排，最左一格是首位：个位数等级只占这一格，右边一格空白。
// 能力值从右排，不足三位时左边的格子空白。空白只在整组数字都不达标时成立，
// 读错一位得到的数值由等级范围和种族值范围另行排除。
fn number(
    stat: &str,
    score: impl Fn(&str) -> Result<i32, String>,
) -> Result<Result<u16, Flaw>, String> {
    let digits = |place: &str, from: u16, to: u16| -> Result<Vec<_>, String> {
        (from..=to)
            .map(|digit| Ok((score(&format!("{stat}_{place}位_{digit}"))?, digit)))
            .collect()
    };
    let blank = |group: &[(i32, u16)]| group.iter().all(|&(v, _)| v < THRESHOLD);
    if stat == "LV" {
        let first = match digit(Place::Tens, &digits("十", 1, 9)?) {
            Ok(first) => first,
            Err(flaw) => return Ok(Err(flaw)),
        };
        let ones = digits("个", 0, 9)?;
        if blank(&ones) {
            let best = score("LV_个位_空")?;
            let place = Place::Ones;
            return Ok((best >= THRESHOLD)
                .then_some(first)
                .ok_or(Flaw::Low { place, best }));
        }
        return Ok(digit(Place::Ones, &ones).map(|digit| first * 10 + digit));
    }
    let hundreds = digits("百", 1, if stat == "HP" { 4 } else { 3 })?;
    let tens = digits("十", 0, 9)?;
    let mut value = 0;
    for (place, group) in [(Place::Hundreds, hundreds), (Place::Tens, tens)] {
        // 百位有数字时十位不会空白，读不出就等下一帧。
        if value == 0 && blank(&group) {
            continue;
        }
        let digit = match digit(place, &group) {
            Ok(digit) => digit,
            Err(flaw) => return Ok(Err(flaw)),
        };
        // 首位不显示 0。
        if value == 0 && digit == 0 {
            return Ok(Err(Flaw::Zero { place }));
        }
        value = value * 10 + digit;
    }
    Ok(digit(Place::Ones, &digits("个", 0, 9)?).map(|digit| value * 10 + digit))
}

#[cfg(test)]
mod tests;
