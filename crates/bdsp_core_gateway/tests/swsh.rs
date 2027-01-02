//! 剑盾搜索页的命令：结果与内核一致、作业的起止、设置文件、复制与导出。

use std::{
    fs,
    path::{Path, PathBuf},
    sync::{Arc, Mutex, mpsc::Receiver},
    time::{Duration, Instant},
};

use bdsp_core_gateway::{
    CoreGateway, GatewayError, GatewayEventEnvelope, GatewayHostPorts, GatewayOptions,
    HeadlessHostPorts,
};
use notifier::{SecretCipher, TerminalEvent};
use serde_json::{Value, json};
use swsh_rng::{
    encounter::{self, Version, Weather, WildKind},
    filter::Filter,
    generate::{Gender, Generator, NATURES, Setup, Shiny},
    menu_close::MenuClose,
    names::{Category, display},
    observe::Motion,
    prng::State,
    search::{DEFAULT_LIMIT, Hit, SearchOutput, search},
};

/// 内核对拍用的场景转换，`setups` 从它的同级模块取状态的读写。
#[allow(dead_code)]
#[path = "../../swsh_rng/tests/support/setups.rs"]
mod setups;
mod vectors {
    use serde_json::Value;
    use swsh_rng::prng::State;

    pub fn state_of(case: &Value) -> State {
        let word =
            |index: usize| u64::from_str_radix(case["state"][index].as_str().unwrap(), 16).unwrap();
        State::new(word(0), word(1)).unwrap()
    }

    pub fn words(state: State) -> String {
        format!("{:016X}|{:016X}", state.s0(), state.s1())
    }
}

const WAIT: Duration = Duration::from_secs(60);

fn gateway(root: &Path) -> CoreGateway {
    CoreGateway::new(GatewayOptions::new(root, root.join("scripts"))).unwrap()
}

fn call(core: &CoreGateway, name: &str, payload: Value) -> Value {
    core.request(name, payload)
        .unwrap_or_else(|error| panic!("{name}：{error:?}"))
}

#[track_caller]
fn refused(core: &CoreGateway, name: &str, payload: Value) -> (String, String) {
    let error = core.request(name, payload).expect_err(name);
    (error.code.unwrap_or_default(), error.message)
}

fn no_filter() -> Value {
    json!({
        "shiny": [], "brilliant": null, "nature": null, "rareEc": false, "heights": [], "marks": [],
        "ivMin": [0, 0, 0, 0, 0, 0], "ivMax": [31, 31, 31, 31, 31, 31],
        "ivOr": [false, false, false, false, false, false], "maxStep": null,
    })
}

/// 一份合法的搜索请求，各用例在它上面改一两项。
fn bronzong() -> Value {
    json!({
        "seed0": "0123456789ABCDEF", "seed1": "FEDCBA9876543210", "start": 0, "count": 1000,
        "profile": {"version": "SW", "tid": 12345, "sid": 54321, "shinyCharm": true, "markCharm": true},
        "kind": "static", "area": "Giant's Seat", "weather": "Overcast", "species": "Bronzong",
        "lead": null, "recommended": [null, null, null, null], "kos": 0,
        "menuClose": {"npcs": 5, "holding": false}, "rain": null, "fly": null,
        "filter": no_filter(),
    })
}

/// 几乎不会命中、又查不完的搜索，用来观察进行中的作业。
fn endless() -> Value {
    let mut request = bronzong();
    request["count"] = json!(1_000_000_000);
    request["filter"]["shiny"] = json!(["square"]);
    request["filter"]["ivMin"] = json!([31, 31, 31, 31, 31, 31]);
    request
}

fn start(core: &CoreGateway, request: &Value) -> String {
    call(core, "swsh.search", json!({"request": request}))["jobId"]
        .as_str()
        .unwrap()
        .to_owned()
}

/// 等到 `wanted` 选中的搜索进度事件。
#[track_caller]
fn progress(events: &Receiver<GatewayEventEnvelope>, wanted: impl Fn(&Value) -> bool) -> Value {
    let deadline = Instant::now() + WAIT;
    loop {
        let left = deadline.saturating_duration_since(Instant::now());
        let event = events.recv_timeout(left).expect("没有等到搜索进度").event;
        if event["type"] == "swsh.search.progress" && wanted(&event) {
            return event;
        }
    }
}

#[track_caller]
fn finished(events: &Receiver<GatewayEventEnvelope>, job: &str) -> Value {
    progress(events, |event| {
        event["jobId"] == job && event["done"] == true
    })
}

fn page(core: &CoreGateway, job: &str, offset: usize) -> Value {
    call(
        core,
        "swsh.page",
        json!({"jobId": job, "offset": offset, "limit": 1000}),
    )
}

/// 内核给出的一行按接口的写法列出来。与网关各写一遍，任何一列取错都会对不上。
fn expected_row(hit: &Hit) -> Value {
    let frame = &hit.frame;
    let species = frame.species;
    json!({
        "adv": hit.advances,
        "motion": if frame.motion() == Motion::Physical { "physical" } else { "special" },
        "step": frame.step,
        "species": species.key,
        "speciesName": display(Category::Species, species.key),
        "level": frame.level,
        "shiny": match frame.shiny { Shiny::None => "none", Shiny::Star => "star", Shiny::Square => "square" },
        "gender": match frame.gender {
            Gender::Genderless => "genderless", Gender::Male => "male",
            Gender::Female => "female", Gender::OppositeOfLead => "opposite",
        },
        "natureName": frame.nature.map(|index| display(Category::Nature, NATURES[index as usize])),
        "ability": frame.ability,
        "abilityName": display(Category::Ability, species.abilities[frame.ability as usize]),
        "itemName": frame.item.map(|key| display(Category::Item, key)),
        "ec": format!("{:08X}", frame.ec),
        "pid": format!("{:08X}", frame.pid),
        "ivs": frame.ivs,
        "height": frame.height,
        "markName": frame.mark.map(|mark| display(Category::Mark, mark.key())),
        "brilliant": frame.brilliant,
        "eggMoveName": frame.egg_move.map(|index| display(Category::Move, species.egg_moves[index as usize])),
        "consumed": frame.jump,
        "seed0": format!("{:016X}", frame.state.s0()),
        "seed1": format!("{:016X}", frame.state.s1()),
    })
}

fn kernel(setup: &Setup, filter: &Filter, seed: State, start: u64, count: u64) -> SearchOutput {
    search(
        &Generator::new(setup).unwrap(),
        filter,
        seed,
        start..=start + count - 1,
        DEFAULT_LIMIT,
        &|| false,
        &|_| (),
    )
}

/// 对拍场景换成网关的请求。
fn request_of(case: &Value) -> Value {
    let raw = &case["filter"];
    let list = |key: &str| raw[key].as_array().cloned().unwrap_or_default();
    let mut filter = no_filter();
    if !raw.is_null() {
        filter["shiny"] = list("shiny")
            .iter()
            .map(|kind| json!(kind.as_str().unwrap().to_lowercase()))
            .collect();
        filter["brilliant"] = match list("aura")[..] {
            [ref only] => json!(only == "Brilliant"),
            _ => Value::Null,
        };
        filter["nature"] = raw["nature"].clone();
        filter["rareEc"] = raw["rare_ec"].clone();
        filter["heights"] = list("scale")
            .iter()
            .flat_map(|name| match name.as_str().unwrap() {
                "MinOrMax" => vec![json!("XXXS"), json!("XXXL")],
                name => vec![json!(name.to_uppercase())],
            })
            .collect();
        filter["marks"] = list("mark")
            .iter()
            .map(|mark| {
                if mark == "-" {
                    json!("none")
                } else {
                    mark.clone()
                }
            })
            .collect();
        filter["ivMin"] = raw["min_ivs"].clone();
        filter["ivMax"] = raw["max_ivs"].clone();
        filter["ivOr"] = list("iv_mode").iter().map(|mode| mode == "Or").collect();
        filter["maxStep"] = match raw["max_step"].as_u64().unwrap() {
            0 => Value::Null,
            max => json!(max),
        };
    }
    let fixed = case["kind"] == "static";
    let fly = case["fly"]
        .as_object()
        .map(|fly| json!({"areaLoad": fly["area_load"], "npcs": fly["npcs"]}));
    // 两段雨点只有一段在用，另一段恒为 0。
    let rain = case["rain"].as_object().map(|rain| {
        let ticks = rain["area_load"].as_u64().unwrap() + rain["encounter"].as_u64().unwrap();
        json!({"ticks": ticks})
    });
    json!({
        "seed0": case["state"][0], "seed1": case["state"][1],
        "start": case["origin"], "count": case["last"].as_u64().unwrap() + 1,
        "profile": {
            "version": if case["game"] == "Sword" { "SW" } else { "SH" },
            "tid": case["tid"], "sid": case["sid"],
            "shinyCharm": case["shiny_charm"], "markCharm": case["mark_charm"],
        },
        "kind": case["kind"], "area": case["area"], "weather": case["weather"],
        "species": if fixed { case["species"].clone() } else { raw["species"].clone() },
        "lead": if case["lead"] == "" { Value::Null } else { case["lead"].clone() },
        "recommended": case["dex_rec"], "kos": case["kos"], "menuClose": case["menu_close"],
        "rain": rain, "fly": fly, "filter": filter,
    })
}

/// SPEC-SWSH：内核与上游对拍用的全部旷野场景，经网关分页取回的结果与直接调用内核逐字段相同。
#[test]
fn search_pages_equal_the_kernel_for_every_upstream_scenario() {
    let scenarios: Value = serde_json::from_str(include_str!(
        "../../swsh_rng/tests/extractor/scenarios.json"
    ))
    .unwrap();
    let cases = scenarios["overworld"].as_array().unwrap();
    // 内核允许这两种不起作用的前提，界面上会误导玩家，网关拒绝。
    let misleading = ["symbol-rain-switch-in-snow", "filter-nature-synchronize"];
    let compared: usize = std::thread::scope(|scope| {
        let workers: Vec<_> = cases
            .chunks(cases.len().div_ceil(4))
            .map(|cases| {
                scope.spawn(move || {
                    let dir = tempfile::tempdir().unwrap();
                    let core = gateway(dir.path());
                    let events = core.subscribe_events();
                    let mut compared = 0;
                    for case in cases {
                        let name = case["name"].as_str().unwrap();
                        let request = request_of(case);
                        if misleading.contains(&name) {
                            let (code, _) =
                                refused(&core, "swsh.search", json!({"request": request}));
                            assert_eq!(code, "INVALID_SEARCH", "{name}");
                            continue;
                        }
                        compare(&core, &events, case, &request, name);
                        compared += 1;
                    }
                    compared
                })
            })
            .collect();
        workers
            .into_iter()
            .map(|worker| worker.join().unwrap())
            .sum()
    });
    assert_eq!(compared, cases.len() - misleading.len());
}

fn compare(
    core: &CoreGateway,
    events: &Receiver<GatewayEventEnvelope>,
    case: &Value,
    request: &Value,
    name: &str,
) {
    let (start_at, count) = (
        request["start"].as_u64().unwrap(),
        request["count"].as_u64().unwrap(),
    );
    let direct = kernel(
        &setups::setup_of(case),
        &setups::filter_of(case),
        vectors::state_of(case),
        start_at,
        count,
    );
    let job = start(core, request);
    let done = finished(events, &job);
    assert_eq!(
        done,
        json!({"type": "swsh.search.progress", "jobId": job, "scanned": count, "range": count,
            "done": true, "matched": direct.hits.len(), "truncated": false, "cancelled": false}),
        "{name}"
    );
    // 大场景只比开头和末尾各一页，其余靠总数。
    let last = direct.hits.len().saturating_sub(1000);
    for offset in [0, last] {
        let page = page(core, &job, offset);
        assert_eq!(page["total"], direct.hits.len(), "{name}");
        let rows: Vec<_> = direct
            .hits
            .iter()
            .skip(offset)
            .take(1000)
            .map(expected_row)
            .collect();
        assert_eq!(page["rows"], json!(rows), "{name} 第 {offset} 行起");
    }
}

/// 前提不合法时说清是哪一项，并且不登记作业，不能给出一张空表。
#[test]
fn impossible_premises_are_refused_by_name_before_any_job_starts() {
    let dir = tempfile::tempdir().unwrap();
    let core = gateway(dir.path());
    let events = core.subscribe_events();
    let wild = |kind: &str| {
        let version = Version::Sword;
        let kind_of = match kind {
            "symbol" => WildKind::Symbol,
            "hidden" => WildKind::Hidden,
            _ => WildKind::Fishing,
        };
        let area = &encounter::wild_areas(version, kind_of)[0];
        json!({"kind": kind, "area": area.key, "weather": area.tables[0].0.key(), "species": null})
    };
    let (symbol, hidden) = (wild("symbol"), wild("hidden"));
    let dry = encounter::static_areas(Version::Sword)
        .iter()
        .find(|area| area.table(Weather::Sandstorm).is_none())
        .unwrap();
    let refusals = [
        (
            json!({"seed0": "0000000000000000", "seed1": "0000000000000000"}),
            "不能都是 0",
        ),
        (json!({"seed1": "123"}), "Seed 1 须为 16 位"),
        (json!({"seed0": "+123456789ABCDEF"}), "Seed 0 须为 16 位"),
        (json!({"area": "Kanto"}), "Kanto没有定点宝可梦"),
        (json!({"weather": "Hail"}), "没有这种天气"),
        (
            json!({"area": dry.key, "weather": "Sandstorm"}),
            "可选的天气是",
        ),
        (json!({"species": null}), "请选择要遇到的定点宝可梦"),
        (json!({"species": "Mewtwo"}), "没有定点的"),
        (json!({"lead": "Pressure"}), "队首特性无效"),
        (
            json!({"recommended": ["Abra", null, null, null]}),
            "图鉴推荐",
        ),
        (json!({"kos": 1}), "打倒数"),
        (json!({"rain": {"ticks": 0}}), "不下雨"),
        (json!({"count": 0}), "搜索帧数"),
        (json!({"count": 1_000_000_001}), "搜索帧数"),
        (json!({"start": 1_000_000_001}), "起点"),
        (json!({"filter": {"brilliant": true}}), "气场"),
        (json!({"filter": {"maxStep": 3}}), "步数"),
        (json!({"filter": {"marks": ["Fishing"]}}), "上钩之证"),
        (json!({"filter": {"marks": ["Nope"]}}), "没有这种证章"),
        (json!({"filter": {"nature": "Happy"}}), "没有这种性格"),
        (json!({"filter": {"heights": ["XXXXL"]}}), "没有这档体型"),
        (
            json!({"filter": {"ivMin": [0, 20, 0, 0, 0, 0], "ivMax": [31, 10, 31, 31, 31, 31]}}),
            "攻击个体值的下限 20 高于上限 10",
        ),
        (
            json!({"filter": {"ivMax": [32, 31, 31, 31, 31, 31]}}),
            "HP个体值",
        ),
        (
            json!({"lead": "Synchronize", "filter": {"nature": "Adamant"}}),
            "队首是同步",
        ),
        (merge(&symbol, json!({"species": "Mewtwo"})), "里没有超梦"),
        (merge(&symbol, json!({"filter": {"maxStep": 3}})), "步数"),
        (merge(&hidden, json!({"kos": 3})), "打倒数"),
        (
            merge(&hidden, json!({"filter": {"brilliant": false}})),
            "气场",
        ),
        (
            merge(
                &symbol,
                json!({"weather": "Normal Weather", "filter": {"marks": ["Weather"]}}),
            ),
            "晴天时不会有天气之证",
        ),
    ];
    for (patch, reason) in refusals {
        let request = merge(&bronzong(), patch.clone());
        let (code, message) = refused(&core, "swsh.search", json!({"request": request}));
        assert_eq!(code, "INVALID_SEARCH", "{patch}：{message}");
        assert!(message.contains(reason), "{patch}：{message}");
    }
    // 形状不对：位置数组、缺字段、多字段、空值、越界的整数。
    for request in [
        json!([]),
        merge(&bronzong(), json!({"profile": ["SW", 1, 2, true, true]})),
        merge(&bronzong(), json!({"menuClose": [5, false]})),
        merge(&bronzong(), json!({"extra": 1})),
        merge(&bronzong(), json!({"filter": {"extra": 1}})),
        merge(&bronzong(), json!({"filter": null})),
        merge(&bronzong(), json!({"kind": {"static": null}})),
        merge(&bronzong(), json!({"profile": {"tid": 65536}})),
        merge(&bronzong(), json!({"kos": -1})),
        {
            let mut request = bronzong();
            request.as_object_mut().unwrap().remove("lead");
            request
        },
    ] {
        let (code, message) = refused(&core, "swsh.search", json!({"request": request}));
        assert_eq!(code, "INVALID_PAYLOAD", "{request}：{message}");
    }
    assert_eq!(call(&core, "app.activity", json!({}))["busy"], false);
    // 紧接着的合法搜索是第一个发出进度的作业。
    let job = start(&core, &bronzong());
    assert_eq!(progress(&events, |_| true)["jobId"], job);
}

/// 按字段合并，嵌套对象逐层合并。
fn merge(base: &Value, patch: Value) -> Value {
    let mut merged = base.clone();
    match (&mut merged, patch) {
        (Value::Object(fields), Value::Object(patch)) => {
            for (key, value) in patch {
                let base = fields.get(&key).cloned().unwrap_or_default();
                fields.insert(key, merge(&base, value));
            }
        }
        (merged, patch) => *merged = patch,
    }
    merged
}

/// SPEC-SWSH：锁闪的定点照常受闪光筛选约束：只勾闪光时正常搜完，没有结果。
#[test]
fn shiny_locked_encounters_obey_the_shiny_filter() {
    let dir = tempfile::tempdir().unwrap();
    let core = gateway(dir.path());
    let events = core.subscribe_events();
    let (area, weather, entry) = encounter::static_areas(Version::Sword)
        .iter()
        .flat_map(|area| {
            area.tables
                .iter()
                .map(move |(weather, table)| (area, weather, table))
        })
        .find_map(|(area, weather, table)| {
            let locked = table.iter().find(|entry| entry.shiny_locked);
            locked.map(|entry| (area, weather, entry))
        })
        .unwrap();
    let request = merge(
        &bronzong(),
        json!({"area": area.key, "weather": weather.key(), "species": entry.species.key,
            "count": 50_000, "filter": {"shiny": ["star", "square"]}}),
    );
    let job = start(&core, &request);
    let done = finished(&events, &job);
    assert_eq!(done["matched"], 0);
    assert_eq!(done["cancelled"], false);
    assert_eq!(done["truncated"], false);
    assert_eq!(page(&core, &job, 0)["rows"], json!([]));
}

/// SPEC-SWSH：最多 10 万条，超出时标明已截断，留下的是离起点最近的。
#[test]
fn too_many_hits_are_cut_at_the_limit_and_say_so() {
    let dir = tempfile::tempdir().unwrap();
    let core = gateway(dir.path());
    let events = core.subscribe_events();
    let job = start(
        &core,
        &merge(&bronzong(), json!({"start": 7, "count": 10_000_000})),
    );
    let done = finished(&events, &job);
    assert_eq!(done["matched"], DEFAULT_LIMIT);
    assert_eq!(done["truncated"], true);
    assert_eq!(done["cancelled"], false);
    // 没有筛选时每帧都留下，查到的就是这么多帧。
    assert_eq!(done["scanned"], DEFAULT_LIMIT);
    let last = page(&core, &job, DEFAULT_LIMIT - 1);
    assert_eq!(last["rows"].as_array().unwrap().len(), 1);
    assert_eq!(last["rows"][0]["adv"], 7 + DEFAULT_LIMIT - 1);
}

/// 取消保留已经查到的开头一段，而且中间不缺；它与没有命中、截断都分得开。
#[test]
fn cancelling_keeps_the_complete_front_part() {
    let dir = tempfile::tempdir().unwrap();
    let core = gateway(dir.path());
    let events = core.subscribe_events();
    // 命中稀疏，不会先碰到行数上限。
    let request = merge(
        &endless(),
        json!({"filter": {"shiny": ["star", "square"], "ivMin": [0, 0, 0, 0, 0, 20]}}),
    );
    let job = start(&core, &request);
    let busy = call(&core, "app.activity", json!({}));
    assert_eq!(busy["blockers"][0]["kind"], "swshSearch", "{busy}");
    // 不是这次搜索的编号不起作用。
    call(&core, "swsh.cancelSearch", json!({"jobId": "999999"}));
    progress(&events, |event| event["scanned"].as_u64() > Some(0));
    call(&core, "swsh.cancelSearch", json!({"jobId": job}));
    let done = finished(&events, &job);
    assert_eq!(done["cancelled"], true);
    assert_eq!(done["truncated"], false);
    let scanned = done["scanned"].as_u64().unwrap();
    assert!(scanned > 0 && scanned < 1_000_000_000);
    let page = page(&core, &job, 0);
    assert_eq!(page["scanned"], scanned);
    assert_eq!(page["total"], done["matched"]);

    let whole = start(&core, &merge(&request, json!({"count": scanned})));
    let done = finished(&events, &whole);
    assert_eq!(done["cancelled"], false);
    assert_eq!(self::page(&core, &whole, 0)["rows"], page["rows"]);
}

/// 新搜索取消旧搜索。旧作业不提交结果，旧编号不再能取到数据，也不会拿到一张空表。
#[test]
fn a_new_search_replaces_the_old_one() {
    let dir = tempfile::tempdir().unwrap();
    let core = gateway(dir.path());
    let events = core.subscribe_events();
    let first = start(&core, &endless());
    let second = start(&core, &bronzong());
    let (mut old, mut new) = (None, None);
    while old.is_none() || new.is_none() {
        let event = progress(&events, |event| event["done"] == true);
        let slot = if event["jobId"] == first {
            &mut old
        } else {
            &mut new
        };
        *slot = Some(event);
    }
    assert_eq!(old.unwrap()["cancelled"], true);
    assert_eq!(new.unwrap()["cancelled"], false);
    assert_eq!(page(&core, &second, 0)["total"], 1000);
    for (command, payload) in [
        (
            "swsh.page",
            json!({"jobId": first, "offset": 0, "limit": 10}),
        ),
        ("swsh.copy", json!({"jobId": first})),
        ("swsh.export", json!({"jobId": first, "format": "csv"})),
    ] {
        assert_eq!(refused(&core, command, payload).0, "SEARCH_EXPIRED");
    }
}

/// 重连后能拿到两个作业各自的最后进度，互不覆盖。
#[test]
fn progress_of_two_jobs_replays_separately() {
    let dir = tempfile::tempdir().unwrap();
    let core = gateway(dir.path());
    let events = core.subscribe_events();
    let jobs = [endless(), bronzong()].map(|request| start(&core, &request));
    for _ in &jobs {
        progress(&events, |event| event["done"] == true);
    }
    let replayed: Vec<_> = core
        .snapshot_bundle()
        .events
        .into_iter()
        .filter(|event| event["type"] == "swsh.search.progress")
        .collect();
    assert_eq!(replayed.len(), 2);
    for (job, cancelled) in jobs.iter().zip([true, false]) {
        let last = replayed
            .iter()
            .find(|event| event["jobId"] == **job)
            .unwrap();
        assert_eq!(last["done"], true);
        assert_eq!(last["cancelled"], cancelled);
    }
}

#[test]
fn closing_the_window_drains_a_running_search() {
    let dir = tempfile::tempdir().unwrap();
    let core = gateway(dir.path());
    let events = core.subscribe_events();
    let job = start(&core, &endless());
    progress(&events, |event| event["scanned"].as_u64() > Some(0));
    let started = Instant::now();
    core.shutdown_drain().unwrap();
    assert!(started.elapsed() < Duration::from_secs(5));
    assert_eq!(finished(&events, &job)["cancelled"], true);
    assert!(
        core.request("swsh.search", json!({"request": bronzong()}))
            .is_err()
    );
}

#[test]
fn closing_the_menu_matches_the_kernel() {
    let dir = tempfile::tempdir().unwrap();
    let core = gateway(dir.path());
    let seed = State::new(0x0123_4567_89AB_CDEF, 0xFEDC_BA98_7654_3210).unwrap();
    let ask = |weather: Weather, holding: bool, npcs: u8, observed: Option<u32>| {
        call(
            &core,
            "swsh.menuClose",
            json!({"seed0": "0123456789abcdef", "seed1": "FEDCBA9876543210", "weather": weather.key(),
                "holding": holding, "npcs": npcs, "closes": 4, "observed": observed}),
        )
    };
    for weather in Weather::ALL {
        for (holding, npcs) in [(false, 0), (false, 4), (true, 4)] {
            let close = MenuClose {
                npcs,
                holding_direction: holding,
            };
            let steps = close.timeline(weather, seed, 4);
            let consumed: Vec<_> = steps.iter().map(|step| step.consumed).collect();
            let answer = ask(weather, holding, npcs, Some(consumed[0]));
            assert_eq!(answer["consumed"], json!(consumed));
            let candidates = answer["candidates"].as_array().unwrap();
            assert!(candidates.contains(&json!(npcs)), "{answer}");
        }
    }
    // 前端样例后端照同一公式推算，`frontend/src/lib/swsh-search.test.ts` 核对的是这组数。
    assert_eq!(
        ask(Weather::Overcast, false, 5, Some(9)),
        json!({"consumed": [8, 11, 7, 9], "candidates": [6]})
    );
    // 推住方向且没有 NPC 时一次也不消耗，不能给出像是推进数的行号。
    let still = ask(Weather::Normal, true, 0, None);
    assert_eq!(still, json!({"consumed": [0, 0, 0, 0], "candidates": null}));
    let zero = json!({"seed0": "0000000000000000", "seed1": "0000000000000000", "weather": "Overcast",
        "holding": false, "npcs": 0, "closes": 1, "observed": null});
    assert_eq!(refused(&core, "swsh.menuClose", zero).0, "INVALID_SEARCH");
}

/// SPEC-SWSH：选项目录只列真实存在的组合，中文名取自名称表，数字和字母是半角。
#[test]
fn options_list_only_combinations_that_exist() {
    let dir = tempfile::tempdir().unwrap();
    let core = gateway(dir.path());
    let events = core.subscribe_events();
    let options = call(&core, "swsh.options", json!({}));
    assert_eq!(
        options["species"].as_array().unwrap().len(),
        encounter::all_species().len()
    );
    assert_eq!(
        options["recommendable"].as_array().unwrap().len(),
        encounter::recommendable_species().count()
    );
    assert_eq!(options["weathers"].as_array().unwrap().len(), 9);
    assert_eq!(options["marks"].as_array().unwrap().len(), 33);
    assert_eq!(options["leads"].as_array().unwrap().len(), 17);
    assert_eq!(options["limits"]["results"], DEFAULT_LIMIT);
    // 形态条目的内部编号与全国图鉴号重叠，不能给界面拿去找图标。
    let species = |key: &str| {
        let all = options["species"].as_array().unwrap();
        all.iter()
            .find(|entry| entry["key"] == key)
            .unwrap()
            .clone()
    };
    assert_eq!(species("Articuno")["dex"], 144);
    assert_eq!(species("Articuno-1")["dex"], Value::Null);
    let named = |list: &Value, key: &str| {
        let all = list.as_array().unwrap();
        all.iter().find(|entry| entry["key"] == key).unwrap()["name"].clone()
    };
    let areas = &options["areas"]["SW"]["symbol"];
    assert_eq!(named(areas, "Rolling Fields (2)"), "煦丽草原（分区2）");
    assert_eq!(named(areas, "Rolling Fields (Ground)"), "煦丽草原（地面）");
    assert_eq!(named(areas, "Route 2"), "2号道路");

    for (version, name) in [(Version::Sword, "SW"), (Version::Shield, "SH")] {
        let kinds = [
            ("static", encounter::static_areas(version).len()),
            (
                "symbol",
                encounter::wild_areas(version, WildKind::Symbol).len(),
            ),
            (
                "hidden",
                encounter::wild_areas(version, WildKind::Hidden).len(),
            ),
            (
                "fishing",
                encounter::wild_areas(version, WildKind::Fishing).len(),
            ),
        ];
        for (kind, count) in kinds {
            let areas = options["areas"][name][kind].as_array().unwrap();
            assert_eq!(areas.len(), count);
            // 每种类型取一个区域的全部天气和宝可梦，逐个都能搜。
            let area = &areas[areas.len() / 2];
            for table in area["tables"].as_array().unwrap() {
                let species = &table["species"][0];
                let request = merge(
                    &bronzong(),
                    json!({"kind": kind, "area": area["key"], "weather": table["weather"],
                        "species": species, "count": 1, "profile": {"version": name}}),
                );
                let job = start(&core, &request);
                assert_eq!(finished(&events, &job)["cancelled"], false);
            }
        }
    }
}

fn save_json(id: &str, name: &str) -> Value {
    json!({"id": id, "name": name, "version": "SW", "tid": 12345, "sid": 54321, "shinyCharm": true, "markCharm": false})
}

fn form() -> Value {
    json!({
        "kind": "static", "area": "Giant's Seat", "weather": "Overcast", "species": "Bronzong",
        "lead": "Cute Charm", "recommended": ["Abra", null, null, null], "kos": 500,
        "menuClose": true, "npcs": 5, "holding": false, "rain": true, "rainTicks": 3,
        "fly": false, "flyAreaLoad": 40, "flyNpcs": 2, "start": 0, "count": 100_000,
        "filter": no_filter(),
    })
}

/// 设置文件按 CFG.1–CFG.5：损坏不覆盖，形状不对不接受，不认识的字段不丢。
#[test]
fn settings_survive_damage_bad_requests_and_newer_versions() {
    let dir = tempfile::tempdir().unwrap();
    let core = gateway(dir.path());
    let path = dir.path().join("swsh").join("settings.json");
    let anchor =
        json!({"seed0": "0123456789abcdef", "seed1": "FEDCBA9876543210", "confirmed": false});
    assert_eq!(call(&core, "swsh.settings", json!({})), json!({}));
    assert!(!path.exists());

    let write = |settings: Value| {
        call(&core, "swsh.saveSettings", json!({"settings": settings}));
    };
    // 没有缺省存档，可以是空列表。
    write(json!({"saves": {"active": "", "saves": []}}));
    write(
        json!({"saves": {"active": "a", "saves": [save_json("a", "主号"), save_json("b", "小号")]}}),
    );
    write(json!({"search": form(), "anchor": anchor}));
    let saved = call(&core, "swsh.settings", json!({}));
    assert_eq!(saved["search"], form());
    assert_eq!(saved["anchor"]["seed0"], "0123456789ABCDEF");
    assert_eq!(saved["saves"]["saves"][1]["name"], "小号");
    // 只存填写的内容，换算出来的值不落盘。
    let text = fs::read_to_string(&path).unwrap();
    assert!(
        !text.to_lowercase().contains("tsv") && !text.contains("card"),
        "{text}"
    );

    // 更新的版本写入的字段：顶层、嵌套和条目级都要留住。
    let mut newer = saved.clone();
    newer["observers"] = json!([{"id": "home"}]);
    newer["search"]["future"] = json!({"x": [1]});
    newer["search"]["filter"]["future"] = json!(1);
    newer["saves"]["future"] = json!(2);
    newer["saves"]["saves"][1]["future"] = json!(3);
    newer["anchor"] = json!({"seed0": "0123456789ABCDEF", "seed1": "FEDCBA9876543210",
        "confirmed": true, "advances": 42});
    fs::write(&path, newer.to_string()).unwrap();
    let mut changed = form();
    changed["kos"] = json!(7);
    write(json!({"search": changed}));
    // 顺序对调、改名后仍按编号认回自己的附加字段。
    write(
        json!({"saves": {"active": "b", "saves": [save_json("b", "改名"), save_json("a", "主号")]}}),
    );
    let kept = call(&core, "swsh.settings", json!({}));
    assert_eq!(kept["observers"], newer["observers"]);
    assert_eq!(kept["search"]["future"], newer["search"]["future"]);
    assert_eq!(kept["search"]["filter"]["future"], 1);
    assert_eq!(kept["search"]["kos"], 7);
    assert_eq!(kept["saves"]["future"], 2);
    assert_eq!(kept["saves"]["saves"][0]["future"], 3);
    assert_eq!(kept["saves"]["saves"][1].get("future"), None);
    assert_eq!(kept["anchor"], newer["anchor"]);
    // 换了 Seed，附在旧 Seed 上的测量信息不能跟过来。
    let manual =
        json!({"seed0": "1111111111111111", "seed1": "2222222222222222", "confirmed": false});
    write(json!({"anchor": manual}));
    assert_eq!(call(&core, "swsh.settings", json!({}))["anchor"], manual);

    // 请求不对：整次不写。
    let before = fs::read(&path).unwrap();
    let nul = "0000000000000000";
    for settings in [
        json!({"profiles": {}}),
        json!({"saves": null}),
        json!({"saves": {"active": "a", "saves": []}}),
        json!({"saves": {"active": "", "saves": [save_json("a", "主号")]}}),
        json!({"saves": {"active": "a", "saves": [save_json("a", "主号"), save_json("a", "小号")]}}),
        json!({"saves": {"active": "a", "saves": [save_json("a", " ")]}}),
        json!({"saves": {"active": "a", "saves": [merge(&save_json("a", "主号"), json!({"tid": 65536}))]}}),
        json!({"saves": {"active": "a", "saves": [merge(&save_json("a", "主号"), json!({"tsv": 1}))]}}),
        json!({"saves": {"active": "a", "saves": [["a", "主号", "SW", 1, 2, true, true]]}}),
        json!({"search": merge(&form(), json!({"extra": 1}))}),
        json!({"search": merge(&form(), json!({"count": 0}))}),
        json!({"search": merge(&form(), json!({"lead": "Pressure"}))}),
        json!({"search": merge(&form(), json!({"filter": {"ivMax": [32, 31, 31, 31, 31, 31]}}))}),
        json!({"anchor": {"seed0": nul, "seed1": nul, "confirmed": false}}),
        json!({"anchor": merge(&manual, json!({"confirmed": true}))}),
        // 前一项合法也不能先写进去。
        json!({"search": form(), "anchor": null}),
    ] {
        let (code, _) = refused(&core, "swsh.saveSettings", json!({"settings": settings}));
        assert_eq!(code, "INVALID_PAYLOAD", "{settings}");
        assert_eq!(fs::read(&path).unwrap(), before, "{settings}");
    }
    for payload in [
        json!({}),
        json!({"settings": []}),
        json!({"settings": {}, "extra": 1}),
    ] {
        assert_eq!(
            refused(&core, "swsh.saveSettings", payload).0,
            "INVALID_PAYLOAD"
        );
    }

    // 原件坏了：读和写都拒绝，原件一个字节也不改。
    let mut missing = form();
    missing.as_object_mut().unwrap().remove("species");
    let missing = json!({"search": missing}).to_string();
    let zero = json!({"anchor": {"seed0": nul, "seed1": nul, "confirmed": true}}).to_string();
    for broken in [
        "{\"saves\":",
        "[1,2]",
        "{\"saves\":{\"active\":\"\",\"saves\":[]},\"saves\":{\"active\":\"\",\"saves\":[]}}",
        "{\"observers\":{\"a\":1,\"a\":2}}",
        "{\"saves\":null}",
        "{\"saves\":[\"\",[]]}",
        "{\"anchor\":[\"0123456789ABCDEF\",\"FEDCBA9876543210\",false]}",
        &missing,
        &zero,
    ] {
        fs::write(&path, broken).unwrap();
        assert_eq!(
            refused(&core, "swsh.settings", json!({})).0,
            "CONFIG_INVALID",
            "{broken}"
        );
        for settings in [
            json!({}),
            json!({"anchor": manual}),
            json!({"search": form()}),
        ] {
            let (code, _) = refused(&core, "swsh.saveSettings", json!({"settings": settings}));
            assert_eq!(code, "CONFIG_INVALID", "{broken}");
            assert_eq!(fs::read(&path).unwrap(), broken.as_bytes());
        }
    }
}

/// 把文件和剪贴板都接到测试里，`path` 为空时相当于玩家在保存对话框里点了取消。
#[derive(Default)]
struct Host {
    inner: HeadlessHostPorts,
    path: Mutex<Option<PathBuf>>,
    suggested: Mutex<String>,
}

impl GatewayHostPorts for Host {
    fn write_clipboard(&self, text: &str) -> Result<(), GatewayError> {
        self.inner.write_clipboard(text)
    }
    fn save_path(&self, name: &str) -> Result<Option<PathBuf>, GatewayError> {
        name.clone_into(&mut self.suggested.lock().unwrap());
        Ok(self.path.lock().unwrap().clone())
    }
    fn toast(&self, event: &TerminalEvent) -> Result<(), GatewayError> {
        self.inner.toast(event)
    }
    fn secret_cipher(&self) -> Arc<dyn SecretCipher> {
        self.inner.secret_cipher()
    }
}

#[test]
fn copies_and_exports_every_row_in_chinese() {
    let dir = tempfile::tempdir().unwrap();
    let host = Arc::new(Host::default());
    let mut options = GatewayOptions::new(dir.path(), dir.path().join("scripts"));
    options.host = host.clone();
    let core = CoreGateway::new(options).unwrap();
    let events = core.subscribe_events();
    let job = start(
        &core,
        &merge(&bronzong(), json!({"start": 10, "count": 2500})),
    );
    finished(&events, &job);

    assert_eq!(
        call(&core, "swsh.copy", json!({"jobId": job}))["rows"],
        2500
    );
    let copied = host.inner.clipboard();
    let lines: Vec<_> = copied.lines().collect();
    assert_eq!(lines.len(), 2501);
    let header: Vec<_> = lines[0]
        .trim_start_matches('\u{feff}')
        .split('\t')
        .collect();
    assert_eq!(header[0], "推进数");
    let row = &page(&core, &job, 2)["rows"][0];
    let cells: Vec<_> = lines[3].split('\t').collect();
    assert_eq!(cells.len(), header.len());
    let cell = |name: &str| cells[header.iter().position(|title| *title == name).unwrap()];
    assert_eq!(cell("推进数"), "12");
    assert_eq!(cell("宝可梦"), row["speciesName"]);
    assert_eq!(cell("宝可梦"), "青铜钟");
    assert_eq!(cell("性格"), row["natureName"]);
    assert_eq!(cell("特性"), row["abilityName"]);
    assert_eq!(cell("PID"), row["pid"]);
    assert_eq!(cell("EC"), row["ec"]);
    assert_eq!(cell("Seed 0"), row["seed0"]);
    assert_eq!(cell("速度"), row["ivs"][5].to_string());

    assert_eq!(
        call(&core, "swsh.copy", json!({"jobId": job, "adv": 12}))["rows"],
        1
    );
    assert_eq!(host.inner.clipboard().lines().nth(1), Some(lines[3]));
    assert_eq!(
        call(&core, "swsh.copy", json!({"jobId": job, "adv": 9}))["rows"],
        0
    );

    // 保存对话框里点了取消：不写文件，也不算错误。
    let export = |format: &str| {
        call(
            &core,
            "swsh.export",
            json!({"jobId": job, "format": format}),
        )
    };
    assert_eq!(export("csv"), json!({"cancelled": true}));
    assert_eq!(*host.suggested.lock().unwrap(), "剑盾搜索结果.csv");
    for (format, separator) in [("csv", ","), ("txt", "\t")] {
        let path = dir.path().join(format!("out.{format}"));
        *host.path.lock().unwrap() = Some(path.clone());
        let saved = export(format);
        assert_eq!(saved["rows"], 2500);
        let text = fs::read_to_string(&path).unwrap();
        assert_eq!(text.lines().count(), 2501);
        assert_eq!(
            text.lines().nth(3).unwrap().split(separator).next(),
            Some("12")
        );
    }
    let _ = refused(
        &core,
        "swsh.export",
        json!({"jobId": job, "format": "xlsx"}),
    );
    let _ = refused(&core, "swsh.export", json!({"jobId": job}));
}
