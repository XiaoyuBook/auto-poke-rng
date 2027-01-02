//! 剑盾搜索作业：解析前提与筛选条件、后台搜索、分页。

use std::{
    cell::Cell,
    sync::Arc,
    time::{Duration, Instant},
};

use arbiter::{JobPermit, JobProgress};
use serde::{Deserialize, Serialize};
use serde_json::{Value, json};
use swsh_rng::{
    encounter::{self, Species},
    environment::{Approach, Fly, Rain, RainTicks},
    filter::{Filter, HeightBand, IvFilter},
    generate::{
        DexRecommendation, Frame, Gender, Generator, LeadAbility, NATURES, Setup, SetupError,
        Shiny, Target,
    },
    mark::Mark,
    menu_close::MenuClose,
    names::{Category, display},
    observe::Motion,
    prng::State,
    profile::Profile,
    search::{DEFAULT_LIMIT, Hit, search},
};

use super::{
    Game, Kind, MAX_ADVANCES, Origin, invalid_payload, invalid_search, options::height_key,
    parse_named, parse_seed, parse_weather,
};
use crate::{CoreGateway, GatewayError, data::job_admission};

/// 一次最多取多少行，与定点数据分页相同。
const PAGE_LIMIT: usize = 1000;
const PROGRESS_INTERVAL: Duration = Duration::from_millis(75);

/// 同一时刻只有一个搜索，只留最近一次的结果。
#[derive(Default)]
pub(super) struct Jobs {
    active: Option<u64>,
    completed: Option<Arc<SwshResult>>,
}

/// 一次搜索留下的结果。最多 [`DEFAULT_LIMIT`] 行，直接存帧，翻页和导出时再转成文字。
pub(crate) struct SwshResult {
    id: String,
    pub(crate) hits: Vec<Hit>,
    scanned: u64,
}

#[derive(Clone, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
struct ProfileSpec {
    version: Game,
    tid: u16,
    sid: u16,
    shiny_charm: bool,
    mark_charm: bool,
}

#[derive(Serialize, Deserialize)]
struct MenuCloseSpec {
    npcs: u8,
    holding: bool,
}

#[derive(Serialize, Deserialize)]
struct RainSpec {
    ticks: u16,
}

#[derive(Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
struct FlySpec {
    area_load: u16,
    npcs: u8,
}

#[derive(Serialize, Deserialize)]
#[serde(rename_all = "lowercase")]
enum ShinyKey {
    None,
    Star,
    Square,
}

/// 筛选条件。设置文件和搜索请求用同一种写法、同一个解析函数（CFG.5）。
/// 目标物种不在这里：定点时它是前提，不是筛选。
#[derive(Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub(super) struct FilterSpec {
    shiny: Vec<ShinyKey>,
    /// 气场。空值不筛。
    brilliant: Option<bool>,
    nature: Option<String>,
    rare_ec: bool,
    heights: Vec<String>,
    /// 证章的键，`none` 是没有证章。
    marks: Vec<String>,
    iv_min: [u8; 6],
    iv_max: [u8; 6],
    /// 这一项改为“等于两个数之一”。
    iv_or: [bool; 6],
    max_step: Option<u32>,
}

impl FilterSpec {
    pub(super) fn parse(&self) -> Result<Filter, String> {
        const STATS: [&str; 6] = ["HP", "攻击", "防御", "特攻", "特防", "速度"];
        let nature = self.nature.as_deref().map(|key| {
            let index = NATURES.iter().position(|nature| *nature == key);
            index
                .map(|index| index as u8)
                .ok_or_else(|| format!("没有这种性格：{key}"))
        });
        let heights = self.heights.iter().map(|key| {
            HeightBand::ALL
                .into_iter()
                .find(|band| height_key(*band) == *key)
                .ok_or_else(|| format!("没有这档体型：{key}"))
        });
        let marks = self.marks.iter().map(|key| match key.as_str() {
            "none" => Ok(None),
            key => Mark::from_key(key)
                .map(Some)
                .ok_or_else(|| format!("没有这种证章：{key}")),
        });
        let mut ivs = [IvFilter::Within(0, 31); 6];
        for (index, rule) in ivs.iter_mut().enumerate() {
            let (min, max) = (self.iv_min[index], self.iv_max[index]);
            if min > 31 || max > 31 {
                return Err(format!("{}个体值须为 0–31", STATS[index]));
            }
            *rule = if self.iv_or[index] {
                IvFilter::Either(min, max)
            } else if min <= max {
                IvFilter::Within(min, max)
            } else {
                return Err(format!("{}个体值的下限 {min} 高于上限 {max}", STATS[index]));
            };
        }
        if self.max_step == Some(0) {
            return Err("最多步数从 1 起".into());
        }
        Ok(Filter {
            species: None,
            brilliant: self.brilliant,
            nature: nature.transpose()?,
            rare_ec: self.rare_ec,
            shiny: self
                .shiny
                .iter()
                .map(|kind| match kind {
                    ShinyKey::None => Shiny::None,
                    ShinyKey::Star => Shiny::Star,
                    ShinyKey::Square => Shiny::Square,
                })
                .collect(),
            heights: heights.collect::<Result<_, _>>()?,
            marks: marks.collect::<Result<_, _>>()?,
            ivs,
            max_step: self.max_step,
        })
    }
}

/// 队首特性。空值是没有影响；写错的键要报错，不能当成没有影响。
pub(super) fn parse_lead(key: Option<&str>) -> Result<LeadAbility, String> {
    key.map_or(Ok(LeadAbility::NoEffect), |key| {
        LeadAbility::from_ability(key).ok_or_else(|| format!("队首特性无效：{key}"))
    })
}

#[derive(Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
struct SearchRequest {
    seed0: String,
    seed1: String,
    /// 从 Seed 往后推进多少次开始找。
    start: u64,
    /// 一共找多少帧。
    count: u64,
    profile: ProfileSpec,
    kind: Kind,
    area: String,
    weather: String,
    /// 定点时是遇到的宝可梦，必填；其余类型是筛选，可以为空。
    species: Option<String>,
    lead: Option<String>,
    recommended: [Option<String>; 4],
    kos: u16,
    menu_close: Option<MenuCloseSpec>,
    rain: Option<RainSpec>,
    fly: Option<FlySpec>,
    filter: FilterSpec,
}

struct Plan {
    generator: Generator,
    filter: Filter,
    origin: State,
    start: u64,
    count: u64,
}

fn parse_species(key: &str) -> Result<&'static Species, String> {
    encounter::species(key).ok_or_else(|| format!("没有这种宝可梦：{key}"))
}

impl SearchRequest {
    /// 前提不合法时在登记作业之前拒绝，并说明是哪一项。否则玩家看到的是空结果，
    /// 会以为这段推进里真的没有。
    fn plan(&self) -> Result<Plan, String> {
        let origin = parse_seed(&self.seed0, &self.seed1)?;
        if self.start > MAX_ADVANCES {
            return Err(format!("起点不能超过 {MAX_ADVANCES}"));
        }
        if !(1..=MAX_ADVANCES).contains(&self.count) {
            return Err(format!("搜索帧数须为 1–{MAX_ADVANCES}"));
        }
        let setup = self.setup()?;
        let generator =
            Generator::new(&setup).map_err(|error| self.explain_setup(&setup, error))?;
        Ok(Plan {
            generator,
            filter: self.filter(&setup)?,
            origin,
            start: self.start,
            count: self.count,
        })
    }

    fn setup(&self) -> Result<Setup, String> {
        let weather = parse_weather(&self.weather)?;
        let mut recommended: DexRecommendation = [None; 4];
        for (slot, key) in recommended.iter_mut().zip(&self.recommended) {
            *slot = key.as_deref().map(parse_species).transpose()?;
        }
        if self.kind == Kind::Static && recommended.iter().any(Option::is_some) {
            return Err("定点宝可梦不受图鉴推荐影响，请清空图鉴推荐".into());
        }
        if !self.kind.has_aura() && self.kos != 0 {
            return Err(format!("{}不受打倒数影响，请填 0", self.kind.label()));
        }
        if self.rain.is_some() && RainTicks::of(weather, false).summary == 0 {
            return Err(format!(
                "{}时不下雨，不能计入雨点",
                display(Category::Weather, weather.key())
            ));
        }
        let kos = self.kos;
        Ok(Setup {
            profile: Profile {
                version: self.profile.version.into(),
                tid: self.profile.tid,
                sid: self.profile.sid,
                shiny_charm: self.profile.shiny_charm,
                mark_charm: self.profile.mark_charm,
            },
            lead: parse_lead(self.lead.as_deref())?,
            area: self.area.clone(),
            weather,
            approach: Approach {
                menu_close: self.menu_close.as_ref().map(|close| MenuClose {
                    npcs: close.npcs,
                    holding_direction: close.holding,
                }),
                rain: self.rain.as_ref().map(|rain| Rain { ticks: rain.ticks }),
                fly: self.fly.as_ref().map(|fly| Fly {
                    area_load: fly.area_load,
                    npcs: fly.npcs,
                }),
            },
            target: match self.kind {
                Kind::Static => Target::Static {
                    species: self.species.clone().ok_or("请选择要遇到的定点宝可梦")?,
                },
                Kind::Symbol => Target::Symbol { recommended, kos },
                Kind::Hidden => Target::Hidden { recommended },
                Kind::Fishing => Target::Fishing { recommended, kos },
            },
        })
    }

    fn explain_setup(&self, setup: &Setup, error: SetupError) -> String {
        let area = display(Category::Area, &self.area);
        let weather = display(Category::Weather, &self.weather);
        let kind = self.kind.label();
        match error {
            SetupError::UnknownArea => {
                let game = match self.profile.version {
                    Game::Sword => "剑",
                    Game::Shield => "盾",
                };
                format!("《{game}》里{area}没有{kind}宝可梦，请换一个区域")
            }
            SetupError::NoEncounters => {
                let names: Vec<_> = self
                    .weathers(setup)
                    .into_iter()
                    .map(|weather| display(Category::Weather, weather.key()))
                    .collect();
                format!(
                    "{area}在{weather}时没有{kind}宝可梦，可选的天气是{}",
                    names.join("、")
                )
            }
            SetupError::SpeciesNotHere => {
                let species = display(
                    Category::Species,
                    self.species.as_deref().unwrap_or_default(),
                );
                format!("{area}在{weather}时没有定点的{species}")
            }
        }
    }

    fn weathers(&self, setup: &Setup) -> Vec<encounter::Weather> {
        fn of<T>(areas: &[encounter::Area<T>], key: &str) -> Vec<encounter::Weather> {
            let area = areas.iter().find(|area| area.key == key);
            area.into_iter()
                .flat_map(|area| area.tables.iter().map(|(weather, _)| *weather))
                .collect()
        }
        let version = setup.profile.version;
        match self.kind.wild() {
            None => of(encounter::static_areas(version), &self.area),
            Some(kind) => of(encounter::wild_areas(version, kind), &self.area),
        }
    }

    /// 内核对不适用的筛选项一律放行，玩家会以为条件生效了，所以在这里拒绝。
    fn filter(&self, setup: &Setup) -> Result<Filter, String> {
        let mut filter = self.filter.parse()?;
        let kind = self.kind.label();
        if let (Some(wild), Some(key)) = (self.kind.wild(), self.species.as_deref()) {
            let species = parse_species(key)?;
            let areas = encounter::wild_areas(setup.profile.version, wild);
            let table = areas
                .iter()
                .find(|area| area.key == self.area)
                .and_then(|area| area.table(setup.weather));
            if !table.is_some_and(|table| table.slots.iter().any(|slot| slot.species == species)) {
                return Err(format!(
                    "{}在{}时的{kind}里没有{}",
                    display(Category::Area, &self.area),
                    display(Category::Weather, &self.weather),
                    display(Category::Species, key)
                ));
            }
            filter.species = Some(species);
        }
        if filter.brilliant.is_some() && !self.kind.has_aura() {
            return Err(format!("{kind}没有气场，不能按气场筛选"));
        }
        if filter.max_step.is_some() && self.kind != Kind::Hidden {
            return Err(format!("{kind}不走草丛，不能按步数筛选"));
        }
        if filter.nature.is_some() && setup.lead == LeadAbility::Synchronize {
            return Err("队首是同步时性格与队首相同，不能按性格筛选".into());
        }
        if filter.marks.contains(&Some(Mark::FISHING)) && self.kind != Kind::Fishing {
            return Err(format!("{kind}不会有上钩之证"));
        }
        if filter.marks.contains(&Some(Mark::WEATHER))
            && setup.weather == encounter::Weather::Normal
        {
            let weather = display(Category::Weather, setup.weather.key());
            return Err(format!("{weather}时不会有天气之证"));
        }
        Ok(filter)
    }
}

#[derive(Deserialize)]
#[serde(rename_all = "camelCase", deny_unknown_fields)]
pub(super) struct JobRequest {
    job_id: String,
}

#[derive(Deserialize)]
#[serde(rename_all = "camelCase", deny_unknown_fields)]
pub(super) struct PageRequest {
    job_id: String,
    offset: usize,
    limit: usize,
}

#[derive(Deserialize)]
#[serde(rename_all = "camelCase", deny_unknown_fields)]
pub(crate) struct TransferRequest {
    pub(crate) job_id: String,
    /// 只取这一行。缺省为全部。
    pub(crate) adv: Option<u64>,
    pub(crate) format: Option<String>,
    pub(crate) operation_id: Option<String>,
}

#[derive(Deserialize)]
#[serde(deny_unknown_fields)]
struct SearchCommand {
    request: Value,
}

impl CoreGateway {
    /// 登记一次搜索并取消上一次。返回作业编号，结果随进度事件完成。
    pub(super) fn start_swsh_search(&self, payload: &Value) -> Result<Value, GatewayError> {
        let command: SearchCommand = crate::decode(payload.clone())?;
        let request: SearchRequest =
            parse_named(&command.request, Origin::Client).map_err(invalid_payload)?;
        let plan = request.plan().map_err(invalid_search)?;
        let registry = self.arbiter.background_jobs();
        let permit = {
            let mut jobs = self.swsh.jobs.lock().unwrap();
            let permit = registry.register("swsh.search").map_err(job_admission)?;
            if let Some(previous) = jobs.active.replace(permit.job_id()) {
                registry.cancel(previous);
            }
            permit
        };
        let id = permit.job_id();
        let gateway = self.clone();
        if let Err(error) = self.spawn("swsh-search", move || {
            gateway.run_swsh_search(&plan, permit);
        }) {
            let mut jobs = self.swsh.jobs.lock().unwrap();
            if jobs.active == Some(id) {
                jobs.active = None;
            }
            return Err(error);
        }
        Ok(json!({"jobId": id.to_string()}))
    }

    fn run_swsh_search(&self, plan: &Plan, permit: JobPermit) {
        // 搜索可能在命令返回前就结束，占用由持有作业许可的线程发布。
        self.sync_activity();
        let cancel = permit.cancel_token();
        let id = permit.job_id();
        let event = |scanned: u64, done: bool| {
            json!({"type": "swsh.search.progress", "jobId": id.to_string(),
                "scanned": scanned, "range": plan.count, "done": done})
        };
        self.emit(event(0, false));
        let (scanned, published) = (Cell::new(0), Cell::new(Instant::now()));
        // SPEC-SWSH：结果按推进数从近到远，最多 10 万条，超出时标明已截断，不往回搜。
        let output = search(
            &plan.generator,
            &plan.filter,
            plan.origin,
            plan.start..=plan.start + plan.count - 1,
            DEFAULT_LIMIT,
            &|| cancel.is_cancelled(),
            &|done| {
                scanned.set(done);
                permit.set_progress(JobProgress {
                    completed: done,
                    total: Some(plan.count),
                });
                if published.get().elapsed() >= PROGRESS_INTERVAL {
                    self.emit(event(done, false));
                    published.set(Instant::now());
                }
            },
        );
        // 取消或截断时已有的行是完整结果的开头一段。截断时只查到最后一行为止。
        let last = output
            .hits
            .last()
            .map_or(0, |hit| hit.advances - plan.start + 1);
        let scanned = if output.truncated {
            last
        } else {
            scanned.get().max(last)
        };
        let mut finished = event(scanned, true);
        finished["matched"] = json!(output.hits.len());
        finished["truncated"] = json!(output.truncated);
        {
            let mut jobs = self.swsh.jobs.lock().unwrap();
            let current = jobs.active == Some(id);
            finished["cancelled"] = json!(output.cancelled || !current);
            // 被新搜索替换的作业不提交结果，免得盖掉新的。
            if current {
                jobs.active = None;
                jobs.completed = Some(Arc::new(SwshResult {
                    id: id.to_string(),
                    hits: output.hits,
                    scanned,
                }));
            }
        }
        // 结果已提交，收到终态即可翻页；发布之后才归还作业，界面不会先看到空闲。
        self.emit(finished);
        drop(permit);
        self.sync_activity();
    }

    pub(super) fn cancel_swsh_search(&self, request: JobRequest) -> Result<Value, GatewayError> {
        let jobs = self.swsh.jobs.lock().unwrap();
        if let Some(id) = jobs.active.filter(|id| id.to_string() == request.job_id) {
            self.arbiter.background_jobs().cancel(id);
        }
        Ok(Value::Null)
    }

    /// 这次搜索的结果。已被新结果替换时返回错误，不能给一张空表冒充没有命中。
    pub(crate) fn swsh_result(&self, id: &str) -> Result<Arc<SwshResult>, GatewayError> {
        let jobs = self.swsh.jobs.lock().unwrap();
        let found = jobs.completed.as_ref().filter(|result| result.id == id);
        found.cloned().ok_or_else(|| {
            GatewayError::coded("SEARCH_EXPIRED", "这次搜索的结果已经不在了，请重新搜索。")
        })
    }

    pub(super) fn swsh_page(&self, request: PageRequest) -> Result<Value, GatewayError> {
        let result = self.swsh_result(&request.job_id)?;
        let rows: Vec<_> = result
            .hits
            .iter()
            .skip(request.offset)
            .take(request.limit.min(PAGE_LIMIT))
            .map(row_wire)
            .collect();
        Ok(
            json!({"jobId": result.id, "offset": request.offset, "scanned": result.scanned,
            "total": result.hits.len(), "rows": rows}),
        )
    }
}

/// 一帧里要查中文名的几项。翻页、复制和导出共用，写法不会各不相同。
struct Names {
    species: &'static str,
    ability: &'static str,
    item: Option<&'static str>,
    egg_move: Option<&'static str>,
    nature: Option<&'static str>,
    mark: Option<&'static str>,
}

fn names(frame: &Frame) -> Names {
    let species = frame.species;
    Names {
        species: display(Category::Species, species.key),
        ability: display(
            Category::Ability,
            species.abilities[usize::from(frame.ability)],
        ),
        item: frame.item.map(|key| display(Category::Item, key)),
        egg_move: frame
            .egg_move
            .map(|index| display(Category::Move, species.egg_moves[usize::from(index)])),
        nature: frame
            .nature
            .map(|index| display(Category::Nature, NATURES[usize::from(index)])),
        mark: frame.mark.map(|mark| display(Category::Mark, mark.key())),
    }
}

fn row_wire(hit: &Hit) -> Value {
    let frame = &hit.frame;
    let names = names(frame);
    json!({
        "adv": hit.advances,
        "motion": match frame.motion() {
            Motion::Physical => "physical",
            Motion::Special => "special",
        },
        "step": frame.step,
        "species": frame.species.key,
        "speciesName": names.species,
        "level": frame.level,
        "shiny": match frame.shiny {
            Shiny::None => "none",
            Shiny::Star => "star",
            Shiny::Square => "square",
        },
        "gender": match frame.gender {
            Gender::Genderless => "genderless",
            Gender::Male => "male",
            Gender::Female => "female",
            Gender::OppositeOfLead => "opposite",
        },
        "natureName": names.nature,
        "ability": frame.ability,
        "abilityName": names.ability,
        "itemName": names.item,
        "ec": format!("{:08X}", frame.ec),
        "pid": format!("{:08X}", frame.pid),
        "ivs": frame.ivs,
        "height": frame.height,
        "markName": names.mark,
        "brilliant": frame.brilliant,
        "eggMoveName": names.egg_move,
        "consumed": frame.jump,
        "seed0": format!("{:016X}", frame.state.s0()),
        "seed1": format!("{:016X}", frame.state.s1()),
    })
}

/// 复制和导出的列。
pub(crate) const HEADERS: [&str; 25] = [
    "推进数",
    "动作",
    "步数",
    "宝可梦",
    "等级",
    "闪光",
    "性格",
    "HP",
    "攻击",
    "防御",
    "特攻",
    "特防",
    "速度",
    "特性",
    "性别",
    "体型",
    "证章",
    "气场",
    "持有物",
    "蛋招式",
    "遇敌前消耗",
    "PID",
    "EC",
    "Seed 0",
    "Seed 1",
];

pub(crate) fn row_fields(hit: &Hit) -> Vec<String> {
    let frame = &hit.frame;
    let names = names(frame);
    let text = |value: Option<&str>| value.unwrap_or_default().to_owned();
    let mut fields = vec![
        hit.advances.to_string(),
        match frame.motion() {
            Motion::Physical => "物理",
            Motion::Special => "特殊",
        }
        .to_owned(),
        frame.step.map_or_else(String::new, |step| step.to_string()),
        names.species.to_owned(),
        frame.level.to_string(),
        match frame.shiny {
            Shiny::None => "",
            Shiny::Star => "星星",
            Shiny::Square => "方块",
        }
        .to_owned(),
        names.nature.unwrap_or("与队首相同").to_owned(),
    ];
    fields.extend(frame.ivs.map(|iv| iv.to_string()));
    fields.extend([
        names.ability.to_owned(),
        match frame.gender {
            Gender::Genderless => "无性别",
            Gender::Male => "雄",
            Gender::Female => "雌",
            Gender::OppositeOfLead => "与队首相反",
        }
        .to_owned(),
        frame.height.to_string(),
        text(names.mark),
        text(frame.brilliant.and_then(|aura| aura.then_some("有"))),
        text(names.item),
        text(names.egg_move),
        frame.jump.to_string(),
        format!("{:08X}", frame.pid),
        format!("{:08X}", frame.ec),
        format!("{:016X}", frame.state.s0()),
        format!("{:016X}", frame.state.s1()),
    ]);
    fields
}

#[cfg(test)]
mod tests {
    use super::*;

    /// 终态事件送达时作业还占着后台位置。反过来的话，界面会先看到空闲、再收到结束。
    #[test]
    fn the_final_event_is_published_before_the_job_is_released() {
        for cancel in [false, true] {
            let dir = tempfile::tempdir().unwrap();
            let gateway = crate::slot_order::gateway(&dir);
            let events = gateway.subscribe_events();
            *gateway.before_emit_hook.lock().unwrap() = Some(Arc::new(move |gateway, event| {
                if event["type"] == "swsh.search.progress" {
                    if cancel && event["done"] == false {
                        let job = json!({"jobId": event["jobId"]});
                        gateway.request("swsh.cancelSearch", job).unwrap();
                    }
                    gateway.sync_activity();
                }
            }));
            let job = gateway
                .request(
                    "swsh.search",
                    json!({"request": {
                        "seed0": "0123456789ABCDEF", "seed1": "FEDCBA9876543210", "start": 0, "count": 1,
                        "profile": {"version": "SW", "tid": 1, "sid": 2, "shinyCharm": false, "markCharm": false},
                        "kind": "static", "area": "Giant's Seat", "weather": "Overcast",
                        "species": "Bronzong", "lead": null, "recommended": [null, null, null, null],
                        "kos": 0, "menuClose": null, "rain": null, "fly": null,
                        "filter": {
                            "shiny": [], "brilliant": null, "nature": null, "rareEc": false,
                            "heights": [], "marks": [], "ivMin": [0, 0, 0, 0, 0, 0],
                            "ivMax": [31, 31, 31, 31, 31, 31],
                            "ivOr": [false, false, false, false, false, false], "maxStep": null,
                        },
                    }}),
                )
                .unwrap();
            let mut order = Vec::new();
            loop {
                let event = events.recv_timeout(Duration::from_secs(5)).unwrap().event;
                if event["type"] == "app.activity" {
                    if event["activity"]["busy"] == false {
                        break;
                    }
                    assert_eq!(event["activity"]["blockers"][0]["kind"], "swshSearch");
                    if order.is_empty() {
                        order.push("忙碌");
                    }
                } else if event["type"] == "swsh.search.progress" && event["done"] == true {
                    assert_eq!(event["jobId"], job["jobId"]);
                    assert_eq!(event["cancelled"], cancel);
                    // 收到终态就能翻页，取消的也一样。
                    let page = json!({"jobId": job["jobId"], "offset": 0, "limit": 10});
                    let page = gateway.request("swsh.page", page).unwrap();
                    assert_eq!(page["total"], u64::from(!cancel));
                    order.push("结束");
                }
            }
            assert_eq!(order, ["忙碌", "结束"]);
            gateway.shutdown_drain().unwrap();
        }
    }
}
