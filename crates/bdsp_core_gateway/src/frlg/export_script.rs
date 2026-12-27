//! 每轮按键记录与复现脚本导出（SPEC-FRLG）。
//!
//! 按键记录是结构化数据，随运行历史保存和清理。复现脚本由记录单向生成，只重放按键，
//! 火叶流程不读取任何脚本。这里是火叶代码中唯一可以使用脚本录制与脚本库的地方，由架构门禁检查。
use super::{CoreGateway, RunGate, run_dir_order};
use crate::GatewayError;
use ecs_assets::TextDocument;
use ecs_runtime::{ScriptInput, ScriptRecorder, StickSide};
use frlg_automation::grass::Timing;
use frlg_rng::data;
use serde::{Deserialize, Serialize};
use serde_json::{Value, json};
use std::{
    cell::RefCell,
    fs, io,
    path::{Path, PathBuf},
};

const VERSION: u32 = 1;

/// 按键或摇杆的一次变化。摇杆坐标 0～255，128 为中立。
#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(untagged)]
pub(super) enum Control {
    Button { key: String, pressed: bool },
    Stick { stick: Side, x: u8, y: u8 },
}

#[derive(Clone, Copy, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub(super) enum Side {
    Left,
    Right,
}

impl From<&ScriptInput> for Control {
    fn from(input: &ScriptInput) -> Self {
        match input {
            ScriptInput::Button { key, pressed } => Self::Button {
                key: key.clone(),
                pressed: *pressed,
            },
            ScriptInput::Stick { side, x, y } => Self::Stick {
                stick: match side {
                    StickSide::Left => Side::Left,
                    StickSide::Right => Side::Right,
                },
                x: *x,
                y: *y,
            },
        }
    }
}

impl Control {
    fn input(&self) -> ScriptInput {
        match self {
            Self::Button { key, pressed } => ScriptInput::Button {
                key: key.clone(),
                pressed: *pressed,
            },
            Self::Stick { stick, x, y } => ScriptInput::Stick {
                side: match stick {
                    Side::Left => StickSide::Left,
                    Side::Right => StickSide::Right,
                },
                x: *x,
                y: *y,
            },
        }
    }

    fn same_control(&self, other: &Self) -> bool {
        match (self, other) {
            (Self::Button { key: a, .. }, Self::Button { key: b, .. }) => a == b,
            (Self::Stick { stick: a, .. }, Self::Stick { stick: b, .. }) => a == b,
            _ => false,
        }
    }

    fn released(&self) -> bool {
        matches!(
            self,
            Self::Button { pressed: false, .. } | Self::Stick { x: 128, y: 128, .. }
        )
    }

    fn release(&self) -> Self {
        match self {
            Self::Button { key, .. } => Self::Button {
                key: key.clone(),
                pressed: false,
            },
            Self::Stick { stick, .. } => Self::Stick {
                stick: *stick,
                x: 128,
                y: 128,
            },
        }
    }
}

/// 一次写手柄的时刻，网关单调时钟的毫秒。写入失败时 `written_ms` 为空，`error` 是原因。
#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub(super) struct Receipt {
    pub ms: u64,
    pub written_ms: Option<u64>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub error: Option<String>,
}

#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
pub(super) struct Edge {
    #[serde(flatten)]
    pub at: Receipt,
    #[serde(flatten)]
    pub control: Control,
}

/// 一轮的全部按键与导出时写在脚本开头的说明，保存为 `keys-<轮次>.json`。
#[derive(Clone, Debug, Default, PartialEq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub(super) struct RoundKeys {
    pub version: u32,
    /// 0 为测量轮，正式轮从 1 起。
    pub round: u64,
    pub plan: Value,
    /// 正式轮的各段等待，见 [`Timing`]。
    pub timing: Option<Value>,
    /// 写盘的本轮结果。遇闪、失败或停止的一轮可能没有。
    pub result: Option<Value>,
    /// 本轮怎样结束。
    pub ended: String,
    pub keys: Vec<Edge>,
}

/// 正在进行的一轮。写盘失败只告警，不影响流程。
#[derive(Default)]
pub(super) struct KeyLog(RefCell<Active>);

#[derive(Default)]
struct Active {
    dir: PathBuf,
    now: RoundKeys,
    held: Vec<Control>,
}

impl KeyLog {
    /// `dir` 是本次运行的目录，从第 0 轮开始记录。
    pub(super) fn new(dir: PathBuf, plan: Value) -> Self {
        Self(RefCell::new(Active {
            dir,
            now: RoundKeys {
                version: VERSION,
                plan,
                ..RoundKeys::default()
            },
            held: Vec::new(),
        }))
    }

    /// 登记一次手柄写入，`input` 为空表示归中。
    pub(super) fn record(&self, at: Receipt, input: Option<&ScriptInput>) {
        let mut active = self.0.borrow_mut();
        let edges = match input {
            Some(input) => vec![Control::from(input)],
            // SPEC-FRLG：脚本里没有“归中”，展开成此刻仍按着的各键松开。没有按着的键时不产生边沿。
            None => active.held.iter().map(Control::release).collect(),
        };
        for control in edges {
            // SPEC-LOCK：写入失败时手柄状态不变，仍算按着，留给下一次成功的归中松开。
            if at.error.is_none() {
                active.held.retain(|held| !held.same_control(&control));
                if !control.released() {
                    active.held.push(control.clone());
                }
            }
            active.now.keys.push(Edge {
                at: at.clone(),
                control,
            });
        }
    }

    pub(super) fn timing(&self, timing: Timing) {
        self.0.borrow_mut().now.timing = Some(json!({
            "seedMs": timing.seed_ms, "tv": timing.waits.tv,
            "f2": timing.waits.f2, "menu": timing.waits.menu,
        }));
    }

    pub(super) fn result(&self, result: &Value) {
        self.0.borrow_mut().now.result = Some(result.clone());
    }

    /// 结束当前轮并写盘，之后的按键归第 `round` 轮，存到 `dir`。写盘失败返回原因，记录照常切换。
    pub(super) fn next_round(&self, round: u64, dir: PathBuf) -> Result<(), String> {
        let ended = if round == 1 {
            "测量完成"
        } else {
            "已重开下一轮"
        };
        let saved = self.save(ended);
        let mut active = self.0.borrow_mut();
        let plan = std::mem::take(&mut active.now.plan);
        active.now = RoundKeys {
            version: VERSION,
            round,
            plan,
            ..RoundKeys::default()
        };
        active.dir = dir;
        saved
    }

    fn save(&self, ended: &str) -> Result<(), String> {
        let mut active = self.0.borrow_mut();
        active.now.ended = ended.to_owned();
        let bytes = serde_json::to_vec(&active.now).map_err(|e| e.to_string())?;
        let file = active.dir.join(format!("keys-{}.json", active.now.round));
        ecs_assets::atomic_write_bytes(file, &bytes).map_err(|e| e.to_string())
    }

    /// 诊断包附带的最后一轮，含脚本正文。生成失败时写明原因。
    pub(super) fn replay(&self, run: &str) -> Value {
        let active = self.0.borrow();
        match script(&active.now, run) {
            Ok(text) => json!({"round":active.now.round, "script":text}),
            Err(error) => json!({"round":active.now.round, "error":error}),
        }
    }
}

impl RunGate<'_> {
    /// 运行结束后保存最后一轮，正常结束和手动停止也保存。须在手柄归中之后、发布终态之前调用，
    /// 界面看到运行结束时最近一轮已经可以导出。`released` 是收尾归中的结果。
    pub(super) fn close_round(
        &self,
        gateway: &CoreGateway,
        error: Option<&str>,
        completed: bool,
        released: Result<(), String>,
    ) {
        let Some(trace) = &self.trace else { return };
        let ms = gateway.clock.now_ms();
        let at = Receipt {
            ms,
            written_ms: released.is_ok().then_some(ms),
            error: released.err(),
        };
        // 正常情况下每一键都已归中，这里只补上中断时仍按着的键。
        trace.keys.record(at, None);
        let noted = self.outcome.text.borrow().clone();
        let ended = match error {
            Some(error) => error.to_owned(),
            None if completed => noted.unwrap_or_else(|| "正常结束".into()),
            None => "手动停止".into(),
        };
        if let Err(cause) = trace.keys.save(&ended) {
            gateway.publish_frlg_warning(format!("本轮按键记录保存失败，{cause}"));
        }
    }
}

/// 把一轮记录转成脚本。`run` 是运行编号，只写进说明。
///
/// 时刻取写入完成的毫秒，此时按键才对游戏生效。写入失败的边沿没有生效，不进脚本。
fn script(round: &RoundKeys, run: &str) -> Result<String, String> {
    let written = || {
        round
            .keys
            .iter()
            .filter_map(|edge| edge.at.written_ms.map(|ms| (ms, edge.control.input())))
    };
    let start = written().next().map_or(0, |(ms, _)| ms);
    let mut recorder = ScriptRecorder::new(start);
    let mut end = start;
    for (ms, input) in written() {
        recorder.record(ms, &input)?;
        end = ms;
    }
    let body = recorder.finish(end)?;
    let mut text = String::new();
    for line in header(round, run) {
        // 停机原因可能含换行，逐行加注释号，避免被当成语句。
        for line in line.lines() {
            text.push_str(&format!("# {line}\n"));
        }
    }
    text.push_str(&body);
    text.push('\n');
    Ok(text)
}

fn header(round: &RoundKeys, run: &str) -> Vec<String> {
    let plan = &round.plan;
    // 方案内容随路线种类而异，缺少的项不写。
    let mut target: Vec<String> = Vec::new();
    if let Some(id) = plan["targetSpecies"].as_u64() {
        target.push(species(id));
    }
    let zh = &data::game_text()["location_en_to_zh"];
    if let Some(location) = plan["location"].as_str() {
        target.push(zh[location].as_str().unwrap_or(location).to_owned());
    }
    for key in ["category", "game"] {
        target.extend(plan[key].as_str().map(str::to_owned));
    }
    if let Some(seed) = plan["targetSeed"].as_str() {
        target.push(format!("Seed {seed}"));
    }
    for (key, label, unit) in [("advances", "", " 帧"), ("seedMode", "Seed 模式 ", "")] {
        if let Some(value) = plan[key].as_u64() {
            target.push(format!("{label}{value}{unit}"));
        }
    }
    let name = match round.round {
        0 => "第 0 轮（测量）".into(),
        n => format!("第 {n} 轮"),
    };
    let from = match round.round {
        0 => "点「开始」时的画面",
        1 => "测量轮结束时的地图",
        _ => "上一轮结束时的能力页",
    };
    let mut lines = vec![
        "火红叶绿复现脚本，由程序导出。只重放按键，不看画面，也不作判断。".into(),
        format!("运行 {run}，{name}"),
        format!("目标：{}", target.join("，")),
    ];
    lines.push(match &round.timing {
        Some(t) => format!(
            "各段等待：封面 {} ms，TV 推帧 {}（60 Hz），F2 推帧 {}（120 Hz），菜单 {}",
            t["seedMs"],
            t["tv"],
            t["f2"],
            if t["menu"] == true { "开" } else { "关" }
        ),
        None => "各段等待：测量或未进入正式轮，没有推帧".into(),
    });
    if let Some(result) = &round.result {
        lines.push(format!(
            "本轮结果：{}，{} 级，性格 {}，能力 {}",
            result["species"].as_u64().map(species).unwrap_or_default(),
            result["level"],
            result["nature"].as_str().unwrap_or_default(),
            result["stats"]
        ));
        let hits = result["candidates"]
            .as_array()
            .map_or(&[][..], Vec::as_slice);
        if hits.is_empty() {
            lines.push("反查：无解".into());
        }
        for hit in hits {
            lines.push(format!(
                "反查：Seed {} / {} 帧，索引偏差 {:+}，帧偏差 {:+}",
                hit["seed"].as_str().unwrap_or_default(),
                hit["advances"],
                hit["rowDelta"].as_i64().unwrap_or_default(),
                hit["frameDelta"].as_i64().unwrap_or_default()
            ));
        }
    }
    lines.push(format!("结束：{}", round.ended));
    lines.push(format!("起点：{from}。从第一次按键开始计时。"));
    let failed = round.keys.iter().filter(|edge| edge.at.error.is_some());
    match (round.keys.is_empty(), failed.count()) {
        (true, _) => lines.push("本轮没有发出按键。".into()),
        (_, 0) => {}
        (_, n) => lines.push(format!("另有 {n} 次按键写入失败，未收入。")),
    }
    lines
}

fn species(id: u64) -> String {
    let name = data::species_name(id as u16);
    match data::game_text()["species_en_to_zh"][&name].as_str() {
        Some(zh) => format!("{zh}（{name}）"),
        None => name,
    }
}

/// 运行历史里的一轮。`recorded` 为假表示旧版本留下的结果，没有按键记录，不能导出。
#[derive(Clone, Copy, Debug, PartialEq, Eq, Serialize)]
pub(super) struct Round {
    pub round: u64,
    pub recorded: bool,
}

#[derive(Debug, PartialEq, Eq, Serialize)]
pub(super) struct Run {
    /// 运行编号，即 `native-runs` 下的目录名。
    pub run: String,
    pub rounds: Vec<Round>,
}

fn round_dir(run: &Path, round: u64) -> PathBuf {
    run.join("rounds").join(round.to_string())
}

fn keys_file(run: &Path, round: u64) -> Option<PathBuf> {
    let name = format!("keys-{round}.json");
    [run.join(&name), round_dir(run, round).join(name)]
        .into_iter()
        .find(|file| file.is_file())
}

fn names(dir: &Path) -> io::Result<Vec<String>> {
    match fs::read_dir(dir) {
        Ok(entries) => entries
            .map(|entry| Ok(entry?.file_name().to_string_lossy().into_owned()))
            .collect(),
        Err(error) if error.kind() == io::ErrorKind::NotFound => Ok(Vec::new()),
        Err(error) => Err(error),
    }
}

/// 现存的运行历史，由旧到新。旧版本的运行按结果文件列出轮次。
pub(super) fn history(runs: &Path) -> io::Result<Vec<Run>> {
    let mut dirs: Vec<_> = names(runs)?
        .into_iter()
        .filter_map(|name| Some((run_dir_order(&name)?, name)))
        // 只看本模块创建的目录，不跟随链接。
        .filter(|(_, name)| {
            fs::symlink_metadata(runs.join(name))
                .is_ok_and(|meta| meta.is_dir() && !ecs_assets::is_link(&meta))
        })
        .collect();
    dirs.sort_unstable();
    dirs.into_iter()
        .map(|(_, run)| {
            let dir = runs.join(&run);
            let mut found: Vec<u64> = names(&dir)?
                .iter()
                .filter_map(|name| match name.as_str() {
                    "result.json" => Some(1),
                    "verification.json" => Some(2),
                    _ => name
                        .strip_prefix("keys-")?
                        .strip_suffix(".json")?
                        .parse()
                        .ok(),
                })
                .collect();
            for name in names(&dir.join("rounds"))? {
                if let Ok(round) = name.parse::<u64>()
                    && (keys_file(&dir, round).is_some()
                        || round_dir(&dir, round).join("result.json").is_file())
                {
                    found.push(round);
                }
            }
            found.sort_unstable();
            found.dedup();
            let rounds = found
                .into_iter()
                .map(|round| Round {
                    round,
                    recorded: keys_file(&dir, round).is_some(),
                })
                .collect();
            Ok(Run { run, rounds })
        })
        .collect()
}

/// 两项都省略时导出最近一轮。只给运行编号时导出该次运行的最后一轮。
#[derive(Debug, Default, Deserialize)]
#[serde(deny_unknown_fields)]
pub(super) struct ExportCommand {
    run: Option<String>,
    round: Option<u64>,
}

impl CoreGateway {
    fn native_runs(&self) -> PathBuf {
        self.frlg_dir().join("native-runs")
    }

    pub(super) fn frlg_history(&self) -> Result<Value, GatewayError> {
        let runs = history(&self.native_runs()).map_err(GatewayError::from_error)?;
        serde_json::to_value(runs).map_err(GatewayError::from_error)
    }

    /// 生成复现脚本并存进脚本库，返回脚本页可直接打开的 `path`。
    pub(super) fn export_frlg_script(&self, command: ExportCommand) -> Result<Value, GatewayError> {
        let failed = |reason: String| GatewayError::coded("SCRIPT_EXPORT_FAILED", reason);
        if command.run.is_none() && command.round.is_some() {
            return Err(GatewayError::coded(
                "INVALID_PAYLOAD",
                "指定轮次时须同时指定运行编号",
            ));
        }
        let runs = self.native_runs();
        let all = history(&runs).map_err(|e| failed(e.to_string()))?;
        // 编号只用来在现有目录里查找，不直接拼进路径。
        let picked = all
            .iter()
            .rev()
            .filter(|run| command.run.as_ref().is_none_or(|name| *name == run.run))
            .flat_map(|run| run.rounds.iter().rev().map(move |round| (&run.run, *round)))
            .filter(|(_, round)| command.round.is_none_or(|n| n == round.round))
            .collect::<Vec<_>>();
        let (run, Round { round, .. }) = *picked
            .iter()
            .find(|(_, round)| round.recorded)
            .ok_or_else(|| {
                failed(
                    match (picked.is_empty(), command.run.is_some()) {
                        (false, _) => "旧版本的运行没有按键记录，不能导出复现脚本",
                        (true, true) => "这一轮不存在或已被清理",
                        (true, false) => "暂无可导出的运行",
                    }
                    .into(),
                )
            })?;
        let file = keys_file(&runs.join(run), round)
            .ok_or_else(|| failed("这一轮不存在或已被清理".into()))?;
        let bytes = fs::read(file).map_err(|e| failed(e.to_string()))?;
        let keys: RoundKeys = serde_json::from_slice(&bytes)
            .map_err(|error| failed(format!("按键记录无法读取，{error}")))?;
        if keys.version != VERSION {
            return Err(failed("按键记录来自其他版本，请用对应版本导出".into()));
        }
        let text = script(&keys, run).map_err(failed)?;
        let path = self
            .save_replay(&format!("火叶复现-{run}-第{round}轮"), &text)
            .map_err(|e| failed(e.to_string()))?;
        Ok(json!({"path":path, "run":run, "round":round}))
    }

    // 玩家可能在脚本页改过上次导出的脚本。内容相同则沿用，不同则另取编号，不覆盖。
    fn save_replay(&self, stem: &str, text: &str) -> io::Result<String> {
        let library = self.script_repository();
        for copy in 1u32.. {
            let path = match copy {
                1 => format!("{stem}.ecs"),
                _ => format!("{stem}-{copy}.ecs"),
            };
            match library.read(&path) {
                Ok(saved) if saved.text() == text => return Ok(path),
                Ok(_) => {}
                Err(error) if error.kind() == io::ErrorKind::NotFound => {
                    library.save(&path, &TextDocument::new(text))?;
                    return Ok(path);
                }
                // 同名文件不是可读的脚本时也不覆盖。
                Err(error) if error.kind() == io::ErrorKind::InvalidData => {}
                Err(error) => return Err(error),
            }
        }
        unreachable!("编号不会耗尽")
    }
}

#[cfg(test)]
mod tests {
    use super::super::{native, sim::game};
    use super::*;
    use ecs_runtime::{
        AdapterError, GamepadSink, LabelEvaluator, RuntimeClock, ScriptProgress, ScriptRuntime,
        VirtualClock, compile_text,
    };
    use std::collections::BTreeMap;

    struct Player(VirtualClock, Vec<(u64, Control)>);
    impl GamepadSink for Player {
        fn apply(&mut self, input: &ScriptInput) -> Result<(), AdapterError> {
            self.1.push((self.0.now_ms(), Control::from(input)));
            Ok(())
        }
        fn neutral_for_pause(&mut self) -> Result<(), AdapterError> {
            Ok(())
        }
    }

    struct NoLabels;
    impl LabelEvaluator for NoLabels {
        fn evaluate(
            &mut self,
            _: &str,
            _: &ecs_assets::ScriptLocation,
        ) -> Result<i32, AdapterError> {
            panic!("复现脚本不看画面")
        }
    }

    /// 在虚拟时钟上跑完脚本，返回从 0 起算的每次变化。
    fn play_script(text: &str) -> Vec<(u64, Control)> {
        let clock = VirtualClock::default();
        let mut player = Player(clock.clone(), Vec::new());
        let program = compile_text("复现.ecs", text).unwrap();
        let mut labels = NoLabels;
        let mut run = ScriptRuntime::new("复现", program, clock.clone(), &mut player, &mut labels);
        loop {
            match run.poll(64).unwrap() {
                ScriptProgress::Waiting(ms) => {
                    clock.advance(u64::from(ms));
                }
                ScriptProgress::Finished => break,
                _ => {}
            }
        }
        drop(run);
        player.1
    }

    fn from_first(mut edges: Vec<(u64, Control)>) -> Vec<(u64, Control)> {
        let start = edges.first().map_or(0, |edge| edge.0);
        edges.iter_mut().for_each(|edge| edge.0 -= start);
        edges
    }

    fn button(key: &str, pressed: bool) -> Control {
        Control::Button {
            key: key.into(),
            pressed,
        }
    }

    /// 虚拟游戏自己收到的按键，不经过本模块的记录。写入耗时 1 ms，之后才生效。
    fn received(world: &game::World) -> Vec<(u64, Control)> {
        let mut held = None;
        world
            .trace
            .iter()
            .filter_map(|(ms, text)| {
                if let Some(key) = text.strip_prefix("按下 ") {
                    held = Some(key.to_owned());
                    Some((ms + world.write_ms, button(key, true)))
                } else if text == "归中" {
                    Some((ms + world.write_ms, button(&held.take()?, false)))
                } else {
                    None
                }
            })
            .collect()
    }

    fn read(run: &Path) -> Vec<RoundKeys> {
        (0..)
            .map_while(|round| keys_file(run, round))
            .map(|file| serde_json::from_slice(&fs::read(file).unwrap()).unwrap())
            .collect()
    }

    /// SPEC-FRLG：每个虚拟场景的每一轮都有记录，脚本重放的按键和时刻与游戏当时收到的一致。
    /// 覆盖正常结束、遇闪、失败、复测、连续校准，以及在各个时刻手动停止。
    #[test]
    fn every_round_replays_exactly_what_the_game_received() {
        let mut stops = vec![None; game::cases().len()];
        let mut cases = game::cases();
        for step in 0..24 {
            cases.push(game::cases().remove(3));
            stops.push(Some(5000 + step * 9_973));
        }
        for (case, stop) in cases.into_iter().zip(stops) {
            let dir = tempfile::tempdir().unwrap();
            let context = format!("{} {stop:?}", case.name);
            let world = native::play_until(dir.path(), case, stop);
            let rounds = read(dir.path());
            let mut all = Vec::new();
            for (index, round) in rounds.iter().enumerate() {
                assert_eq!(round.round, index as u64, "{context}");
                assert_eq!(round.timing.is_some(), index > 0, "{context}");
                assert!(!round.ended.is_empty(), "{context}");
                let written: Vec<_> = round
                    .keys
                    .iter()
                    .map(|edge| (edge.at.written_ms.unwrap(), edge.control.clone()))
                    .collect();
                let text = script(round, "1").unwrap();
                assert_eq!(
                    play_script(&text),
                    from_first(written.clone()),
                    "{context}\n{text}"
                );
                all.extend(written);
            }
            assert_eq!(all, received(&world), "{context}");
            let last = rounds.last().unwrap();
            if stop.is_some_and(|at| world.now < at + 1000) {
                assert_eq!(last.ended, "手动停止", "{context}");
            }
            let results = world.trace.iter().filter(|(_, t)| t.starts_with("结果 "));
            let kept = rounds.iter().filter(|round| round.result.is_some());
            assert_eq!(kept.count(), results.count(), "{context}");
        }
    }

    /// SPEC-LOCK：归中展开为仍按着的各键和摇杆松开。写入失败的变化没有生效，不进脚本，
    /// 留到下一次成功的归中再松开，跨轮次也不丢。性质：任意按键、失败与换轮组合，
    /// 每轮重放后的手柄状态与设备逐毫秒一致。
    #[test]
    fn neutral_expands_to_releases_and_failed_writes_are_left_out() {
        let mut seed = 0x9e37_79b9_u64;
        let mut next = |limit: u64| {
            seed ^= seed << 13;
            seed ^= seed >> 7;
            seed ^= seed << 17;
            seed % limit
        };
        type State = BTreeMap<String, Control>;
        // 每个时刻最后的手柄状态，中立的控件不列。
        fn states(edges: &[(u64, Control)]) -> Vec<(u64, State)> {
            let mut now = State::new();
            let mut all: Vec<(u64, State)> = Vec::new();
            for (ms, control) in edges {
                let name = match control {
                    Control::Button { key, .. } => key.clone(),
                    Control::Stick { stick, .. } => format!("{stick:?}"),
                };
                if control.released() {
                    now.remove(&name);
                } else {
                    now.insert(name, control.clone());
                }
                all.retain(|row| row.0 != *ms);
                all.push((*ms, now.clone()));
            }
            all.dedup_by(|b, a| a.1 == b.1);
            all
        }
        let stick = |stick, x, y| Control::Stick { stick, x, y };
        for trial in 0..300 {
            let log = KeyLog::new(PathBuf::new(), Value::Null);
            let mut device: Vec<Control> = Vec::new();
            let mut truth = Vec::new();
            let mut ms = 100;
            for _ in 0..next(30) + 1 {
                // 两次写入至少隔 1 ms，只有同一次归中的多个松开落在同一毫秒。
                ms += next(3) * 17 + 1;
                let failed = next(4) == 0;
                let at = Receipt {
                    ms,
                    written_ms: (!failed).then_some(ms),
                    error: failed.then(|| "串口已断开".into()),
                };
                let control = match next(6) {
                    0 | 1 => {
                        log.record(at, None);
                        if !failed {
                            truth.extend(device.drain(..).map(|c| (ms, c.release())));
                        }
                        continue;
                    }
                    2 => stick(Side::Left, 0, 128),
                    3 => stick(Side::Right, 128, 255),
                    n => button(["A", "UP"][n as usize - 4], next(4) > 0),
                };
                log.record(at, Some(&control.input()));
                if !failed {
                    device.retain(|held| !held.same_control(&control));
                    if !control.released() {
                        device.push(control.clone());
                    }
                    truth.push((ms, control));
                }
            }
            ms += 1;
            log.record(
                Receipt {
                    ms,
                    written_ms: Some(ms),
                    error: None,
                },
                None,
            );
            truth.extend(device.drain(..).map(|c| (ms, c.release())));
            let round = log.0.borrow().now.clone();
            // 存盘再读回来，内容不变。
            let saved = serde_json::to_vec(&round).unwrap();
            assert_eq!(serde_json::from_slice::<RoundKeys>(&saved).unwrap(), round);
            let text = script(&round, "1").unwrap();
            let expected = states(&truth);
            let expected: Vec<_> = expected
                .into_iter()
                .skip_while(|row| row.1.is_empty())
                .collect();
            let start = expected.first().map_or(0, |row| row.0);
            let expected: Vec<_> = expected
                .into_iter()
                .map(|(ms, s)| (ms - start, s))
                .collect();
            assert_eq!(states(&play_script(&text)), expected, "{trial}\n{text}");
        }
    }

    // 换轮时仍按着的键记在下一轮松开，不会当成没按过。
    #[test]
    fn a_key_held_across_rounds_is_released_in_the_next_record() {
        let dir = tempfile::tempdir().unwrap();
        let log = KeyLog::new(dir.path().to_owned(), Value::Null);
        let at = |ms, ok: bool| Receipt {
            ms,
            written_ms: ok.then_some(ms),
            error: (!ok).then(|| "串口已断开".into()),
        };
        log.record(at(10, true), Some(&button("A", true).input()));
        log.record(at(60, false), None);
        log.next_round(1, dir.path().to_owned()).unwrap();
        log.record(at(70, true), None);
        log.save("手动停止").unwrap();
        let rounds = read(dir.path());
        assert_eq!(rounds[1].keys[0].control, button("A", false));
        let text = script(&rounds[0], "1").unwrap();
        assert!(text.contains("另有 1 次按键写入失败"), "{text}");
    }

    /// 说明写明目标、Seed、各段等待和结果。停机原因里的换行不能变成可执行的语句。
    #[test]
    fn the_header_names_the_target_waits_and_result() {
        let dir = tempfile::tempdir().unwrap();
        let mut case = game::cases().remove(0);
        case.mode = "单轮";
        native::play_until(dir.path(), case, None);
        let mut round = read(dir.path()).remove(1);
        round.ended = "识别失败\nA 100\r\nHOME".into();
        let text = script(&round, "1766000000000").unwrap();
        let head: Vec<_> = text
            .lines()
            .take_while(|line| line.starts_with('#'))
            .collect();
        let head = head.join("\n");
        for part in [
            "运行 1766000000000，第 1 轮",
            "目标：大嘴蝠（Golbat）",
            "Seed B744",
            "11985 帧",
            "各段等待：封面 ",
            "F2 推帧 ",
            "本轮结果：派拉斯特（Parasect），49 级",
            "反查：Seed ",
            "结束：识别失败\n# A 100\n# HOME",
        ] {
            assert!(head.contains(part), "缺少「{part}」\n{head}");
        }
        // 没有按键的一轮也能打开，说明写明没有发键。
        let empty = script(&RoundKeys::default(), "1").unwrap();
        assert!(empty.contains("本轮没有发出按键"));
        assert_eq!(play_script(&empty), []);
    }
}
