//! 野生／定点可抓捕闪光策略与目标出闪预校准的按键级回放（FR-14、FR-19、FR-20、FR-26）。
//!
//! 用本应用生成的工程（17、18、20 号库为补丁后的真实文件），在通用脚本运行时上执行真实的
//! `甜甜香气`、`扔球抓捕` 与能力页出闪分支，按标签名给出可控分数，断言最终按键序列与返回值。
//! 同一输入在脚本包原样的库上也跑一遍，留下 0.0.3 原有问题的反例。
//! 需要用户安装的 2.0 脚本包，设置 `FRLG_SCRIPT_PACKAGE` 指向包内 `files` 目录才执行。

use std::{
    cell::RefCell,
    collections::{BTreeMap, BTreeSet},
    fs,
    path::{Path, PathBuf},
    rc::Rc,
};

use ecs_assets::TextDocument;
use ecs_runtime::{
    AdapterError, GamepadSink, LabelEvaluator, RuntimeClock, ScriptExternal, ScriptInput,
    ScriptLocation, ScriptOutput, ScriptProgress, ScriptRuntime, ScriptValue, StickSide,
    VirtualClock, compile_bundle,
};
use frlg_automation::{
    content_digest,
    package::{EXPECTED_SCRIPT_FILE_COUNT, script_corpus, verify_labels},
    precalibration::{Context, FrameScope, Store},
    project::{Entry, PlanSummary, RunOptions, write_project, write_project_with},
};
use frlg_rng::planner::{PlanRequest, search_best_plan};
use serde::Serialize;
use serde_json::json;

fn package() -> Option<PathBuf> {
    std::env::var_os("FRLG_SCRIPT_PACKAGE").map(PathBuf::from)
}

struct Temp(PathBuf);
impl Temp {
    fn new(tag: &str) -> Self {
        let mut bytes = [0; 8];
        getrandom::fill(&mut bytes).unwrap();
        let path = std::env::temp_dir().join(format!(
            "frlg-shiny-{tag}-{:016X}",
            u64::from_ne_bytes(bytes)
        ));
        fs::create_dir_all(&path).unwrap();
        Self(path)
    }
}
impl Drop for Temp {
    fn drop(&mut self) {
        let _ = fs::remove_dir_all(&self.0);
    }
}

fn copy_tree(from: &Path, to: &Path) {
    fs::create_dir_all(to).unwrap();
    for entry in fs::read_dir(from).unwrap() {
        let entry = entry.unwrap();
        let target = to.join(entry.file_name());
        if entry.file_type().unwrap().is_dir() {
            copy_tree(&entry.path(), &target);
        } else {
            fs::copy(entry.path(), target).unwrap();
        }
    }
}

fn golbat_plan() -> PlanSummary {
    let request = PlanRequest {
        game: "fr_nx".into(),
        sid: 38448,
        method: "All Wild Methods".into(),
        category: "Grass".into(),
        location: "Cerulean Cave 1F".into(),
        pokemon: "Golbat".into(),
        min_advances: 3000,
        direct_mode: true,
        direct_seed: Some("7422".into()),
        direct_advances: Some(25296),
        ..PlanRequest::default()
    };
    PlanSummary::from_plan(&search_best_plan(&request, &|| false).unwrap()).unwrap()
}

/// 生成的工程（`patched` 为真）或脚本包原样的库，入口换成 `driver`。
fn project(package: &Path, patched: bool, driver: &str) -> Temp {
    let dir = Temp::new(if patched { "patched" } else { "package" });
    if patched {
        write_project(
            package,
            &dir.0,
            Entry::Formal,
            &golbat_plan(),
            &RunOptions::default(),
            json!({}),
        )
        .unwrap();
    } else {
        copy_tree(&package.join("lib"), &dir.0.join("lib"));
        copy_tree(&package.join("ImgLabel"), &dir.0.join("ImgLabel"));
    }
    fs::write(dir.0.join("main.ecs"), driver).unwrap();
    dir
}

/// 摇杆侧别，对应脚本语言中的 `LS` / `RS`。
#[derive(Clone, Copy, Debug, Eq, PartialEq, Serialize)]
#[serde(rename_all = "snake_case")]
enum StickSideName {
    Left,
    Right,
}

impl From<StickSide> for StickSideName {
    fn from(side: StickSide) -> Self {
        match side {
            StickSide::Left => Self::Left,
            StickSide::Right => Self::Right,
        }
    }
}

/// 虚拟时钟上的单条手柄动作：按键按下/松开或摇杆坐标变化。
#[derive(Clone, Debug, Eq, PartialEq, Serialize)]
#[serde(tag = "kind", rename_all = "snake_case")]
enum InputEvent {
    Button {
        at_ms: u64,
        key: String,
        pressed: bool,
    },
    Stick {
        at_ms: u64,
        side: StickSideName,
        x: u8,
        y: u8,
    },
}

/// 手柄录制状态。与 `Out` 共享，以便在正式轮预热结束后按标记重置时钟原点并开始录制。
struct PadState {
    clock: VirtualClock,
    origin_ms: u64,
    recording: bool,
    held_buttons: BTreeSet<String>,
    sticks: [(u8, u8); 2],
    events: Vec<InputEvent>,
    /// 记录脚本对未按下按键发出的冗余释放（如 `三圣兽抓捕` 中的保护性 `UP UP`/`DOWN UP`），
    /// 供录制端显式核对，避免静默吞掉意外行为。
    ignored_redundant_releases: Vec<(u64, String)>,
}

impl PadState {
    fn new(clock: VirtualClock, recording: bool) -> Self {
        Self {
            clock,
            origin_ms: 0,
            recording,
            held_buttons: BTreeSet::new(),
            sticks: [(128, 128); 2],
            events: Vec::new(),
            ignored_redundant_releases: Vec::new(),
        }
    }

    fn begin_recording(&mut self) {
        assert!(
            self.held_buttons.is_empty(),
            "开始录制时仍有未松开的按键：{:?}",
            self.held_buttons
        );
        assert_eq!(
            self.sticks,
            [(128, 128); 2],
            "开始录制时摇杆未回中：{:?}",
            self.sticks
        );
        self.origin_ms = self.clock.now_ms();
        self.events.clear();
        self.ignored_redundant_releases.clear();
        self.recording = true;
    }

    fn end_recording(&mut self) {
        self.recording = false;
    }
}

struct Pad(Rc<RefCell<PadState>>);
impl GamepadSink for Pad {
    fn apply(&mut self, input: &ScriptInput) -> Result<(), AdapterError> {
        let mut state = self.0.borrow_mut();
        let now = state.clock.now_ms();
        match input {
            ScriptInput::Button { key, pressed } => {
                if *pressed {
                    let inserted = state.held_buttons.insert(key.clone());
                    if state.recording {
                        assert!(inserted, "脚本重复按下已处于按下状态的按键：{key}");
                        let at_ms = now.saturating_sub(state.origin_ms);
                        state.events.push(InputEvent::Button {
                            at_ms,
                            key: key.clone(),
                            pressed: true,
                        });
                    }
                } else if state.held_buttons.remove(key) {
                    if state.recording {
                        let at_ms = now.saturating_sub(state.origin_ms);
                        state.events.push(InputEvent::Button {
                            at_ms,
                            key: key.clone(),
                            pressed: false,
                        });
                    }
                } else if state.recording {
                    let at_ms = now.saturating_sub(state.origin_ms);
                    state.ignored_redundant_releases.push((at_ms, key.clone()));
                }
            }
            ScriptInput::Stick { side, x, y } => {
                let idx = match side {
                    StickSide::Left => 0,
                    StickSide::Right => 1,
                };
                if state.sticks[idx] != (*x, *y) {
                    state.sticks[idx] = (*x, *y);
                    if state.recording {
                        let at_ms = now.saturating_sub(state.origin_ms);
                        state.events.push(InputEvent::Stick {
                            at_ms,
                            side: (*side).into(),
                            x: *x,
                            y: *y,
                        });
                    }
                }
            }
        }
        Ok(())
    }
    fn neutral_for_pause(&mut self) -> Result<(), AdapterError> {
        Ok(())
    }
}

struct Out {
    lines: Vec<String>,
    pad: Rc<RefCell<PadState>>,
}
impl ScriptOutput for Out {
    fn print(&mut self, message: &str, _: &ScriptLocation) -> Result<(), AdapterError> {
        // 录制驱动用这两条标记划定正式录制区间，跳过第 0 轮预热。
        if message == "FLOW_RECORD_BEGIN" {
            self.pad.borrow_mut().begin_recording();
            return Ok(());
        }
        if message == "FLOW_RECORD_END" {
            self.pad.borrow_mut().end_recording();
            return Ok(());
        }
        self.lines.push(message.to_owned());
        Ok(())
    }
    fn alert(&mut self, _: &str, _: &ScriptLocation) -> Result<(), AdapterError> {
        Ok(())
    }
}

/// 按标签名给分；`state` 让一个标签只在指定时机命中。
struct Labels<F: FnMut(&str) -> i32>(F);
impl<F: FnMut(&str) -> i32> LabelEvaluator for Labels<F> {
    fn evaluate(&mut self, label: &str, _: &ScriptLocation) -> Result<i32, AdapterError> {
        Ok((self.0)(label.trim_end_matches(".IL")))
    }
}

/// `OCR` 内建函数，按回调返回模拟识别结果。
struct Ocr<F: FnMut(&[ScriptValue]) -> String>(F);
impl<F: FnMut(&[ScriptValue]) -> String> ScriptExternal for Ocr<F> {
    fn call(
        &mut self,
        module: &str,
        function: &str,
        args: &[ScriptValue],
        _: &ScriptLocation,
    ) -> Result<ScriptValue, AdapterError> {
        assert_eq!((module, function), ("@builtin", "OCR"));
        Ok(ScriptValue::Text((self.0)(args)))
    }
}

struct Replay {
    events: Vec<InputEvent>,
    out: Vec<String>,
    ignored_redundant_releases: Vec<(u64, String)>,
}

impl Replay {
    fn result(&self) -> String {
        self.out
            .iter()
            .find_map(|line| line.strip_prefix("RESULT|"))
            .unwrap_or_else(|| panic!("没有结果行：{:?}", self.out))
            .to_owned()
    }
    fn pressed_keys(&self) -> Vec<&str> {
        self.events
            .iter()
            .filter_map(|event| match event {
                InputEvent::Button {
                    key, pressed: true, ..
                } => Some(key.as_str()),
                _ => None,
            })
            .collect()
    }
    fn pressed(&self, key: &str) -> bool {
        self.pressed_keys().contains(&key)
    }
    /// 「尝试抓捕」之后、抓获后连按 B 之前的按键，即实际投球时的选球序列。
    fn throw_keys(&self) -> Vec<&str> {
        let keys = self.pressed_keys();
        let throw = keys
            .windows(6)
            .position(|w| w == ["RIGHT", "UP", "A", "RIGHT", "RIGHT", "DOWN"])
            .or_else(|| {
                keys.windows(5)
                    .position(|w| w == ["RIGHT", "UP", "A", "RIGHT", "RIGHT"])
            });
        match throw {
            Some(at) => keys[at + 5..]
                .iter()
                .copied()
                .take_while(|key| *key != "B")
                .collect(),
            None => Vec::new(),
        }
    }
}

fn replay_with_ocr(
    dir: &Path,
    labels: impl FnMut(&str) -> i32,
    ocr: impl FnMut(&[ScriptValue]) -> String,
    start_recording: bool,
) -> Replay {
    let bundle = frlg_automation::package::load_bundle(dir, "main.ecs").unwrap();
    let program = compile_bundle(&bundle).unwrap();
    let mut labels = Labels(labels);
    let mut ocr = Ocr(ocr);
    let clock = VirtualClock::default();
    let state = Rc::new(RefCell::new(PadState::new(clock.clone(), start_recording)));
    let mut pad = Pad(Rc::clone(&state));
    let mut out = Out {
        lines: Vec::new(),
        pad: Rc::clone(&state),
    };
    let mut runtime = ScriptRuntime::new("shiny", program, clock.clone(), &mut pad, &mut labels)
        .with_output(&mut out)
        .with_external(&mut ocr);
    let mut finished = false;
    for _ in 0..200_000 {
        match runtime.poll(10_000).unwrap() {
            ScriptProgress::Waiting(ms) => {
                clock.advance(u64::from(ms));
            }
            ScriptProgress::Finished => {
                finished = true;
                break;
            }
            _ => {}
        }
    }
    assert!(finished, "脚本在虚拟时钟上未在轮询上限内结束");
    drop(runtime);
    let state = state.borrow();
    assert!(
        state.held_buttons.is_empty(),
        "脚本结束时仍有未松开的按键：{:?}",
        state.held_buttons
    );
    assert_eq!(
        state.sticks,
        [(128, 128); 2],
        "脚本结束时摇杆未回中：{:?}",
        state.sticks
    );
    Replay {
        events: state.events.clone(),
        out: out.lines,
        ignored_redundant_releases: state.ignored_redundant_releases.clone(),
    }
}

fn replay(dir: &Path, labels: impl FnMut(&str) -> i32, ocr: &'static str) -> Replay {
    replay_with_ocr(dir, labels, move |_| ocr.to_owned(), true)
}

/// 仅「时差检测」判闪：精灵图普通 68、闪光 0；等待就绪时先命中时差检测，再命中抓捕就绪，投球即抓获。
fn timing_only() -> impl FnMut(&str) -> i32 {
    let mut timing = false;
    move |label| match label {
        "时差检测" if !timing => {
            timing = true;
            100
        }
        "抓捕就绪" if timing => 100,
        "我方HP" | "抓获成功" => 100,
        "042_大嘴蝠" => 68,
        _ => 0,
    }
}

/// 精灵图判闪：普通 68、闪光 100，不出现时差检测；抓捕就绪即投球，投球即抓获。
fn sprite_shiny() -> impl FnMut(&str) -> i32 {
    |label| match label {
        "抓捕就绪" | "我方HP" | "抓获成功" => 100,
        "042_大嘴蝠" => 68,
        "042_大嘴蝠_闪" => 100,
        _ => 0,
    }
}

/// 直接调用 18 号库 `扔球抓捕`：遭遇大嘴蝠（42），初次精灵图判定为 0。
fn capture_driver(target: u16, stop: u8, record: u8, keep: u8) -> String {
    format!(
        "$p = 设置普通闪光策略({target}, {stop}, {record}, 1000)\n$q = 麻痹点到为止配置(0, 0)\n$r = 扔球抓捕(42, {keep}, 0)\n$e = 读取最近出闪检测结果()\nPRINT \"RESULT|\" & $r & \"|\" & $e\n"
    )
}

/// FR-14：时差判闪与精灵图判闪共用停机、录像与选球判断。
#[test]
fn timing_shiny_uses_the_same_stop_video_and_ball_policy() {
    let Some(package) = package() else {
        eprintln!("未设置 FRLG_SCRIPT_PACKAGE，跳过闪光策略回放");
        return;
    };
    // 反例（0.0.3 原样）：目标百变怪、遇大嘴蝠、开非目标停机与录像，时差判闪后不录像，继续投球并抓获。
    let original = replay(
        &project(&package, false, &capture_driver(132, 1, 1, 1)).0,
        timing_only(),
        "",
    );
    assert_eq!(original.result(), "1|1");
    assert!(!original.pressed("CAPTURE"));
    // 反例：目标就是大嘴蝠，先 DOWN 选抓捕球又 UP 回到大师球。
    let original = replay(
        &project(&package, false, &capture_driver(42, 1, 1, 1)).0,
        timing_only(),
        "",
    );
    assert_eq!(original.throw_keys(), ["DOWN", "UP", "A", "A"]);
    assert!(original.out.iter().any(|l| l == "移动到大师球"));

    // 修复后，与归档版相同：
    // 非目标、开停机：录像后返回 −1，不再投球。
    let fixed = replay(
        &project(&package, true, &capture_driver(132, 1, 1, 1)).0,
        timing_only(),
        "",
    );
    assert_eq!(fixed.result(), "-1|1");
    assert!(fixed.pressed("CAPTURE"));
    assert!(fixed.throw_keys().is_empty() && !fixed.pressed("A"));
    // 目标闪光、继续抓捕：只按 DOWN 选抓捕球，不回到大师球。
    let fixed = replay(
        &project(&package, true, &capture_driver(42, 1, 1, 1)).0,
        timing_only(),
        "",
    );
    assert_eq!(fixed.result(), "1|1");
    assert_eq!(fixed.throw_keys(), ["DOWN", "A", "A"]);
    assert!(fixed.pressed("CAPTURE"));
    // 目标闪光、不继续抓捕：录像后停机保留闪光个体。
    let fixed = replay(
        &project(&package, true, &capture_driver(42, 1, 1, 0)).0,
        timing_only(),
        "",
    );
    assert_eq!(fixed.result(), "-1|1");
    assert!(!fixed.pressed("A"));
    // 非目标、关停机、关录像、关继续抓捕：当作校准用个体继续抓，用大师球位，不录像。
    let fixed = replay(
        &project(&package, true, &capture_driver(132, 0, 0, 0)).0,
        timing_only(),
        "",
    );
    assert_eq!(fixed.result(), "1|1");
    assert_eq!(fixed.throw_keys(), ["A", "A"]);
    assert!(!fixed.pressed("CAPTURE"));
}

fn mewtwo_plan() -> PlanSummary {
    let request = PlanRequest {
        game: "fr_nx".into(),
        sid: 38448,
        method: "Static 1".into(),
        category: "Legend".into(),
        pokemon: "Mewtwo".into(),
        min_advances: 3000,
        direct_mode: true,
        direct_seed: Some("7422".into()),
        direct_advances: Some(25296),
        ..PlanRequest::default()
    };
    PlanSummary::from_plan(&search_best_plan(&request, &|| false).unwrap()).unwrap()
}

/// 定点超梦（150）的工程：`patched` 为真时由本应用生成，否则是脚本包原样的库。
fn static_project(package: &Path, patched: bool, driver: &str) -> Temp {
    let dir = Temp::new(if patched { "static" } else { "static-package" });
    if patched {
        let project = write_project(
            package,
            &dir.0,
            Entry::Formal,
            &mewtwo_plan(),
            &RunOptions {
                record_shiny_video: true,
                ..RunOptions::default()
            },
            json!({}),
        )
        .unwrap();
        let policy = &project.manifest["runtime_overrides"]["non_target_shiny"];
        assert_eq!(policy["routes"], "static_capture");
        assert!(policy["files"]["lib/17_获取_野生目标.ecs"].is_null());
    } else {
        copy_tree(&package.join("lib"), &dir.0.join("lib"));
        copy_tree(&package.join("ImgLabel"), &dir.0.join("ImgLabel"));
    }
    fs::write(dir.0.join("main.ecs"), driver).unwrap();
    dir
}

/// 仅「时差检测」判闪的超梦：精灵图普通 68、闪光 0。
fn mewtwo_timing_only() -> impl FnMut(&str) -> i32 {
    let mut timing = false;
    move |label| match label {
        "时差检测" if !timing => {
            timing = true;
            100
        }
        "抓捕就绪" if timing => 100,
        "我方HP" | "抓获成功" => 100,
        "150_超梦" => 68,
        _ => 0,
    }
}

/// FR-26：定点可抓捕目标（超梦）开启录像与「出闪后继续抓捕」，精灵图漏判、只有时差检测命中时，
/// 补丁后录像并只按 DOWN 选抓捕球；0.0.3 原样不录像且 DOWN 后立刻 UP 回到大师球。
#[test]
fn static_capture_target_timing_shiny_records_and_keeps_the_capture_ball() {
    let Some(package) = package() else {
        eprintln!("未设置 FRLG_SCRIPT_PACKAGE，跳过定点闪光策略回放");
        return;
    };
    let driver = |keep: u8| {
        format!(
            "$p = 设置普通闪光策略(150, 1, 1, 1000)\n$q = 麻痹点到为止配置(0, 0)\n$r = 扔球抓捕(150, {keep}, 0)\n$e = 读取最近出闪检测结果()\nPRINT \"RESULT|\" & $r & \"|\" & $e\n"
        )
    };
    let original = replay(
        &static_project(&package, false, &driver(1)).0,
        mewtwo_timing_only(),
        "",
    );
    assert_eq!(original.result(), "1|1");
    assert_eq!(original.throw_keys(), ["DOWN", "UP", "A", "A"]);
    assert!(!original.pressed("CAPTURE"));

    let fixed = replay(
        &static_project(&package, true, &driver(1)).0,
        mewtwo_timing_only(),
        "",
    );
    assert_eq!(fixed.result(), "1|1");
    assert_eq!(fixed.throw_keys(), ["DOWN", "A", "A"]);
    assert!(fixed.pressed("CAPTURE"));
    // 不继续抓捕：录像后返回 −1 停机，保留闪光个体。
    let fixed = replay(
        &static_project(&package, true, &driver(0)).0,
        mewtwo_timing_only(),
        "",
    );
    assert_eq!(fixed.result(), "-1|1");
    assert!(fixed.pressed("CAPTURE") && !fixed.pressed("A"));
}

/// FR-47：三圣鸟（144/145/146）同样经过 18 号库 `扔球抓捕`，在正式版与时间轴两个入口下，
/// 时差判闪都必须录像并保住抓捕球位；不继续抓捕时录像后返回 -1 且不按 A。
#[test]
fn fr47_legendary_birds_record_and_keep_the_capture_ball_on_both_entries() {
    let Some(package) = package() else {
        eprintln!("未设置 FRLG_SCRIPT_PACKAGE，跳过三圣鸟闪光策略回放");
        return;
    };
    let birds = [
        (144u16, "Articuno", "144_急冻鸟"),
        (145u16, "Zapdos", "145_闪电鸟"),
        (146u16, "Moltres", "146_火焰鸟"),
    ];
    for (dex, pokemon, normal_label) in birds {
        let request = PlanRequest {
            game: "fr_nx".into(),
            sid: 25296,
            method: "Static 1".into(),
            category: "Legend".into(),
            pokemon: pokemon.into(),
            min_advances: 3000,
            direct_mode: true,
            direct_seed: Some("7422".into()),
            direct_advances: Some(25296),
            ..PlanRequest::default()
        };
        let plan = PlanSummary::from_plan(&search_best_plan(&request, &|| false).unwrap()).unwrap();
        for entry in [Entry::Formal, Entry::Timeline] {
            for keep in [1u8, 0u8] {
                let dir = Temp::new(&format!("fr47-{dex}-{keep}"));
                let project = write_project(
                    &package,
                    &dir.0,
                    entry,
                    &plan,
                    &RunOptions {
                        record_shiny_video: true,
                        continue_capture_after_shiny: keep == 1,
                        ..RunOptions::default()
                    },
                    json!({}),
                )
                .unwrap();
                let policy = &project.manifest["runtime_overrides"]["non_target_shiny"];
                assert_eq!(
                    policy["routes"], "static_capture",
                    "{pokemon} {entry:?} keep={keep}: {policy}"
                );
                let driver = format!(
                    "$p = 设置普通闪光策略({dex}, 1, 1, 1000)\n$q = 麻痹点到为止配置(0, 0)\n$r = 扔球抓捕({dex}, {keep}, 0)\n$e = 读取最近出闪检测结果()\nPRINT \"RESULT|\" & $r & \"|\" & $e\n"
                );
                fs::write(dir.0.join("main.ecs"), driver).unwrap();
                let mut timing = false;
                let scores = move |label: &str| match label {
                    "时差检测" if !timing => {
                        timing = true;
                        100
                    }
                    "抓捕就绪" if timing => 100,
                    "我方HP" | "抓获成功" => 100,
                    name if name == normal_label => 68,
                    _ => 0,
                };
                let run = replay(&dir.0, scores, "");
                assert!(run.pressed("CAPTURE"), "{pokemon} {entry:?} keep={keep}");
                if keep == 1 {
                    assert_eq!(run.result(), "1|1", "{pokemon} {entry:?}");
                    assert_eq!(run.throw_keys(), ["DOWN", "A", "A"], "{pokemon} {entry:?}");
                } else {
                    assert_eq!(run.result(), "-1|1", "{pokemon} {entry:?}");
                    assert!(!run.pressed("A"), "{pokemon} {entry:?}");
                }
            }
        }
    }
}

/// 17 号库 `甜甜香气` 的真实遭遇流程：OCR 读出名称，精灵图判闪后按两个开关决定是否抓捕。
fn sweet_scent_driver(target: u16, stop: u8, keep: u8) -> String {
    format!(
        "$p = 设置普通闪光策略({target}, {stop}, 0, 1000)\n$q = 麻痹点到为止配置(0, 0)\n$t = 甜甜香气(1000, {target}, 60, 1, {keep})\n$r = 甜甜香气(1000, {target}, 60, 1, {keep})\n$d = 读取获取结果图鉴编号()\n$e = 读取最近出闪检测结果()\nPRINT \"RESULT|\" & $r & \"|\" & $d & \"|\" & $e\n"
    )
}

/// FR-19：关闭「非目标闪光时停止」后，非目标闪光在 17 号库、抓捕与能力页都继续。
#[test]
fn non_target_shiny_continues_through_encounter_capture_and_summary() {
    let Some(package) = package() else {
        eprintln!("未设置 FRLG_SCRIPT_PACKAGE，跳过闪光策略回放");
        return;
    };
    // 反例（0.0.3 原样）：目标百变怪、遇闪光大嘴蝠，关停机、关继续抓捕，17 号库直接返回 −1。
    let original = replay(
        &project(&package, false, &sweet_scent_driver(132, 0, 0)).0,
        sprite_shiny(),
        "GOLBAT",
    );
    assert_eq!(original.result(), "-1|42|1");
    // 修复后：关停机即继续抓捕，抓获返回 1，用大师球位。
    let fixed = replay(
        &project(&package, true, &sweet_scent_driver(132, 0, 0)).0,
        sprite_shiny(),
        "GOLBAT",
    );
    assert_eq!(fixed.result(), "1|42|1");
    assert_eq!(fixed.throw_keys(), ["A", "A"]);
    // 开停机：返回 −1，不进入抓捕。
    let fixed = replay(
        &project(&package, true, &sweet_scent_driver(132, 1, 0)).0,
        sprite_shiny(),
        "GOLBAT",
    );
    assert_eq!(fixed.result(), "-1|42|1");
    assert!(fixed.throw_keys().is_empty());
    // 目标闪光、关继续抓捕：仍停机保留。
    let fixed = replay(
        &project(&package, true, &sweet_scent_driver(42, 0, 0)).0,
        sprite_shiny(),
        "GOLBAT",
    );
    assert_eq!(fixed.result(), "-1|42|1");

    // 能力页：取生成入口里真实的出闪分支与 `处理能力页出闪`，按遭遇类型、物种命中与开关回放。
    let dir = Temp::new("summary");
    let main = write_project(
        &package,
        &dir.0,
        Entry::Formal,
        &golbat_plan(),
        &RunOptions::default(),
        json!({}),
    )
    .unwrap()
    .main;
    let main = fs::read_to_string(main).unwrap();
    let branch = summary_branch(&main);
    let action = function(&main, "FUNC 处理能力页出闪");
    let summary = |hit: u8, stop: u8| {
        let driver = format!(
            "$道具乱数模式 = 0\n$识图阈值 = 60\n$遭遇类型 = 2\n$本轮物种命中 = {hit}\n$非目标闪光停止 = {stop}\n$目标全国图鉴编号 = 42\n$p = 设置普通闪光策略(132, {stop}, 1, 1000)\n$r = 能力页()\n$e = 读取最近出闪检测结果()\nPRINT \"RESULT|\" & $r & \"|\" & $e\nFUNC 能力页(): INT\n{branch}    RETURN 1\nENDFUNC\n{action}"
        );
        let dir = project(&package, true, &driver);
        replay(&dir.0, |label| if label == "出闪" { 100 } else { 0 }, "")
    };
    // 非目标、关停机：记录并继续反查校准（返回 1），录像一次。
    let page = summary(0, 0);
    assert_eq!(page.result(), "1|1");
    assert!(
        page.out
            .iter()
            .any(|l| l == "非目标闪光能力页，按配置继续反查校准")
    );
    // 非目标、开停机：停止（返回 0）。
    assert_eq!(summary(0, 1).result(), "0|1");
    // 目标：停止。
    assert_eq!(summary(1, 0).result(), "0|1");
}

/// 入口中普通能力页的出闪分支（第一处），保留原缩进。
fn summary_branch(main: &str) -> String {
    let start = main
        .find("    IF $道具乱数模式 == 0 and @出闪 >= $识图阈值\n")
        .unwrap();
    let end = start + main[start..].find("\n    ENDIF\n").unwrap() + "\n    ENDIF\n".len();
    main[start..end].to_owned()
}

fn function(main: &str, signature: &str) -> String {
    let start = main.find(&format!("\n{signature}")).unwrap() + 1;
    let end = start + main[start..].find("\nENDFUNC").unwrap() + "\nENDFUNC\n".len();
    main[start..end].to_owned()
}

/// FR-20：确认配置目标出闪后提前结束，也保存本轮实际使用的修正；其余情况不写。
#[test]
fn target_shiny_stop_saves_the_round_precalibration() {
    let Some(package) = package() else {
        eprintln!("未设置 FRLG_SCRIPT_PACKAGE，跳过目标出闪预校准回放");
        return;
    };
    let mut plan = golbat_plan();
    plan.species_id = 132;
    let options = RunOptions {
        update_precalibration: true,
        ..RunOptions::default()
    };
    let context = Context::for_run(&plan, &options, Entry::Formal).unwrap();
    let scope = FrameScope::for_run(&options).unwrap();
    let dir = Temp::new("precal");
    let generated = write_project_with(
        &package,
        &dir.0.join("project"),
        Entry::Formal,
        &plan,
        &options,
        json!({}),
        Some((&context, &scope, None)),
    )
    .unwrap();
    assert_eq!(
        generated.manifest["precalibration"]["target_shiny_success"],
        json!({"enabled": true, "species_id": 132})
    );
    let main = fs::read_to_string(&generated.main).unwrap();
    // 战斗判闪停止处（`本轮流程结果 == -1`）与能力页出闪处各调用一次。
    assert!(main.contains("        IF $本轮流程结果 == -1\n            $预校准目标出闪写回结果 = 记录目标出闪预校准(0)\n"));
    let record = function(&main, "FUNC 记录目标出闪预校准");
    let action = function(&main, "FUNC 处理能力页出闪");
    assert!(action.contains("    $预校准目标出闪写回结果 = 记录目标出闪预校准(1)\nENDFUNC"));

    // 以本轮实际使用的修正（Seed −3、帧 +12）回放。
    let run = |round: i64, item: u8, observed: u16, stage: u8, hit: u8| {
        let evidence = if stage == 0 {
            format!("$x = 记录最近出闪检测({observed})\n$r = 记录目标出闪预校准(0)\n")
        } else {
            format!("$目标全国图鉴编号 = {observed}\nCALL 处理能力页出闪\n$r = 0\n")
        };
        let driver = format!(
            "$更新预校准 = 1\n$道具乱数模式 = {item}\n$循环计数 = {round}\n$Seed累计修正索引 = -3\n$TV首轮固定推进帧 = 675\n$消耗帧实际执行修正量 = 687\n$本轮物种命中 = {hit}\n$目标全国图鉴编号 = 132\n$p = 设置普通闪光策略(132, 1, 0, 1000)\n{evidence}PRINT \"RESULT|\" & $r\n{record}{action}"
        );
        let dir = project(&package, true, &driver);
        replay(&dir.0, |_| 0, "")
            .out
            .into_iter()
            .find(|line| line.starts_with("PRECALIBRATION_UPDATE"))
    };
    let store = Store::new(dir.0.join("store.json"));
    for stage in [0, 1] {
        let marker = run(1, 0, 132, stage, 1).expect("目标出闪应输出证据");
        assert!(marker.contains(&format!(
            "|EVIDENCE=TARGET_SHINY|GAME=FR|NX=1|MODE={}|",
            context.seed_mode
        )));
        assert!(marker.ends_with(&format!(
            "|SEED_INDEX=-3|FRAME_PRE=12|FRAME_ENABLED=1|TARGET_DEX=132|ROUND=1|SHINY_STAGE={stage}|SHINY_END=1"
        )));
        // 未冻结目标（开关关闭时生成的工程）或目标不同：拒绝，原件不变。
        assert!(
            store
                .update_from_output(&context, &scope, None, &marker)
                .is_err()
        );
        assert!(
            store
                .update_from_output(&context, &scope, Some(42), &marker)
                .is_err()
        );
        assert!(!dir.0.join("store.json").exists());
        let saved = store
            .update_from_output(&context, &scope, Some(132), &marker)
            .unwrap()
            .unwrap();
        assert_eq!((saved.seed_ns1, saved.frame_ns1), (Some(-3), Some(12)));
        fs::remove_file(dir.0.join("store.json")).unwrap();
    }
    // 非目标、道具模式、第 0 轮、能力页物种未命中：都不输出证据。
    assert_eq!(run(1, 0, 42, 0, 1), None);
    assert_eq!(run(1, 0, 42, 1, 1), None);
    assert_eq!(run(1, 1, 132, 0, 1), None);
    assert_eq!(run(0, 0, 132, 0, 1), None);
    assert_eq!(run(1, 0, 132, 1, 0), None);

    // 道具乱数模式或孵蛋时不注入。
    let item = RunOptions {
        item_rng_mode: true,
        party_empty_slots: 2,
        ..options.clone()
    };
    let item_context = Context::for_run(&plan, &item, Entry::Formal).unwrap();
    let generated = write_project_with(
        &package,
        &dir.0.join("item"),
        Entry::Formal,
        &plan,
        &item,
        json!({}),
        Some((&item_context, &scope, None)),
    )
    .unwrap();
    assert_eq!(
        generated.manifest["precalibration"]["target_shiny_success"]["enabled"],
        false
    );
    assert!(
        !fs::read_to_string(&generated.main)
            .unwrap()
            .contains("记录目标出闪预校准")
    );
}

/// FR-39：目标出闪证据在时间轴入口与定点路线也成立：完整工程能编译；定点能力页的
/// `$本轮物种命中` 来自入口的全局初值 1，只有野生识别同步会改成 0；回放得到的证据能按定点上下文保存。
#[test]
fn target_shiny_evidence_compiles_and_saves_for_timeline_and_static_routes() {
    let Some(package) = package() else {
        eprintln!("未设置 FRLG_SCRIPT_PACKAGE，跳过时间轴与定点的目标出闪预校准");
        return;
    };
    let options = RunOptions {
        update_precalibration: true,
        ..RunOptions::default()
    };
    let scope = FrameScope::for_run(&options).unwrap();
    for (entry, plan) in [
        (Entry::Timeline, golbat_plan()),
        (Entry::Formal, mewtwo_plan()),
        (Entry::Timeline, mewtwo_plan()),
    ] {
        let species = plan.species_id;
        let context = Context::for_run(&plan, &options, entry).unwrap();
        let dir = Temp::new("precal-routes");
        let generated = write_project_with(
            &package,
            &dir.0.join("project"),
            entry,
            &plan,
            &options,
            json!({}),
            Some((&context, &scope, None)),
        )
        .unwrap();
        assert_eq!(
            generated.manifest["precalibration"]["target_shiny_success"],
            json!({"enabled": true, "species_id": species}),
            "{entry:?} {species}"
        );
        // 补丁后的完整工程能编译。
        let bundle = frlg_automation::package::load_bundle(&generated.dir, "main.ecs").unwrap();
        compile_bundle(&bundle).unwrap_or_else(|e| panic!("{entry:?} {species}: {e}"));
        let main = fs::read_to_string(&generated.main).unwrap();
        assert!(
            main.contains("\n$本轮物种命中 = 1\n"),
            "{entry:?} 缺少全局初值"
        );
        let sync = function(&main, "FUNC 同步野生目标识别结果");
        assert_eq!(
            main.matches("$本轮物种命中 = 0").count(),
            sync.matches("$本轮物种命中 = 0").count(),
            "{entry:?}：只有野生识别同步会清除命中"
        );
        let record = function(&main, "FUNC 记录目标出闪预校准");
        let action = function(&main, "FUNC 处理能力页出闪");
        let store = Store::new(dir.0.join("store.json"));
        for stage in [0u8, 1] {
            let evidence = if stage == 0 {
                format!("$x = 记录最近出闪检测({species})\n$r = 记录目标出闪预校准(0)\n")
            } else {
                format!("$目标全国图鉴编号 = {species}\nCALL 处理能力页出闪\n$r = 0\n")
            };
            let driver = format!(
                "$更新预校准 = 1\n$道具乱数模式 = 0\n$循环计数 = 2\n$Seed累计修正索引 = 4\n$TV首轮固定推进帧 = 0\n$消耗帧实际执行修正量 = -6\n$本轮物种命中 = 1\n$目标全国图鉴编号 = {species}\n$p = 设置普通闪光策略({species}, 1, 0, 1000)\n{evidence}PRINT \"RESULT|\" & $r\n{record}{action}"
            );
            let project = if plan.is_wild() {
                project(&package, true, &driver)
            } else {
                static_project(&package, true, &driver)
            };
            let marker = replay(&project.0, |_| 0, "")
                .out
                .into_iter()
                .find(|line| line.starts_with("PRECALIBRATION_UPDATE"))
                .unwrap_or_else(|| panic!("{entry:?} {species} {stage}：应输出证据"));
            assert!(
                marker.ends_with(&format!(
                    "|TARGET_DEX={species}|ROUND=2|SHINY_STAGE={stage}|SHINY_END=1"
                )),
                "{marker}"
            );
            let saved = store
                .update_from_output(&context, &scope, Some(species), &marker)
                .unwrap()
                .unwrap();
            assert_eq!(saved.seed_ns1, Some(4), "{entry:?} {species} {stage}");
            fs::remove_file(dir.0.join("store.json")).unwrap();
        }
    }
}

// ============================================================================
// Issue #10 P1：在虚拟时钟上录制 0.0.3 脚本的按键与摇杆对照数据
// ============================================================================

/// 录制时统一使用的固定等待毫秒：目标等待（$F2）与电视等待（$TV等待MS）。
const RECORD_TARGET_WAIT_MS: u32 = 3000;
const RECORD_TV_WAIT_MS: u32 = 1000;
/// 0.0.3 主脚本默认的钓鱼最长等待（`$钓鱼最长时间 = 6500`）。
const RECORD_FISHING_MAX_MS: u32 = 6500;
const RECORD_THRESHOLD: u32 = 60;

#[derive(Serialize)]
struct WaitSpec {
    target_ms: Option<u32>,
    tv_ms: Option<u32>,
}

#[derive(Serialize)]
struct SourceFileHash {
    path: String,
    sha256: String,
}

#[derive(Serialize)]
struct FlowReferenceFixture {
    schema_version: u32,
    route: String,
    version: String,
    round: String,
    use_tv: bool,
    wait_ms: WaitSpec,
    script_version: String,
    corpus_sha256: String,
    source_files: Vec<SourceFileHash>,
    simulated_inputs: Vec<String>,
    events: Vec<InputEvent>,
}

/// 全部对照数据文件的 SHA-256 清单，防止任意单毫秒或单字节误改绕过结构检查。
#[derive(Serialize)]
struct FlowReferenceManifest {
    schema_version: u32,
    script_version: String,
    corpus_sha256: String,
    files: BTreeMap<String, String>,
}

/// 校验环境变量 `FRLG_SCRIPT_PACKAGE` 指向完整的 0.0.3 脚本包；未设置、空值或版本不符均显式报错。
fn require_verified_package_from(raw: Option<std::ffi::OsString>) -> Result<(PathBuf, String), String> {
    let raw = raw.filter(|value| !value.is_empty()).ok_or_else(|| {
        "未设置环境变量 FRLG_SCRIPT_PACKAGE，无法录制对照数据；请指向 0.0.3 脚本包的 files 目录"
            .to_owned()
    })?;
    let dir = PathBuf::from(raw);
    let corpus = script_corpus(&dir)
        .map_err(|err| format!("读取 FRLG_SCRIPT_PACKAGE 脚本指纹失败：{err}"))?;
    if corpus.count != EXPECTED_SCRIPT_FILE_COUNT || corpus.version != Some("0.0.3") {
        return Err(format!(
            "脚本包版本与 0.0.3 不符：count={}（期望 {}），version={:?}，sha256={}",
            corpus.count, EXPECTED_SCRIPT_FILE_COUNT, corpus.version, corpus.sha256
        ));
    }
    let label_version = verify_labels(&dir)?;
    if label_version != "0.0.3" {
        return Err(format!("脚本包标签版本与 0.0.3 不符：{label_version}"));
    }
    Ok((dir, corpus.sha256))
}

/// 从主脚本按精确函数名提取 `FUNC ... ENDFUNC` 整段源码，供与 `lib/` 联合编译执行。
fn extract_main_function(main_text: &str, name: &str) -> String {
    let mut matches = Vec::new();
    let mut offset = 0;
    for line in main_text.split_inclusive('\n') {
        let trimmed = line.trim_end_matches(['\r', '\n']);
        if let Some(rest) = trimmed.strip_prefix("FUNC ")
            && let Some(after) = rest.strip_prefix(name)
            && (after.is_empty() || after.starts_with('('))
        {
            matches.push(offset);
        }
        offset += line.len();
    }
    assert_eq!(
        matches.len(),
        1,
        "主脚本中函数 `{name}` 匹配数量为 {}，期望恰好 1 处",
        matches.len()
    );
    let start = matches[0];
    let rest = &main_text[start..];
    let mut end_rel = None;
    let mut cursor = 0;
    for line in rest.split_inclusive('\n') {
        cursor += line.len();
        if line.trim_end_matches(['\r', '\n']) == "ENDFUNC" {
            end_rel = Some(cursor);
            break;
        }
    }
    let end_rel = end_rel.unwrap_or_else(|| panic!("主脚本中函数 `{name}` 缺少 ENDFUNC"));
    rest[..end_rel].replace("\r\n", "\n")
}

/// 从主脚本按唯一起止标记截取原句片段（含起标记、不含止标记）；截取不到或不唯一时报错。
fn extract_main_snippet(
    main_text: &str,
    label: &str,
    start_marker: &str,
    end_marker: &str,
) -> Result<String, String> {
    let normalized = main_text.replace("\r\n", "\n");
    let start_matches: Vec<usize> = normalized
        .match_indices(start_marker)
        .map(|(idx, _)| idx)
        .collect();
    if start_matches.len() != 1 {
        return Err(format!(
            "主脚本片段 `{label}` 起始标记匹配 {} 次（期望恰好 1 次）：{start_marker:?}",
            start_matches.len()
        ));
    }
    let end_matches: Vec<usize> = normalized
        .match_indices(end_marker)
        .map(|(idx, _)| idx)
        .collect();
    if end_matches.len() != 1 {
        return Err(format!(
            "主脚本片段 `{label}` 结束标记匹配 {} 次（期望恰好 1 次）：{end_marker:?}",
            end_matches.len()
        ));
    }
    let start = start_matches[0];
    let end = end_matches[0];
    if start >= end {
        return Err(format!(
            "主脚本片段 `{label}` 起始位置 ({start}) 不早于结束位置 ({end})"
        ));
    }
    Ok(normalized[start..end].to_owned())
}

struct MainExtracts {
    helpers: String,
    load_save_snippet: String,
    parity_menu_snippet: String,
}

/// 取出主脚本里的看电视、打开能力页、喂糖收尾、御三家菜单剩余等待函数，以及读档/调整奇偶原句片段，
/// 保留原样与 `lib/` 一起编译。
fn extract_main_sources(package: &Path) -> MainExtracts {
    let main_path = package.join(Entry::Formal.file_name());
    let main_doc = TextDocument::read(&main_path)
        .unwrap_or_else(|err| panic!("读取主脚本失败：{} ({err})", main_path.display()));
    let main_text = main_doc.text();
    let names = [
        "执行TV等待流程",
        "执行钓鱼背包TV等待流程",
        "选择道具乱数本轮捕获位置",
        "反查_队伍页按上移次数选择目标",
        "打开能力值识图页面",
        "孵蛋流程_选择队伍槽",
        "孵蛋流程_打开指定槽能力页",
        "孵蛋流程_喂糖后打开蛋能力页",
        "御三家计算菜单剩余等待",
    ];
    let mut helpers = String::new();
    for name in names {
        helpers.push_str(&extract_main_function(main_text, name));
        helpers.push('\n');
    }
    let load_save_snippet = extract_main_snippet(
        main_text,
        "读档",
        "    A DOWN#进入存档",
        "\n\n    IF $循环计数 == 0 and $第0轮游戏设置检查 == 1 and $游戏设置检查完成 == 0",
    )
    .unwrap_or_else(|err| panic!("{err}"));
    let parity_menu_snippet = extract_main_snippet(
        main_text,
        "调整奇偶",
        "    $御三家F2执行等待MS = $F2等待MS",
        "\n\n    # 从背包启动Teachy TV时",
    )
    .unwrap_or_else(|err| panic!("{err}"));
    MainExtracts {
        helpers,
        load_save_snippet,
        parity_menu_snippet,
    }
}

fn sha256_bytes_hex(bytes: &[u8]) -> String {
    content_digest(bytes)
        .iter()
        .map(|b| format!("{b:02x}"))
        .collect()
}

fn sha256_file_hex(path: &Path) -> String {
    let bytes = fs::read(path).unwrap_or_else(|err| panic!("读取 {} 失败：{err}", path.display()));
    sha256_bytes_hex(&bytes)
}

fn source_hashes(package: &Path, rel_paths: &[&str]) -> Vec<SourceFileHash> {
    let mut paths: Vec<&str> = rel_paths.to_vec();
    paths.sort_unstable();
    paths.dedup();
    paths
        .into_iter()
        .map(|rel| SourceFileHash {
            path: rel.to_owned(),
            sha256: sha256_file_hex(&package.join(rel)),
        })
        .collect()
}

#[derive(Clone, Copy)]
enum TvKind {
    /// 路线不支持看电视（如御三家）。
    None,
    /// 通过 Y 键打开电视（`执行TV等待流程`），第 0 轮等待 0 ms，正式轮等待 1000 ms。
    YKey,
    /// 从背包打开电视（普通钓鱼 `执行钓鱼背包TV等待流程`），第 0 轮与正式轮均等待 1000 ms。
    FishingBag,
    /// 狩猎地带内走到位后从背包打开电视（`狩猎区执行TV等待`），第 0 轮与正式轮均等待 1000 ms。
    SafariBag,
}

#[derive(Clone, Copy)]
enum SimMode {
    /// 纯领取定点，无需识图或 OCR。
    None,
    /// 静态战斗定点（非引梦貘人）：模拟普通精灵图分 80、抓捕就绪/我方HP/抓获成功各 100。
    StaticBattle {
        normal_label: &'static str,
    },
    /// 引梦貘人：静态战斗外额外模拟 `@引梦游戏厅 = 100` 以在固定对话后退出循环。
    HypnoBattle,
    /// 草丛/冲浪野生遭遇：OCR 返回 `GOLBAT`，模拟普通精灵图与直接抓获。
    WildSweetScent,
    /// 普通钓鱼：模拟 `@钓鱼咬钩 = 100` 立即上钩，OCR 返回 `MAGIKARP` 并直接抓获。
    WildFishing,
    /// 狩猎地带草丛/钓鱼：模拟钓鱼咬钩（如适用）、OCR 与 `狩猎区抓捕` 第一球抓获。
    SafariZone {
        is_fishing: bool,
        ocr_name: &'static str,
        normal_label: &'static str,
    },
    /// 游走三兽正式轮：模拟第 1 次草丛检查命中 `@野生出现 = 100` 后普通抓获。
    RoamingFormal,
    /// 波克比正式轮：领取后前往水之迷宫冲浪、甜甜香气抓捕玛瑙水母并打开第 6 槽能力页。
    TogepiFormal,
}

#[derive(Clone, Copy)]
struct RouteSpec {
    route: &'static str,
    version: &'static str,
    game_version_code: u8,
    dex: u16,
    encounter_type: u8,
    method: u16,
    location: u16,
    tv_kind: TvKind,
    sim_mode: SimMode,
    source_files: &'static [&'static str],
}

fn route_specs() -> Vec<RouteSpec> {
    const MAIN: &str = "NS火叶全自动一键乱数2.0.ecs";
    const L15: &str = "lib/15_获取_入口.ecs";
    const L16: &str = "lib/16_获取_静态目标.ecs";
    const L17: &str = "lib/17_获取_野生目标.ecs";
    const L18: &str = "lib/18_获取_抓捕流程.ecs";
    const L19: &str = "lib/19_OCR_GEN3战斗场景名称.ecs";
    const L20: &str = "lib/20_识图_抓捕对象名称识别.ecs";
    const L27: &str = "lib/27_孵蛋测试流程.ecs";

    const GIFT_SRCS: &[&str] = &[MAIN, L15, L16];
    const STATIC_BATTLE_SRCS: &[&str] = &[MAIN, L15, L16, L18, L20];
    const WILD_SRCS: &[&str] = &[MAIN, L15, L17, L18, L19, L20];
    const SAFARI_SRCS: &[&str] = &[MAIN, L15, L17, L19, L20];
    const TOGEPI_SRCS: &[&str] = &[MAIN, L15, L16, L17, L18, L19, L20, L27];

    vec![
        // A.3 领取类定点
        RouteSpec {
            route: "starter",
            version: "fr",
            game_version_code: 1,
            dex: 4,
            encounter_type: 1,
            method: 1,
            location: 1,
            tv_kind: TvKind::None,
            sim_mode: SimMode::None,
            source_files: GIFT_SRCS,
        },
        RouteSpec {
            route: "fossil",
            version: "fr",
            game_version_code: 1,
            dex: 138,
            encounter_type: 1,
            method: 1,
            location: 5,
            tv_kind: TvKind::YKey,
            sim_mode: SimMode::None,
            source_files: GIFT_SRCS,
        },
        RouteSpec {
            route: "fighting_dojo",
            version: "fr",
            game_version_code: 1,
            dex: 106,
            encounter_type: 1,
            method: 1,
            location: 2,
            tv_kind: TvKind::YKey,
            sim_mode: SimMode::None,
            source_files: GIFT_SRCS,
        },
        RouteSpec {
            route: "magikarp",
            version: "fr",
            game_version_code: 1,
            dex: 129,
            encounter_type: 1,
            method: 1,
            location: 1,
            tv_kind: TvKind::YKey,
            sim_mode: SimMode::None,
            source_files: GIFT_SRCS,
        },
        RouteSpec {
            route: "lapras",
            version: "fr",
            game_version_code: 1,
            dex: 131,
            encounter_type: 1,
            method: 1,
            location: 3,
            tv_kind: TvKind::YKey,
            sim_mode: SimMode::None,
            source_files: GIFT_SRCS,
        },
        RouteSpec {
            route: "eevee",
            version: "fr",
            game_version_code: 1,
            dex: 133,
            encounter_type: 1,
            method: 1,
            location: 4,
            tv_kind: TvKind::YKey,
            sim_mode: SimMode::None,
            source_files: GIFT_SRCS,
        },
        RouteSpec {
            route: "togepi",
            version: "fr",
            game_version_code: 1,
            dex: 175,
            encounter_type: 1,
            method: 1,
            location: 99,
            tv_kind: TvKind::YKey,
            sim_mode: SimMode::TogepiFormal,
            source_files: TOGEPI_SRCS,
        },
        RouteSpec {
            route: "game_corner_abra",
            version: "fr",
            game_version_code: 1,
            dex: 63,
            encounter_type: 1,
            method: 4,
            location: 4,
            tv_kind: TvKind::YKey,
            sim_mode: SimMode::None,
            source_files: GIFT_SRCS,
        },
        RouteSpec {
            route: "game_corner_clefairy",
            version: "fr",
            game_version_code: 1,
            dex: 35,
            encounter_type: 1,
            method: 4,
            location: 4,
            tv_kind: TvKind::YKey,
            sim_mode: SimMode::None,
            source_files: GIFT_SRCS,
        },
        // 迷你龙在火红（下×2）与叶绿（下×3）按键不同，分别录制。
        RouteSpec {
            route: "game_corner_dratini",
            version: "fr",
            game_version_code: 1,
            dex: 147,
            encounter_type: 1,
            method: 4,
            location: 4,
            tv_kind: TvKind::YKey,
            sim_mode: SimMode::None,
            source_files: GIFT_SRCS,
        },
        RouteSpec {
            route: "game_corner_dratini",
            version: "lg",
            game_version_code: 2,
            dex: 147,
            encounter_type: 1,
            method: 4,
            location: 4,
            tv_kind: TvKind::YKey,
            sim_mode: SimMode::None,
            source_files: GIFT_SRCS,
        },
        // 飞天螳螂仅火红、凯罗斯仅叶绿。
        RouteSpec {
            route: "game_corner_scyther",
            version: "fr",
            game_version_code: 1,
            dex: 123,
            encounter_type: 1,
            method: 4,
            location: 4,
            tv_kind: TvKind::YKey,
            sim_mode: SimMode::None,
            source_files: GIFT_SRCS,
        },
        RouteSpec {
            route: "game_corner_pinsir",
            version: "lg",
            game_version_code: 2,
            dex: 127,
            encounter_type: 1,
            method: 4,
            location: 4,
            tv_kind: TvKind::YKey,
            sim_mode: SimMode::None,
            source_files: GIFT_SRCS,
        },
        RouteSpec {
            route: "game_corner_porygon",
            version: "fr",
            game_version_code: 1,
            dex: 137,
            encounter_type: 1,
            method: 4,
            location: 4,
            tv_kind: TvKind::YKey,
            sim_mode: SimMode::None,
            source_files: GIFT_SRCS,
        },
        // A.4 战斗类定点
        RouteSpec {
            route: "hypno",
            version: "fr",
            game_version_code: 1,
            dex: 97,
            encounter_type: 1,
            method: 1,
            location: 1,
            tv_kind: TvKind::YKey,
            sim_mode: SimMode::HypnoBattle,
            source_files: STATIC_BATTLE_SRCS,
        },
        RouteSpec {
            route: "electrode",
            version: "fr",
            game_version_code: 1,
            dex: 101,
            encounter_type: 1,
            method: 1,
            location: 8,
            tv_kind: TvKind::YKey,
            sim_mode: SimMode::StaticBattle {
                normal_label: "101_顽皮雷弹",
            },
            source_files: STATIC_BATTLE_SRCS,
        },
        RouteSpec {
            route: "snorlax",
            version: "fr",
            game_version_code: 1,
            dex: 143,
            encounter_type: 1,
            method: 1,
            location: 6,
            tv_kind: TvKind::YKey,
            sim_mode: SimMode::StaticBattle {
                normal_label: "143_卡比兽",
            },
            source_files: STATIC_BATTLE_SRCS,
        },
        RouteSpec {
            route: "legendary_birds",
            version: "fr",
            game_version_code: 1,
            dex: 144,
            encounter_type: 1,
            method: 1,
            location: 7,
            tv_kind: TvKind::YKey,
            sim_mode: SimMode::StaticBattle {
                normal_label: "144_急冻鸟",
            },
            source_files: STATIC_BATTLE_SRCS,
        },
        RouteSpec {
            route: "mewtwo",
            version: "fr",
            game_version_code: 1,
            dex: 150,
            encounter_type: 1,
            method: 1,
            location: 10,
            tv_kind: TvKind::YKey,
            sim_mode: SimMode::StaticBattle {
                normal_label: "150_超梦",
            },
            source_files: STATIC_BATTLE_SRCS,
        },
        RouteSpec {
            route: "lugia",
            version: "fr",
            game_version_code: 1,
            dex: 249,
            encounter_type: 1,
            method: 1,
            location: 11,
            tv_kind: TvKind::YKey,
            sim_mode: SimMode::StaticBattle {
                normal_label: "249_洛奇亚",
            },
            source_files: STATIC_BATTLE_SRCS,
        },
        RouteSpec {
            route: "ho_oh",
            version: "fr",
            game_version_code: 1,
            dex: 250,
            encounter_type: 1,
            method: 1,
            location: 11,
            tv_kind: TvKind::YKey,
            sim_mode: SimMode::StaticBattle {
                normal_label: "250_凤王",
            },
            source_files: STATIC_BATTLE_SRCS,
        },
        RouteSpec {
            route: "deoxys",
            version: "fr",
            game_version_code: 1,
            dex: 386,
            encounter_type: 1,
            method: 1,
            location: 12,
            tv_kind: TvKind::YKey,
            sim_mode: SimMode::StaticBattle {
                normal_label: "386_代欧奇希斯",
            },
            source_files: STATIC_BATTLE_SRCS,
        },
        // A.7 游走三兽
        RouteSpec {
            route: "roaming_beasts",
            version: "fr",
            game_version_code: 1,
            dex: 243,
            encounter_type: 1,
            method: 1,
            location: 13,
            tv_kind: TvKind::YKey,
            sim_mode: SimMode::RoamingFormal,
            source_files: STATIC_BATTLE_SRCS,
        },
        // A.5 草丛、冲浪、三种钓竿
        RouteSpec {
            route: "wild_grass",
            version: "fr",
            game_version_code: 1,
            dex: 42,
            encounter_type: 2,
            method: 101,
            location: 10,
            tv_kind: TvKind::YKey,
            sim_mode: SimMode::WildSweetScent,
            source_files: WILD_SRCS,
        },
        RouteSpec {
            route: "wild_surf",
            version: "fr",
            game_version_code: 1,
            dex: 42,
            encounter_type: 2,
            method: 102,
            location: 10,
            tv_kind: TvKind::YKey,
            sim_mode: SimMode::WildSweetScent,
            source_files: WILD_SRCS,
        },
        RouteSpec {
            route: "wild_old_rod",
            version: "fr",
            game_version_code: 1,
            dex: 129,
            encounter_type: 2,
            method: 201,
            location: 10,
            tv_kind: TvKind::FishingBag,
            sim_mode: SimMode::WildFishing,
            source_files: WILD_SRCS,
        },
        RouteSpec {
            route: "wild_good_rod",
            version: "fr",
            game_version_code: 1,
            dex: 129,
            encounter_type: 2,
            method: 202,
            location: 10,
            tv_kind: TvKind::FishingBag,
            sim_mode: SimMode::WildFishing,
            source_files: WILD_SRCS,
        },
        RouteSpec {
            route: "wild_super_rod",
            version: "fr",
            game_version_code: 1,
            dex: 129,
            encounter_type: 2,
            method: 203,
            location: 10,
            tv_kind: TvKind::FishingBag,
            sim_mode: SimMode::WildFishing,
            source_files: WILD_SRCS,
        },
        // A.6 狩猎地带四区草丛与钓鱼（54=中央、55=东、56=北、57=西）
        RouteSpec {
            route: "safari_center_grass",
            version: "fr",
            game_version_code: 1,
            dex: 32,
            encounter_type: 2,
            method: 101,
            location: 54,
            tv_kind: TvKind::SafariBag,
            sim_mode: SimMode::SafariZone {
                is_fishing: false,
                ocr_name: "NIDORAN♂",
                normal_label: "032_尼多朗",
            },
            source_files: SAFARI_SRCS,
        },
        RouteSpec {
            route: "safari_east_grass",
            version: "fr",
            game_version_code: 1,
            dex: 32,
            encounter_type: 2,
            method: 101,
            location: 55,
            tv_kind: TvKind::SafariBag,
            sim_mode: SimMode::SafariZone {
                is_fishing: false,
                ocr_name: "NIDORAN♂",
                normal_label: "032_尼多朗",
            },
            source_files: SAFARI_SRCS,
        },
        RouteSpec {
            route: "safari_north_grass",
            version: "fr",
            game_version_code: 1,
            dex: 32,
            encounter_type: 2,
            method: 101,
            location: 56,
            tv_kind: TvKind::SafariBag,
            sim_mode: SimMode::SafariZone {
                is_fishing: false,
                ocr_name: "NIDORAN♂",
                normal_label: "032_尼多朗",
            },
            source_files: SAFARI_SRCS,
        },
        RouteSpec {
            route: "safari_west_grass",
            version: "fr",
            game_version_code: 1,
            dex: 32,
            encounter_type: 2,
            method: 101,
            location: 57,
            tv_kind: TvKind::SafariBag,
            sim_mode: SimMode::SafariZone {
                is_fishing: false,
                ocr_name: "NIDORAN♂",
                normal_label: "032_尼多朗",
            },
            source_files: SAFARI_SRCS,
        },
        RouteSpec {
            route: "safari_center_fishing",
            version: "fr",
            game_version_code: 1,
            dex: 129,
            encounter_type: 2,
            method: 203,
            location: 54,
            tv_kind: TvKind::SafariBag,
            sim_mode: SimMode::SafariZone {
                is_fishing: true,
                ocr_name: "MAGIKARP",
                normal_label: "129_鲤鱼王",
            },
            source_files: SAFARI_SRCS,
        },
        RouteSpec {
            route: "safari_east_fishing",
            version: "fr",
            game_version_code: 1,
            dex: 129,
            encounter_type: 2,
            method: 203,
            location: 55,
            tv_kind: TvKind::SafariBag,
            sim_mode: SimMode::SafariZone {
                is_fishing: true,
                ocr_name: "MAGIKARP",
                normal_label: "129_鲤鱼王",
            },
            source_files: SAFARI_SRCS,
        },
        RouteSpec {
            route: "safari_north_fishing",
            version: "fr",
            game_version_code: 1,
            dex: 129,
            encounter_type: 2,
            method: 203,
            location: 56,
            tv_kind: TvKind::SafariBag,
            sim_mode: SimMode::SafariZone {
                is_fishing: true,
                ocr_name: "MAGIKARP",
                normal_label: "129_鲤鱼王",
            },
            source_files: SAFARI_SRCS,
        },
        RouteSpec {
            route: "safari_west_fishing",
            version: "fr",
            game_version_code: 1,
            dex: 129,
            encounter_type: 2,
            method: 203,
            location: 57,
            tv_kind: TvKind::SafariBag,
            sim_mode: SimMode::SafariZone {
                is_fishing: true,
                ocr_name: "MAGIKARP",
                normal_label: "129_鲤鱼王",
            },
            source_files: SAFARI_SRCS,
        },
    ]
}

/// 生成主路线的 ECS 驱动脚本（读档后开始：按主脚本逻辑执行看电视、目标获取及正式轮能力页）。
fn build_route_driver(spec: &RouteSpec, main_helpers: &str, formal: bool, use_tv: bool) -> String {
    let enter_tv = u8::from(use_tv);
    let tv_wait_ms = match (use_tv, formal, spec.tv_kind) {
        (false, _, _) | (_, _, TvKind::None) => 0,
        // 从背包打开电视的路线，第 0 轮也保持 1000 ms 启动保护（对应主脚本 5047-5059 行）。
        (true, false, TvKind::FishingBag | TvKind::SafariBag) => RECORD_TV_WAIT_MS,
        // Y 键看电视在第 0 轮等待 0 ms（主脚本 `$TV等待MS` 初值为 0）。
        (true, false, TvKind::YKey) => 0,
        (true, true, _) => RECORD_TV_WAIT_MS,
    };
    let f2_wait_ms = if formal { RECORD_TARGET_WAIT_MS } else { 0 };
    let round_count = u8::from(formal);
    let mut driver = String::new();
    driver.push_str(&format!(
        "\
$目标全国图鉴编号 = {dex}
$遭遇类型 = {enc_type}
$遭遇方法 = {method}
$遭遇地点 = {loc}
$游戏版本 = {ver}
$进入TV = {enter_tv}
$刚进入TV = 0
$刚使用神奇糖果 = 0
$道具乱数模式 = 0
$队伍空位数量 = 1
$道具乱数命中数量 = 0
$波克比Seed复核已抓野生 = 0
$识图阈值 = {threshold}
$钓鱼最长时间 = {fish_max}
$循环计数 = 0
$TV等待MS = 0
$p = 设置普通闪光策略({dex}, 0, 0, 1000)
$q = 麻痹点到为止配置(0, 0)
",
        dex = spec.dex,
        enc_type = spec.encounter_type,
        method = spec.method,
        loc = spec.location,
        ver = spec.game_version_code,
        threshold = RECORD_THRESHOLD,
        fish_max = RECORD_FISHING_MAX_MS,
    ));

    if formal {
        // 先跑一遍第 0 轮预热，使库内 `$计数` 从 0 变为 1，同时尚未开始录制。
        driver.push_str(&format!(
            "$warmup = 执行目标获取({dex}, {method}, {loc}, 0, 0, {fish_max}, 0, {threshold}, 0, 0, {ver}, 0)\n",
            dex = spec.dex,
            method = spec.method,
            loc = spec.location,
            fish_max = RECORD_FISHING_MAX_MS,
            threshold = RECORD_THRESHOLD,
            ver = spec.game_version_code,
        ));
    }

    driver.push_str(&format!(
        "\
$循环计数 = {round_count}
$TV等待MS = {tv_wait_ms}
$刚进入TV = 0
PRINT \"FLOW_RECORD_BEGIN\"
"
    ));

    if use_tv {
        match spec.tv_kind {
            TvKind::None => unreachable!("不支持看电视的路线不会启用 use_tv"),
            TvKind::YKey => {
                driver.push_str("CALL 执行TV等待流程\n$刚进入TV = 1\n");
            }
            TvKind::FishingBag => {
                driver.push_str(&format!(
                    "$tv_res = 执行钓鱼背包TV等待流程({tv_wait_ms})\n$刚进入TV = 1\n"
                ));
            }
            TvKind::SafariBag => {
                // 狩猎地带 TV 在 `狩猎区甜甜香气` / `狩猎区钓鱼` 内部执行。
                driver.push_str("$刚进入TV = 1\n");
            }
        }
    }

    driver.push_str(&format!(
        "$r = 执行目标获取({dex}, {method}, {loc}, {f2_wait_ms}, {tv_wait_ms}, {fish_max}, {enter_tv}, {threshold}, {round_count}, 0, {ver}, 0)\n",
        dex = spec.dex,
        method = spec.method,
        loc = spec.location,
        fish_max = RECORD_FISHING_MAX_MS,
        threshold = RECORD_THRESHOLD,
        ver = spec.game_version_code,
    ));

    if formal {
        if spec.dex == 175 {
            // 波克比正式轮：`获取波克比` 返回 4 后，紧接水之迷宫抓野生并打开第 6 槽能力页进行 Seed 复核。
            driver.push_str(&format!(
                "\
IF $r == 4
    $cap = 获取波克比_领取后前往水之迷宫抓捕({threshold}, 0)
    $open6 = 孵蛋流程_打开指定槽能力页(6, 1)
    PRINT \"RESULT|\" & $r & \"|\" & $cap & \"|\" & $open6
ELSE
    PRINT \"RESULT|\" & $r
ENDIF
",
                threshold = RECORD_THRESHOLD,
            ));
        } else {
            driver.push_str("CALL 打开能力值识图页面\nPRINT \"RESULT|\" & $r\n");
        }
    } else {
        driver.push_str("PRINT \"RESULT|\" & $r\n");
    }

    driver.push_str("PRINT \"FLOW_RECORD_END\"\n");
    driver.push_str(main_helpers);
    driver
}

/// 执行单条主路线并生成对应 JSON 数据结构。
fn record_route_fixture(
    work_dir: &Path,
    package: &Path,
    corpus_sha256: &str,
    main_helpers: &str,
    spec: &RouteSpec,
    formal: bool,
    use_tv: bool,
) -> (String, FlowReferenceFixture) {
    let driver = build_route_driver(spec, main_helpers, formal, use_tv);
    fs::write(work_dir.join("main.ecs"), &driver).unwrap();

    let (run, simulated_inputs) = if !formal {
        // 第 0 轮在触发键之前即返回，不触发任何识图或 OCR。
        let run = replay_with_ocr(work_dir, |_| 0, |_| String::new(), false);
        let round0_ms: i64 = run.result().parse().expect("第 0 轮应返回非负毫秒时刻");
        assert!(round0_ms >= 0, "{} 第 0 轮返回异常：{round0_ms}", spec.route);
        (run, Vec::new())
    } else {
        match spec.sim_mode {
            SimMode::None => {
                let run = replay_with_ocr(work_dir, |_| 0, |_| String::new(), false);
                assert_eq!(run.result(), "1", "{} 正式轮应返回 1", spec.route);
                (run, Vec::new())
            }
            SimMode::StaticBattle { normal_label } => {
                // 模拟：目标普通精灵图 80、闪光 0；战斗抓捕就绪/我方HP/抓获成功各 100（大师球一次抓获）。
                let run = replay_with_ocr(
                    work_dir,
                    move |label| match label {
                        name if name == normal_label => 80,
                        "抓捕就绪" | "我方HP" | "抓获成功" => 100,
                        _ => 0,
                    },
                    |_| String::new(),
                    false,
                );
                assert_eq!(run.result(), "1", "{} 正式轮应返回 1", spec.route);
                (
                    run,
                    vec![format!(
                        "@{normal_label}=80（普通个体），@抓捕就绪=100，@我方HP=100，@抓获成功=100"
                    )],
                )
            }
            SimMode::HypnoBattle => {
                // 模拟：引梦貘人普通精灵图 80、直接抓获，以及抓后固定对话结束时 `@引梦游戏厅 = 100`。
                let run = replay_with_ocr(
                    work_dir,
                    |label| match label {
                        "097_引梦貘人" => 80,
                        "抓捕就绪" | "我方HP" | "抓获成功" | "引梦游戏厅" => 100,
                        _ => 0,
                    },
                    |_| String::new(),
                    false,
                );
                assert_eq!(run.result(), "1", "引梦貘人正式轮应返回 1");
                (
                    run,
                    vec![
                        "@097_引梦貘人=80（普通个体），@抓捕就绪=100，@我方HP=100，@抓获成功=100，@引梦游戏厅=100（抓后对话结束即退出循环）".into(),
                    ],
                )
            }
            SimMode::WildSweetScent => {
                // 模拟：战斗名称 OCR 返回 `GOLBAT`，普通精灵图 80，大师球一次抓获。
                let run = replay_with_ocr(
                    work_dir,
                    |label| match label {
                        "042_大嘴蝠" => 80,
                        "抓捕就绪" | "我方HP" | "抓获成功" => 100,
                        _ => 0,
                    },
                    |_| "GOLBAT".into(),
                    false,
                );
                assert_eq!(run.result(), "1", "{} 正式轮应返回 1", spec.route);
                (
                    run,
                    vec![
                        "OCR(frlg_battle)=\"GOLBAT\"，@042_大嘴蝠=80（普通个体），@抓捕就绪=100，@我方HP=100，@抓获成功=100".into(),
                    ],
                )
            }
            SimMode::WildFishing => {
                // 模拟：首次轮询即命中 `@钓鱼咬钩 = 100`（`$fishing_take = 0`），OCR 返回 `MAGIKARP` 并直接抓获。
                let run = replay_with_ocr(
                    work_dir,
                    |label| match label {
                        "钓鱼咬钩" => 100,
                        "129_鲤鱼王" => 80,
                        "抓捕就绪" | "我方HP" | "抓获成功" => 100,
                        _ => 0,
                    },
                    |_| "MAGIKARP".into(),
                    false,
                );
                assert_eq!(run.result(), "1", "{} 正式轮应返回 1", spec.route);
                (
                    run,
                    vec![
                        "@钓鱼咬钩=100（首次轮询即咬钩），OCR(frlg_battle)=\"MAGIKARP\"，@129_鲤鱼王=80（普通个体），@抓捕就绪=100，@我方HP=100，@抓获成功=100".into(),
                    ],
                )
            }
            SimMode::SafariZone {
                is_fishing,
                ocr_name,
                normal_label,
            } => {
                // 模拟：狩猎区菜单首次就绪（`@抓捕就绪 = 100`）投第一球，随后回合结果命中 `@抓获成功 = 100`。
                // 注意 `狩猎区抓捕` 在选动作前先检查 `@抓获成功`，因此必须等投球动作开始后才拉高 `@抓获成功`。
                let mut in_round_result = false;
                let run = replay_with_ocr(
                    work_dir,
                    move |label| match label {
                        "钓鱼咬钩" if is_fishing => 100,
                        name if name == normal_label => 80,
                        "抓捕就绪" if !in_round_result => {
                            in_round_result = true;
                            100
                        }
                        "抓获成功" if in_round_result => 100,
                        _ => 0,
                    },
                    move |_| ocr_name.into(),
                    false,
                );
                assert_eq!(run.result(), "1", "{} 正式轮应返回 1", spec.route);
                let mut desc = Vec::new();
                if is_fishing {
                    desc.push("@钓鱼咬钩=100（首次轮询即咬钩）".into());
                }
                desc.push(format!(
                    "OCR(frlg_battle)=\"{ocr_name}\"，@{normal_label}=80（普通个体），首回合菜单 @抓捕就绪=100，投第 1 球后 @抓获成功=100"
                ));
                (run, desc)
            }
            SimMode::RoamingFormal => {
                // 模拟：计步搜索第 1 次草丛检查命中 `@野生出现 = 100`，OCR 未报喷雾耗尽，随后普通抓获雷公。
                let run = replay_with_ocr(
                    work_dir,
                    |label| match label {
                        "野生出现" | "抓捕就绪" | "我方HP" | "抓获成功" => 100,
                        "243_雷公" => 80,
                        _ => 0,
                    },
                    |_| String::new(),
                    false,
                );
                assert_eq!(run.result(), "1", "游走三兽正式轮应返回 1");
                (
                    run,
                    vec![
                        "计步搜索首次草丛检查 @野生出现=100，OCR(FRLG_EN_ALL)=\"\"（未耗尽喷雾），@243_雷公=80（普通个体），@抓捕就绪=100，@我方HP=100，@抓获成功=100；已折叠三圣兽抓捕中未按下状态的保护性 UP/DOWN 释放".into(),
                    ],
                )
            }
            SimMode::TogepiFormal => {
                // 模拟：波克比领蛋后在水之迷宫冲浪首次检测命中 `@冲浪 = 100`，甜甜香气后 `@野生出现 = 100`，
                // OCR 返回 `TENTACOOL`（玛瑙水母），大师球一次抓获并打开第 6 槽能力页。
                let run = replay_with_ocr(
                    work_dir,
                    |label| match label {
                        "冲浪" | "野生出现" | "抓捕就绪" | "我方HP" | "抓获成功" => 100,
                        "072_玛瑙水母" => 80,
                        _ => 0,
                    },
                    |_| "TENTACOOL".into(),
                    false,
                );
                assert_eq!(run.result(), "4|1|1", "波克比正式轮应返回 4|1|1");
                (
                    run,
                    vec![
                        "@冲浪=100（首次检查即确认上水），@野生出现=100，OCR(frlg_battle)=\"TENTACOOL\"，@072_玛瑙水母=80（普通个体），@抓捕就绪=100，@我方HP=100，@抓获成功=100".into(),
                    ],
                )
            }
        }
    };

    if matches!(spec.sim_mode, SimMode::RoamingFormal) && formal {
        assert_eq!(
            run.ignored_redundant_releases.len(),
            2,
            "游走三兽正式轮仅应折叠三圣兽抓捕入口处 2 次保护性 UP/DOWN 释放，实际：{:?}",
            run.ignored_redundant_releases
        );
    } else {
        assert!(
            run.ignored_redundant_releases.is_empty(),
            "{} 不应出现未配对的冗余释放：{:?}",
            spec.route,
            run.ignored_redundant_releases
        );
    }

    let wait_ms = WaitSpec {
        target_ms: formal.then_some(RECORD_TARGET_WAIT_MS),
        tv_ms: match (use_tv, formal, spec.tv_kind) {
            (false, _, _) | (_, _, TvKind::None) => None,
            (true, false, TvKind::YKey) => Some(0),
            (true, false, TvKind::FishingBag | TvKind::SafariBag) => Some(RECORD_TV_WAIT_MS),
            (true, true, _) => Some(RECORD_TV_WAIT_MS),
        },
    };
    let round_name = if formal { "formal" } else { "round0" };
    let tv_name = if use_tv { "tv" } else { "no_tv" };
    let file_name = format!("{}.{}.{}.{}.json", spec.route, spec.version, round_name, tv_name);
    let fixture = FlowReferenceFixture {
        schema_version: 1,
        route: spec.route.to_owned(),
        version: spec.version.to_owned(),
        round: round_name.to_owned(),
        use_tv,
        wait_ms,
        script_version: "0.0.3".to_owned(),
        corpus_sha256: corpus_sha256.to_owned(),
        source_files: source_hashes(package, spec.source_files),
        simulated_inputs,
        events: run.events,
    };
    (file_name, fixture)
}

/// 录制子流程与附录 A.2 内联片段：读档、调整奇偶（普通目标与御三家）、喂糖、游走补喷雾与逃跑续寻、波克比骑车、狩猎地带四类抓捕序列与逃跑。
fn record_subflow_fixtures(
    work_dir: &Path,
    package: &Path,
    corpus_sha256: &str,
    extracts: &MainExtracts,
) -> Vec<(String, FlowReferenceFixture)> {
    let main_helpers = extracts.helpers.as_str();
    const MAIN: &str = "NS火叶全自动一键乱数2.0.ecs";
    const L15: &str = "lib/15_获取_入口.ecs";
    const L16: &str = "lib/16_获取_静态目标.ecs";
    const L17: &str = "lib/17_获取_野生目标.ecs";
    const L18: &str = "lib/18_获取_抓捕流程.ecs";
    const L19: &str = "lib/19_OCR_GEN3战斗场景名称.ecs";
    const L20: &str = "lib/20_识图_抓捕对象名称识别.ecs";
    const L22: &str = "lib/22_反查_神奇糖果.ecs";
    const L27: &str = "lib/27_孵蛋测试流程.ecs";

    let mut out = Vec::new();

    // 0. 附录 A.2 内联片段：读档、开关菜单调整奇偶（普通目标草丛正式轮 + 御三家正式轮）。
    // 将从主脚本按唯一起止标记截取的原句直接包入 FUNC 编译执行，保留原缩进与 RETURN 语义。
    {
        let driver = format!(
            "\
PRINT \"FLOW_RECORD_BEGIN\"
$r = 录制读档()
PRINT \"FLOW_RECORD_END\"
PRINT \"RESULT|\" & $r
FUNC 录制读档(): INT
{snippet}
    RETURN 1
ENDFUNC
{main_helpers}",
            snippet = extracts.load_save_snippet,
        );
        fs::write(work_dir.join("main.ecs"), &driver).unwrap();
        let run = replay_with_ocr(work_dir, |_| 0, |_| String::new(), false);
        assert_eq!(run.result(), "1", "load_save 应返回 1");
        assert!(run.ignored_redundant_releases.is_empty());
        out.push((
            "load_save.fr.subflow.no_tv.json".to_owned(),
            FlowReferenceFixture {
                schema_version: 1,
                route: "load_save".to_owned(),
                version: "fr".to_owned(),
                round: "subflow".to_owned(),
                use_tv: false,
                wait_ms: WaitSpec {
                    target_ms: None,
                    tv_ms: None,
                },
                script_version: "0.0.3".to_owned(),
                corpus_sha256: corpus_sha256.to_owned(),
                source_files: source_hashes(package, &[MAIN]),
                simulated_inputs: Vec::new(),
                events: run.events,
            },
        ));
    }

    // 普通目标（草丛）开启开关菜单奇偶修正正式轮：开关菜单后 F2 等待不扣除菜单实耗，保持完整 3000 ms。
    {
        let driver = format!(
            "\
$目标全国图鉴编号 = 42
$遭遇类型 = 2
$遭遇方法 = 101
$遭遇地点 = 10
$游戏版本 = 1
$进入TV = 0
$刚进入TV = 0
$刚使用神奇糖果 = 0
$道具乱数模式 = 0
$队伍空位数量 = 1
$道具乱数命中数量 = 0
$波克比Seed复核已抓野生 = 0
$调试日志输出 = 0
$帧奇偶修正方案 = 1
$帧轴菜单奇偶开关 = 1
$F2等待MS = {f2}
$识图阈值 = {threshold}
$钓鱼最长时间 = {fish_max}
$循环计数 = 0
$p = 设置普通闪光策略(42, 0, 0, 1000)
$q = 麻痹点到为止配置(0, 0)
$warmup = 执行目标获取(42, 101, 10, 0, 0, {fish_max}, 0, {threshold}, 0, 0, 1, 0)
$循环计数 = 1
PRINT \"FLOW_RECORD_BEGIN\"
$exec_f2 = 录制奇偶菜单()
$r = 执行目标获取(42, 101, 10, $exec_f2, 0, {fish_max}, 0, {threshold}, 1, 0, 1, 0)
CALL 打开能力值识图页面
PRINT \"FLOW_RECORD_END\"
PRINT \"RESULT|\" & $exec_f2 & \"|\" & $r
FUNC 录制奇偶菜单(): INT
{snippet}
    RETURN $御三家F2执行等待MS
ENDFUNC
{main_helpers}",
            f2 = RECORD_TARGET_WAIT_MS,
            threshold = RECORD_THRESHOLD,
            fish_max = RECORD_FISHING_MAX_MS,
            snippet = extracts.parity_menu_snippet,
        );
        fs::write(work_dir.join("main.ecs"), &driver).unwrap();
        let run = replay_with_ocr(
            work_dir,
            |label| match label {
                "042_大嘴蝠" => 80,
                "抓捕就绪" | "我方HP" | "抓获成功" => 100,
                _ => 0,
            },
            |_| "GOLBAT".into(),
            false,
        );
        assert_eq!(
            run.result(),
            format!("{RECORD_TARGET_WAIT_MS}|1"),
            "普通目标开关菜单不应从 F2 扣除菜单耗时"
        );
        assert!(run.ignored_redundant_releases.is_empty());
        out.push((
            "parity_menu_wild_grass.fr.formal.no_tv.json".to_owned(),
            FlowReferenceFixture {
                schema_version: 1,
                route: "parity_menu_wild_grass".to_owned(),
                version: "fr".to_owned(),
                round: "formal".to_owned(),
                use_tv: false,
                wait_ms: WaitSpec {
                    target_ms: Some(RECORD_TARGET_WAIT_MS),
                    tv_ms: None,
                },
                script_version: "0.0.3".to_owned(),
                corpus_sha256: corpus_sha256.to_owned(),
                source_files: source_hashes(package, &[MAIN, L15, L17, L18, L19, L20]),
                simulated_inputs: vec![
                    "开启 $帧奇偶修正方案=1、$帧轴菜单奇偶开关=1；OCR(frlg_battle)=\"GOLBAT\"，@042_大嘴蝠=80（普通个体），@抓捕就绪=100，@我方HP=100，@抓获成功=100".into(),
                ],
                events: run.events,
            },
        ));
    }

    // 御三家开启开关菜单奇偶修正正式轮：脚本通过 `御三家计算菜单剩余等待` 从 3000 ms 中扣掉菜单实耗 1100 ms，剩余 1900 ms。
    {
        let driver = format!(
            "\
$目标全国图鉴编号 = 4
$遭遇类型 = 1
$遭遇方法 = 1
$遭遇地点 = 1
$游戏版本 = 1
$进入TV = 0
$刚进入TV = 0
$刚使用神奇糖果 = 0
$道具乱数模式 = 0
$队伍空位数量 = 1
$道具乱数命中数量 = 0
$波克比Seed复核已抓野生 = 0
$调试日志输出 = 0
$帧奇偶修正方案 = 1
$帧轴菜单奇偶开关 = 1
$F2等待MS = {f2}
$识图阈值 = {threshold}
$钓鱼最长时间 = {fish_max}
$循环计数 = 0
$p = 设置普通闪光策略(4, 0, 0, 1000)
$q = 麻痹点到为止配置(0, 0)
$warmup = 执行目标获取(4, 1, 1, 0, 0, {fish_max}, 0, {threshold}, 0, 0, 1, 0)
$循环计数 = 1
PRINT \"FLOW_RECORD_BEGIN\"
$exec_f2 = 录制奇偶菜单()
$r = 执行目标获取(4, 1, 1, $exec_f2, 0, {fish_max}, 0, {threshold}, 1, 0, 1, 0)
CALL 打开能力值识图页面
PRINT \"FLOW_RECORD_END\"
PRINT \"RESULT|\" & $exec_f2 & \"|\" & $r
FUNC 录制奇偶菜单(): INT
{snippet}
    RETURN $御三家F2执行等待MS
ENDFUNC
{main_helpers}",
            f2 = RECORD_TARGET_WAIT_MS,
            threshold = RECORD_THRESHOLD,
            fish_max = RECORD_FISHING_MAX_MS,
            snippet = extracts.parity_menu_snippet,
        );
        fs::write(work_dir.join("main.ecs"), &driver).unwrap();
        let run = replay_with_ocr(work_dir, |_| 0, |_| String::new(), false);
        assert_eq!(
            run.result(),
            "1900|1",
            "御三家开关菜单应从 3000 ms 中扣除 1100 ms 实耗，剩余 1900 ms"
        );
        assert!(run.ignored_redundant_releases.is_empty());
        out.push((
            "parity_menu_starter.fr.formal.no_tv.json".to_owned(),
            FlowReferenceFixture {
                schema_version: 1,
                route: "parity_menu_starter".to_owned(),
                version: "fr".to_owned(),
                round: "formal".to_owned(),
                use_tv: false,
                wait_ms: WaitSpec {
                    target_ms: Some(RECORD_TARGET_WAIT_MS),
                    tv_ms: None,
                },
                script_version: "0.0.3".to_owned(),
                corpus_sha256: corpus_sha256.to_owned(),
                source_files: source_hashes(package, &[MAIN, L15, L16]),
                simulated_inputs: vec![
                    "开启 $帧奇偶修正方案=1、$帧轴菜单奇偶开关=1；御三家由主脚本扣减菜单实耗 1100 ms 后实际执行 1900 ms 目标等待".into(),
                ],
                events: run.events,
            },
        ));
    }

    // 1. 喂糖（A.9）：常规、学招式、替换招式、进化取消，以及波克比第 5 槽喂糖与收尾重开能力页。
    let candy_cases = [
        (
            "rare_candy_normal",
            false,
            false,
            false,
            "@神奇糖果=100，其余招式/进化标签=0；调用 使用神奇糖果 + 打开能力值识图页面（$刚使用神奇糖果=1）",
        ),
        (
            "rare_candy_learn_move",
            true,
            false,
            false,
            "@神奇糖果=100，@学习招式=100，其余=0；调用 使用神奇糖果 + 打开能力值识图页面（$刚使用神奇糖果=1）",
        ),
        (
            "rare_candy_replace_move",
            false,
            true,
            false,
            "@神奇糖果=100，@想要学习招式=100，其余=0；调用 使用神奇糖果 + 打开能力值识图页面（$刚使用神奇糖果=1）",
        ),
        (
            "rare_candy_evolution",
            false,
            false,
            true,
            "@神奇糖果=100，@正在进化=100，其余=0；调用 使用神奇糖果 + 打开能力值识图页面（$刚使用神奇糖果=1）",
        ),
    ];
    for (route, learn, replace, evolve, sim_desc) in candy_cases {
        let driver = format!(
            "\
$刚使用神奇糖果 = 0
$目标全国图鉴编号 = 42
$遭遇类型 = 2
$遭遇方法 = 101
$遭遇地点 = 10
$刚进入TV = 0
$道具乱数模式 = 0
$波克比Seed复核已抓野生 = 0
PRINT \"FLOW_RECORD_BEGIN\"
$r = 使用神奇糖果()
$刚使用神奇糖果 = 1
CALL 打开能力值识图页面
PRINT \"FLOW_RECORD_END\"
PRINT \"RESULT|\" & $r
{main_helpers}"
        );
        fs::write(work_dir.join("main.ecs"), &driver).unwrap();
        let run = replay_with_ocr(
            work_dir,
            move |label| match label {
                "神奇糖果" => 100,
                "学习招式" if learn => 100,
                "想要学习招式" if replace => 100,
                "正在进化" if evolve => 100,
                _ => 0,
            },
            |_| String::new(),
            false,
        );
        assert_eq!(run.result(), "1", "{route} 应返回 1");
        assert!(run.ignored_redundant_releases.is_empty());
        out.push((
            format!("{route}.fr.subflow.no_tv.json"),
            FlowReferenceFixture {
                schema_version: 1,
                route: route.to_owned(),
                version: "fr".to_owned(),
                round: "subflow".to_owned(),
                use_tv: false,
                wait_ms: WaitSpec {
                    target_ms: None,
                    tv_ms: None,
                },
                script_version: "0.0.3".to_owned(),
                corpus_sha256: corpus_sha256.to_owned(),
                source_files: source_hashes(package, &[MAIN, L22]),
                simulated_inputs: vec![sim_desc.to_owned()],
                events: run.events,
            },
        ));
    }

    // 波克比第 5 槽喂糖（两处上移 3 次）+ `孵蛋流程_喂糖后打开蛋能力页`。
    {
        let driver = format!(
            "\
$刚使用神奇糖果 = 0
PRINT \"FLOW_RECORD_BEGIN\"
$r = 孵蛋测试_使用神奇糖果指定槽(5, 0)
$open = 孵蛋流程_喂糖后打开蛋能力页()
PRINT \"FLOW_RECORD_END\"
PRINT \"RESULT|\" & $r & \"|\" & $open
{main_helpers}"
        );
        fs::write(work_dir.join("main.ecs"), &driver).unwrap();
        let run = replay_with_ocr(
            work_dir,
            |label| if label == "神奇糖果" { 100 } else { 0 },
            |_| String::new(),
            false,
        );
        assert_eq!(run.result(), "1|1", "rare_candy_slot5 应返回 1|1");
        assert!(run.ignored_redundant_releases.is_empty());
        out.push((
            "rare_candy_slot5.fr.subflow.no_tv.json".to_owned(),
            FlowReferenceFixture {
                schema_version: 1,
                route: "rare_candy_slot5".to_owned(),
                version: "fr".to_owned(),
                round: "subflow".to_owned(),
                use_tv: false,
                wait_ms: WaitSpec {
                    target_ms: None,
                    tv_ms: None,
                },
                script_version: "0.0.3".to_owned(),
                corpus_sha256: corpus_sha256.to_owned(),
                source_files: source_hashes(package, &[MAIN, L27]),
                simulated_inputs: vec![
                    "@神奇糖果=100，其余=0；调用 孵蛋测试_使用神奇糖果指定槽(5, 0) + 孵蛋流程_喂糖后打开蛋能力页".into(),
                ],
                events: run.events,
            },
        ));
    }

    // 2. 游走补喷雾（A.7）：单次补喷、完整 250 步换区搜索后补喷、逃跑后看画面往返与途中补喷。
    {
        let driver = format!(
            "\
PRINT \"FLOW_RECORD_BEGIN\"
CALL 三圣兽计步补喷
PRINT \"FLOW_RECORD_END\"
PRINT \"RESULT|1\"
{main_helpers}"
        );
        fs::write(work_dir.join("main.ecs"), &driver).unwrap();
        let run = replay_with_ocr(work_dir, |_| 0, |_| String::new(), false);
        assert_eq!(run.result(), "1");
        assert!(run.ignored_redundant_releases.is_empty());
        out.push((
            "roaming_repel_step.fr.subflow.no_tv.json".to_owned(),
            FlowReferenceFixture {
                schema_version: 1,
                route: "roaming_repel_step".to_owned(),
                version: "fr".to_owned(),
                round: "subflow".to_owned(),
                use_tv: false,
                wait_ms: WaitSpec {
                    target_ms: None,
                    tv_ms: None,
                },
                script_version: "0.0.3".to_owned(),
                corpus_sha256: corpus_sha256.to_owned(),
                source_files: source_hashes(package, &[L18]),
                simulated_inputs: Vec::new(),
                events: run.events,
            },
        ));
    }

    {
        // 从 `$三圣兽喷雾已消耗步数 = 0`（lib/18 默认初值）运行完整 4 轮换区（232 步）+ 余量对半（下 9/上 9）= 250 步，
        // 识别 `OCR="REPEL’s"` 触发 `三圣兽计步补喷`，第二瓶首轮草丛检查触发 `@野生出现 = 100` 并抓获结束。
        let driver = format!(
            "\
$p = 设置普通闪光策略(243, 0, 0, 1000)
$q = 麻痹点到为止配置(0, 0)
PRINT \"FLOW_RECORD_BEGIN\"
CALL 三圣兽开始跑步
$r = 三圣兽计步换区搜索(243, 0, {threshold})
PRINT \"FLOW_RECORD_END\"
PRINT \"RESULT|\" & $r
{main_helpers}",
            threshold = RECORD_THRESHOLD,
        );
        fs::write(work_dir.join("main.ecs"), &driver).unwrap();
        let repel_triggered = Rc::new(RefCell::new(false));
        let repel_for_label = Rc::clone(&repel_triggered);
        let repel_for_ocr = Rc::clone(&repel_triggered);
        let run = replay_with_ocr(
            work_dir,
            move |label| {
                let after_repel = *repel_for_label.borrow();
                match label {
                    "野生出现" if after_repel => 100,
                    "243_雷公" => 80,
                    "抓捕就绪" | "我方HP" | "抓获成功" => 100,
                    _ => 0,
                }
            },
            move |_| {
                let mut triggered = repel_for_ocr.borrow_mut();
                if !*triggered {
                    *triggered = true;
                    "REPEL’s".into()
                } else {
                    String::new()
                }
            },
            false,
        );
        assert_eq!(run.result(), "1", "roaming_step_search_repel 应返回 1");
        assert_eq!(
            run.ignored_redundant_releases.len(),
            2,
            "仅应折叠进入三圣兽抓捕时的 2 次保护性 UP/DOWN 释放"
        );
        out.push((
            "roaming_step_search_repel.fr.subflow.no_tv.json".to_owned(),
            FlowReferenceFixture {
                schema_version: 1,
                route: "roaming_step_search_repel".to_owned(),
                version: "fr".to_owned(),
                round: "subflow".to_owned(),
                use_tv: false,
                wait_ms: WaitSpec {
                    target_ms: None,
                    tv_ms: None,
                },
                script_version: "0.0.3".to_owned(),
                corpus_sha256: corpus_sha256.to_owned(),
                source_files: source_hashes(package, &[L18, L20]),
                simulated_inputs: vec![
                    "首瓶 250 步（4×58+下9/上9）期间 @野生出现=0；步数耗尽后首次 OCR(FRLG_EN_ALL)=\"REPEL’s\" 触发三圣兽计步补喷；第二瓶首格 @野生出现=100，@243_雷公=80，@抓捕就绪=@我方HP=@抓获成功=100；已折叠三圣兽抓捕入口处 2 次保护性 UP/DOWN 释放".into(),
                ],
                events: run.events,
            },
        ));
    }

    {
        // `三圣兽抓捕`：首次遭遇后模拟 `@野生逃跑 = 100`（500 + B,5000）进入看画面往返，
        // 依次触发 `@2号道路`、`@换区`、`OCR="REPEL’s"` 途中补喷，最后再次遭遇并抓获。
        let driver = format!(
            "\
$p = 设置普通闪光策略(243, 0, 0, 1000)
$q = 麻痹点到为止配置(0, 0)
PRINT \"FLOW_RECORD_BEGIN\"
$r = 三圣兽抓捕(243, 0, {threshold})
PRINT \"FLOW_RECORD_END\"
PRINT \"RESULT|\" & $r
{main_helpers}",
            threshold = RECORD_THRESHOLD,
        );
        fs::write(work_dir.join("main.ecs"), &driver).unwrap();
        // 阶段推进：0=首次遭遇后逃跑，1=识别 2号道路 转向，2=识别 换区 转向，3=识别 REPEL’s 补喷，4=再次遭遇并抓获。
        let phase = Rc::new(RefCell::new(0u8));
        let phase_label = Rc::clone(&phase);
        let phase_ocr = Rc::clone(&phase);
        let run = replay_with_ocr(
            work_dir,
            move |label| {
                let mut p = phase_label.borrow_mut();
                match (*p, label) {
                    (0, "野生出现") => 100,
                    (0, "243_雷公") => 80,
                    (0, "野生逃跑") => {
                        *p = 1;
                        100
                    }
                    (1, "2号道路") => {
                        *p = 2;
                        100
                    }
                    (2, "换区") => {
                        *p = 3;
                        100
                    }
                    (4, "野生出现") => 100,
                    (4, "243_雷公") => 80,
                    (4, "抓捕就绪" | "我方HP" | "抓获成功") => 100,
                    _ => 0,
                }
            },
            move |_| {
                let mut p = phase_ocr.borrow_mut();
                if *p == 3 {
                    *p = 4;
                    "REPEL’s".into()
                } else {
                    String::new()
                }
            },
            false,
        );
        assert_eq!(run.result(), "1", "roaming_flee_and_repel 应返回 1");
        assert_eq!(*phase.borrow(), 4, "应完整经过逃跑、转向、途中补喷与再抓获");
        assert!(
            run.ignored_redundant_releases
                .iter()
                .all(|(_, key)| key == "UP" || key == "DOWN"),
            "游走逃跑续寻仅允许折叠保护性 UP/DOWN 释放：{:?}",
            run.ignored_redundant_releases
        );
        out.push((
            "roaming_flee_and_repel.fr.subflow.no_tv.json".to_owned(),
            FlowReferenceFixture {
                schema_version: 1,
                route: "roaming_flee_and_repel".to_owned(),
                version: "fr".to_owned(),
                round: "subflow".to_owned(),
                use_tv: false,
                wait_ms: WaitSpec {
                    target_ms: None,
                    tv_ms: None,
                },
                script_version: "0.0.3".to_owned(),
                corpus_sha256: corpus_sha256.to_owned(),
                source_files: source_hashes(package, &[L18, L20]),
                simulated_inputs: vec![
                    "阶段0：@野生出现=100、@243_雷公=80、@野生逃跑=100；阶段1：@2号道路=100；阶段2：@换区=100；阶段3：OCR(FRLG_EN_ALL)=\"REPEL’s\" 触发途中补喷；阶段4：@野生出现=100、@243_雷公=80、@抓捕就绪=@我方HP=@抓获成功=100；已折叠保护性 UP/DOWN 释放".into(),
                ],
                events: run.events,
            },
        ));
    }

    // 3. 波克比骑车（A.8 第 7-8 步）：不用电视（Y 键取车）与用电视（背包第二页第四格取车），含 203 轮骑车与打开第 5 槽能力页。
    for use_tv in [false, true] {
        let enter_tv = u8::from(use_tv);
        let tv_name = if use_tv { "tv" } else { "no_tv" };
        let driver = format!(
            "\
$目标全国图鉴编号 = 175
$遭遇类型 = 1
$遭遇方法 = 1
$遭遇地点 = 99
$刚进入TV = {enter_tv}
$刚使用神奇糖果 = 0
$道具乱数模式 = 0
$波克比Seed复核已抓野生 = 1
PRINT \"FLOW_RECORD_BEGIN\"
$r = 获取波克比_Seed复核后执行专用骑车(175, {enter_tv})
CALL 打开能力值识图页面
PRINT \"FLOW_RECORD_END\"
PRINT \"RESULT|\" & $r
{main_helpers}"
        );
        fs::write(work_dir.join("main.ecs"), &driver).unwrap();
        let run = replay_with_ocr(work_dir, |_| 0, |_| String::new(), false);
        assert_eq!(run.result(), "1", "togepi_cycle ({tv_name}) 应返回 1");
        assert!(run.ignored_redundant_releases.is_empty());
        out.push((
            format!("togepi_cycle.fr.subflow.{tv_name}.json"),
            FlowReferenceFixture {
                schema_version: 1,
                route: "togepi_cycle".to_owned(),
                version: "fr".to_owned(),
                round: "subflow".to_owned(),
                use_tv,
                wait_ms: WaitSpec {
                    target_ms: None,
                    tv_ms: None,
                },
                script_version: "0.0.3".to_owned(),
                corpus_sha256: corpus_sha256.to_owned(),
                source_files: source_hashes(package, &[MAIN, L16, L27]),
                simulated_inputs: Vec::new(),
                events: run.events,
            },
        ));
    }

    // 4. 狩猎地带抓捕（A.6 四类最优动作序列 + 对方逃跑）。
    let safari_capture_cases = [
        (
            "safari_capture_rare",
            113u16,
            43usize,
            false,
            "调用 狩猎区抓捕(113, 0, 0)（吉利蛋/袋兽/飞天螳螂/凯罗斯/肯泰罗/哈克龙 43 步序列）；前 42 步回合结果返回 @抓捕就绪=100，第 43 步返回 @抓获成功=100",
        ),
        (
            "safari_capture_dratini",
            147u16,
            44usize,
            false,
            "调用 狩猎区抓捕(147, 0, 0)（迷你龙 44 步序列）；前 43 步回合结果返回 @抓捕就绪=100，第 44 步返回 @抓获成功=100",
        ),
        (
            "safari_capture_uncommon",
            47u16,
            44usize,
            false,
            "调用 狩猎区抓捕(47, 0, 0)（派拉斯特/摩鲁蛾/金鱼王 44 步序列）；前 43 步回合结果返回 @抓捕就绪=100，第 44 步返回 @抓获成功=100",
        ),
        (
            "safari_capture_default",
            32u16,
            30usize,
            false,
            "调用 狩猎区抓捕(32, 0, 0)（其余种类 30 球序列）；前 29 步回合结果返回 @抓捕就绪=100，第 30 步返回 @抓获成功=100",
        ),
        (
            "safari_capture_escape",
            32u16,
            1usize,
            true,
            "调用 狩猎区抓捕(32, 0, 0)；第 1 步菜单 @抓捕就绪=100，投球后回合结果返回 @野生逃跑=100",
        ),
    ];
    for (route, dex, target_step, escape, sim_desc) in safari_capture_cases {
        let driver = format!(
            "\
PRINT \"FLOW_RECORD_BEGIN\"
$r = 狩猎区抓捕({dex}, 0, 0)
PRINT \"FLOW_RECORD_END\"
PRINT \"RESULT|\" & $r
{main_helpers}"
        );
        fs::write(work_dir.join("main.ecs"), &driver).unwrap();
        let mut in_round_result = false;
        let mut actions_started = 0usize;
        let run = replay_with_ocr(
            work_dir,
            move |label| {
                if !in_round_result {
                    if label == "抓捕就绪" {
                        in_round_result = true;
                        actions_started += 1;
                        100
                    } else {
                        0
                    }
                } else if escape && actions_started == target_step {
                    if label == "野生逃跑" { 100 } else { 0 }
                } else if !escape && actions_started == target_step {
                    if label == "抓获成功" { 100 } else { 0 }
                } else if label == "抓捕就绪" {
                    in_round_result = false;
                    100
                } else {
                    0
                }
            },
            |_| String::new(),
            false,
        );
        let expected_ret = if escape { "2" } else { "1" };
        assert_eq!(run.result(), expected_ret, "{route} 应返回 {expected_ret}");
        assert!(run.ignored_redundant_releases.is_empty());
        out.push((
            format!("{route}.fr.subflow.no_tv.json"),
            FlowReferenceFixture {
                schema_version: 1,
                route: route.to_owned(),
                version: "fr".to_owned(),
                round: "subflow".to_owned(),
                use_tv: false,
                wait_ms: WaitSpec {
                    target_ms: None,
                    tv_ms: None,
                },
                script_version: "0.0.3".to_owned(),
                corpus_sha256: corpus_sha256.to_owned(),
                source_files: source_hashes(package, &[L17]),
                simulated_inputs: vec![sim_desc.to_owned()],
                events: run.events,
            },
        ));
    }

    out
}

/// R.5 / 录制入口守卫：未设置 `FRLG_SCRIPT_PACKAGE` 或传空串时必须明确报错，不得静默跳过。
#[test]
fn require_verified_package_rejects_missing_or_empty_path() {
    let missing = require_verified_package_from(None).unwrap_err();
    assert!(missing.contains("FRLG_SCRIPT_PACKAGE"), "{missing}");
    let empty = require_verified_package_from(Some(std::ffi::OsString::new())).unwrap_err();
    assert!(empty.contains("FRLG_SCRIPT_PACKAGE"), "{empty}");
}

/// 片段截取守卫：起止标记缺失、重复或倒序时必须显式报错，避免静默截错或截空。
#[test]
fn extract_main_snippet_rejects_missing_duplicate_or_inverted_markers() {
    let text = "header\nSTART\nbody\nEND\ntrailer\n";
    assert_eq!(
        extract_main_snippet(text, "示例", "START", "\nEND").unwrap(),
        "START\nbody"
    );
    assert!(extract_main_snippet(text, "示例", "MISSING", "\nEND").is_err());
    assert!(extract_main_snippet(text, "示例", "START", "MISSING").is_err());
    assert!(extract_main_snippet("START\nSTART\nEND", "示例", "START", "END").is_err());
    assert!(extract_main_snippet("END\nSTART", "示例", "START", "END").is_err());
}

/// 手动录制 0.0.3 全部流程对照数据并写入 `crates/frlg_automation/tests/fixtures/flow/`（含 `manifest.json` 哈希清单）。
///
/// 重录命令（在 `crates/` 目录执行）：
/// ```powershell
/// $env:FRLG_SCRIPT_PACKAGE = '<auto-poke-rng-scripts 检出目录>\bundles\frlg-automation\files'
/// cargo test --release -p bdsp_core_gateway --test frlg_shiny_replay record_flow_reference_fixtures -- --ignored --exact --nocapture
/// ```
#[test]
#[ignore = "手动录制 0.0.3 流程对照数据，需设置 FRLG_SCRIPT_PACKAGE"]
fn record_flow_reference_fixtures() {
    let (package, corpus_sha256) =
        require_verified_package_from(std::env::var_os("FRLG_SCRIPT_PACKAGE"))
            .unwrap_or_else(|err| panic!("{err}"));
    let extracts = extract_main_sources(&package);

    // 复用同一临时工程目录（原样 0.0.3 的 lib 与 ImgLabel），逐条改写 main.ecs 编译执行。
    let work = Temp::new("flow-record");
    copy_tree(&package.join("lib"), &work.0.join("lib"));
    copy_tree(&package.join("ImgLabel"), &work.0.join("ImgLabel"));

    let out_dir = PathBuf::from(env!("CARGO_MANIFEST_DIR"))
        .join("../frlg_automation/tests/fixtures/flow");
    fs::create_dir_all(&out_dir).unwrap();

    // 清理旧的 JSON，防止改名后残留过时对照文件。
    for entry in fs::read_dir(&out_dir).unwrap() {
        let path = entry.unwrap().path();
        if path.extension().and_then(|e| e.to_str()) == Some("json") {
            fs::remove_file(path).unwrap();
        }
    }

    let mut manifest_files = BTreeMap::new();
    let mut write_fixture = |file_name: String, fixture: FlowReferenceFixture| {
        let mut text = serde_json::to_string_pretty(&fixture).unwrap();
        text.push('\n');
        let bytes = text.as_bytes();
        let digest = sha256_bytes_hex(bytes);
        fs::write(out_dir.join(&file_name), bytes).unwrap();
        let duplicate = manifest_files.insert(file_name.clone(), digest);
        assert!(duplicate.is_none(), "重复写入对照文件：{file_name}");
    };

    for spec in route_specs() {
        let tv_options: &[bool] = match spec.tv_kind {
            TvKind::None => &[false],
            TvKind::YKey | TvKind::FishingBag | TvKind::SafariBag => &[false, true],
        };
        for &use_tv in tv_options {
            for formal in [false, true] {
                let (file_name, fixture) = record_route_fixture(
                    &work.0,
                    &package,
                    &corpus_sha256,
                    &extracts.helpers,
                    &spec,
                    formal,
                    use_tv,
                );
                write_fixture(file_name, fixture);
            }
        }
    }

    for (file_name, fixture) in record_subflow_fixtures(&work.0, &package, &corpus_sha256, &extracts)
    {
        write_fixture(file_name, fixture);
    }

    let manifest = FlowReferenceManifest {
        schema_version: 1,
        script_version: "0.0.3".to_owned(),
        corpus_sha256,
        files: manifest_files,
    };
    let mut manifest_text = serde_json::to_string_pretty(&manifest).unwrap();
    manifest_text.push('\n');
    fs::write(out_dir.join("manifest.json"), manifest_text.as_bytes()).unwrap();

    println!(
        "已录制 {} 份 0.0.3 流程对照数据及 manifest.json 到 {}",
        manifest.files.len(),
        out_dir.display()
    );
}
