use super::*;
use ecs_runtime::{
    GamepadSink, LabelEvaluator, RuntimeClock, ScriptInput, ScriptLocation, ScriptProgress,
    ScriptRuntime, VirtualClock, compile_text,
};

// FRLG-01：按同一虚拟时钟记录实际脚本按下和抬起的时刻，避免只核对生成文字。
#[derive(Default)]
struct Pad {
    time: VirtualClock,
    keys: Vec<(String, bool, u64)>,
}

impl GamepadSink for Pad {
    fn apply(&mut self, input: &ScriptInput) -> Result<(), AdapterError> {
        let ScriptInput::Button { key, pressed } = input else {
            panic!("意外摇杆")
        };
        self.keys.push((key.clone(), *pressed, self.time.now_ms()));
        Ok(())
    }
    fn neutral_for_pause(&mut self) -> Result<(), AdapterError> {
        Ok(())
    }
}
impl LabelEvaluator for Pad {
    fn evaluate(&mut self, _: &str, _: &ScriptLocation) -> Result<i32, AdapterError> {
        panic!("计算阶段不能读屏")
    }
}

const STARTUP: &str = r#"FUNC 执行RNG启动与目标获取(): INT
    $SeedBlackout肩键保持MS = 25820 + $NXSeed平台偏移MS
    $SeedBlackout最短MS = 4700 + $SeedBlackout肩键保持MS
    IF $Seed模式 >= 4 and $Seed模式 <= 9
        IF $SeedMS < $SeedBlackout最短MS
            RETURN -1
        ENDIF
        $SeedMS_Blackout = $SeedMS - $SeedBlackout最短MS
        WAIT 4700
        IF $Seed模式 == 4 or $Seed模式 == 6 or $Seed模式 == 8
            R DOWN
        ELSE
            L DOWN
        ENDIF
        WAIT $SeedBlackout肩键保持MS
        IF $Seed模式 == 4 or $Seed模式 == 6 or $Seed模式 == 8
            R UP
        ELSE
            L UP
        ENDIF
        WAIT $SeedMS_Blackout
    ELSE
        WAIT $SeedMS
    ENDIF
    $time_OP = TIME()
    RETURN 1
ENDFUNC
$result = 执行RNG启动与目标获取()
"#;

fn playback(code: &str) -> (Vec<(String, bool, u64)>, u64) {
    with_signals(code, u64::MAX, u64::MAX)
}

fn with_signals(code: &str, copyright_ms: u64, title_ms: u64) -> (Vec<(String, bool, u64)>, u64) {
    let mut pad = Pad::default();
    let time = pad.time.clone();
    let mut labels = Pad::default();
    let program = compile_text("main.ecs", code).unwrap();
    let mut signals = Signals {
        time: time.clone(),
        copyright_ms,
        title_ms,
    };
    let mut run = ScriptRuntime::new("启动时序", program, &time, &mut pad, &mut labels)
        .with_external(&mut signals);
    loop {
        match run.poll(512).unwrap() {
            ScriptProgress::Waiting(ms) => {
                time.advance(u64::from(ms));
            }
            ScriptProgress::Runnable => {}
            ScriptProgress::Finished => break,
            ScriptProgress::Paused => panic!(),
        }
    }
    drop(run);
    (pad.keys, time.now_ms())
}

// H12：Switch 2 模式 8 的 B744 / 11985 在 4700 ms 才按 R 会错过暗转。
// 与 auto-poke-rng 相同，4/6/8 只移动按下边沿，L 和 NX1 以及最短可执行边界均保持。
#[test]
fn blackout_edges_and_seed_deadline() {
    let body = STARTUP;
    for offset in [-750, 0] {
        for mode in [8, 4, 6, 5, 7, 9, 0, 1, 2, 3, 10] {
            for seed_ms in [66753, 30520 + offset, 30519 + offset] {
                let code = format!(
                    "$Seed模式 = {mode}\n$NXSeed平台偏移MS = {offset}\n$SeedMS = {seed_ms}\n{body}"
                );
                let (mut keys, total) = playback(&code);
                if offset < 0 && matches!(mode, 4 | 6 | 8) && seed_ms >= 30520 + offset {
                    assert_eq!(keys[0], ("R".into(), true, 4700));
                    keys[0].2 = 3700;
                }
                let patched = blackout(&code).unwrap();
                assert_eq!(
                    playback(&patched),
                    (keys, total),
                    "模式 {mode} 偏移 {offset} Seed {seed_ms}"
                );
            }
        }
    }
}

// H12 / H15：只用可控时钟等待信号。未见匹配时模拟整个观测预算用尽。
struct Signals {
    time: VirtualClock,
    copyright_ms: u64,
    title_ms: u64,
}

impl ecs_runtime::ScriptExternal for Signals {
    fn call(
        &mut self,
        module: &str,
        function: &str,
        args: &[ScriptValue],
        _: &ScriptLocation,
    ) -> Result<ScriptValue, AdapterError> {
        assert_eq!((module, function), ("frlg", "等待开场"));
        let [ScriptValue::Int(signal), ScriptValue::Int(budget)] = args else {
            panic!()
        };
        let due = match signal {
            1 => self.copyright_ms,
            2 | 3 => self.title_ms,
            4 => self.copyright_ms,
            _ => panic!(),
        };
        let delay = due.saturating_sub(self.time.now_ms());
        assert!(*budget > 0);
        // 已确认版权的晚暗转由原生观察器续期一次。有限值表示它实际返回的时间。
        let limit = if *signal == 1 && due != u64::MAX {
            *budget as u64 + 2700
        } else {
            *budget as u64
        };
        self.time.advance(delay.min(limit));
        Ok(ScriptValue::Int(i32::from(delay < limit)))
    }
}

// H20：测量轮 Y 后 1050 ms 遇到电视淡入，B 会被吞。只计算光标就绪之后的额外时间，
// 固定段仍是 1050 + 1550；正式轮保持 TV 等待，按下时刻不能被识图耗时重复推迟。
#[test]
fn television_timing_keeps_measurement_overhead_out_of_f2() {
    let tv = r#"EXTERN FUNC 等待开场($信号: INT, $预算: INT): INT FROM "frlg"
FUNC 执行TV等待流程
    Y
    1000
    IF $循环计数 == 0
        $time_TV等待开始 = TIME()
        $第0轮TV等待请求 = $TV等待MS
    ENDIF
    WAIT $TV等待MS
    IF $循环计数 == 0
        $time_TV等待结束 = TIME()
    ENDIF
    B
    1500
    IF $循环计数 == 0
        $time_TV结束 = TIME()
    ENDIF
ENDFUNC
CALL 执行TV等待流程
IF $循环计数 == 0 and $time_TV等待结束 - $time_TV等待开始 != $第0轮TV等待请求
    A
ENDIF
"#;
    for ready in [1150, 1235, 1600, 2100] {
        for (round, ms) in [(0, 0), (1, 0), (1, 900), (2, 1100)] {
            let down = ready.max(1050 + ms);
            for exit in [400, 1500, 1960] {
                for timeline in [false, true] {
                    let mut code = format!(
                        "$time_TV等待开始 = 0\n$time_TV等待结束 = 0\n$第0轮TV等待请求 = 0\n$循环计数 = {round}\n$TV等待MS = {ms}\n{tv}"
                    );
                    if timeline {
                        code=code.replace("    WAIT $TV等待MS\n","    $Seed时间轴开始 = TIME()\n    $Seed时间轴结果 = 执行时间轴等待到($Seed时间轴开始, $TV等待MS)\n");
                        code.push_str(
                            r#"
FUNC 执行时间轴等待到($起点: INT, $截止: INT): INT
    $剩余 = $起点 + $截止 - TIME()
    IF $剩余 > 0
        WAIT $剩余
    ENDIF
    RETURN 1
ENDFUNC
"#,
                        );
                    }
                    let (keys, total) =
                        with_signals(&television(&code).unwrap(), down + 50 + exit, ready);
                    assert_eq!(keys[2], ("B".into(), true, down));
                    assert_eq!(keys.len(), 4, "{round} {ms} {ready} {keys:?}");
                    assert_eq!(total, down + 50 + exit.max(1500));
                }
            }
        }
    }
}

#[test]
fn observed_edges_keep_release_and_seed_deadlines() {
    for mode in [8, 9, 0, 4, 5, 6, 7] {
        for signal in [3100, 3540, 3683, 3684, 4683, 4684, 7000, u64::MAX] {
            for round in [0, 1] {
                let prefix = format!(
                    "$Seed模式 = {mode}\n$NXSeed平台偏移MS = -750\n$SeedMS = 66753\n$第0轮Seed等待请求 = 66753\n$循环计数 = {round}\n$调试日志输出 = 0\n"
                );
                let code = format!("{prefix}{STARTUP}");
                let patched = follow_screen(&blackout(&code).unwrap()).unwrap();
                let (keys, total) = with_signals(&patched, signal, 31120);
                assert_eq!(
                    total,
                    if round == 0 { 31120 } else { 66753 },
                    "模式 {mode} 第 {round} 轮"
                );
                if mode == 0 {
                    assert!(keys.is_empty());
                } else {
                    let (key, fallback) = if mode % 2 == 0 {
                        ("R", 3700)
                    } else {
                        ("L", 4700)
                    };
                    // 未检测到版权用名义等待。检测到文字后仍未见暗转，用已耗尽的实际预算。
                    let down = if signal == u64::MAX {
                        fallback
                    } else {
                        signal.min(fallback - 16 + 2700)
                    };
                    assert_eq!(
                        keys,
                        [(key.into(), true, down), (key.into(), false, 29770)],
                        "模式 {mode} 版权 {signal}"
                    );
                }
                if round == 0 {
                    assert_eq!(with_signals(&patched, signal, 70000).1, 66753);
                }
            }
        }
    }
}

// H12 / H15：绝对时钟从恢复游戏的 A 之前起算，兼容方案也可从该键之后起算。
// 观察到版权后，慢设备的暗转可能晚于名义等待，测量轮只能扣除尚未消耗的尾段。
#[test]
fn timeline_tracks_slow_fade_without_changing_the_cover_deadline() {
    let tail = "        WAIT $SeedMS_Blackout\n    ELSE\n        WAIT $SeedMS\n";
    let absolute = "        $Seed时间轴结果 = 执行时间轴等待到($time_start, $SeedMS)\n";
    let body = STARTUP
        .replace(tail, &format!("{absolute}    ELSE\n{absolute}"))
        .replace(
            "    $time_OP = TIME()",
            r#"    $time_OP = TIME()
    $Seed时间轴截止 = $time_start + $SeedMS
    $Seed时间轴实际 = $time_OP - $time_start
    $Seed时间轴超时 = $Seed时间轴实际 - $SeedMS
    IF $Seed时间轴截止 != $time_OP or $Seed时间轴超时 != 0
        B 50
    ENDIF
    IF $循环计数 == 0 and $第0轮Seed等待请求 != $Seed时间轴实际
        B 50
    ENDIF
    X 50"#,
        );
    for mode in [0, 4, 9] {
        for round in [0, 1] {
            for elapsed in [0, 50] {
                let prefix = format!(
                    r#"FUNC 执行时间轴等待到($起点: INT, $截止: INT): INT
    $剩余 = $起点 + $截止 - TIME()
    IF $剩余 > 0
        WAIT $剩余
    ENDIF
    RETURN 1
ENDFUNC
$Seed模式 = {mode}
$NXSeed平台偏移MS = -750
$循环计数 = {round}
$SeedMS = 64288
$第0轮Seed等待请求 = $SeedMS
$调试日志输出 = 0
$time_start = TIME()
WAIT {elapsed}
"#
                );
                let patched =
                    follow_screen(&blackout(&format!("{prefix}{body}")).unwrap()).unwrap();
                for fade in [3650, 4210, 5060] {
                    let (keys, total) = with_signals(&patched, fade, 31120);
                    let cover = if round == 0 { 31120 } else { 64288 };
                    let mut expected = Vec::new();
                    if mode != 0 {
                        let key = if mode == 4 { "R" } else { "L" };
                        expected.push((key.to_owned(), true, fade));
                        expected.push((key.to_owned(), false, elapsed + 29770));
                    }
                    expected.push(("X".into(), true, cover));
                    expected.push(("X".into(), false, cover + 50));
                    assert_eq!(
                        keys, expected,
                        "模式 {mode} 轮 {round} 已耗 {elapsed} 暗转 {fade}"
                    );
                    assert_eq!(total, cover + 50);
                }
            }
        }
    }
}

impl ecs_runtime::ScriptExternal for Pad {
    fn call(
        &mut self,
        module: &str,
        function: &str,
        args: &[ScriptValue],
        _: &ScriptLocation,
    ) -> Result<ScriptValue, AdapterError> {
        assert_eq!((module, function), ("frlg", "反查下一帧"));
        next(args, || Ok(()))
    }
}

fn run_offline(program: ecs_runtime::ScriptProgram) -> Vec<String> {
    let (mut pad, mut labels, mut external) = (Pad::default(), Pad::default(), Pad::default());
    let mut lines = Vec::new();
    let mut output = |_, message: &str, _: &ScriptLocation| {
        if !message.is_empty() {
            lines.push(message.to_owned());
        }
        Ok(())
    };
    let mut run = ScriptRuntime::new(
        "实测反查",
        program,
        ecs_runtime::MonotonicClock::default(),
        &mut pad,
        &mut labels,
    )
    .with_external(&mut external)
    .with_output(&mut output);
    loop {
        match run.poll(512).unwrap() {
            ScriptProgress::Runnable => {}
            ScriptProgress::Finished => break,
            _ => panic!("离线反查发生等待"),
        }
    }
    drop(run);
    assert!(pad.keys.is_empty());
    lines
}

// H13：直接使用本机已验包的两套入口、真实槽表、Seed 表、投票库和候选回调，
// 只在唤醒设备前换入已识别好的能力范围；两条路径都不允许进入按键或 OCR 环节。
#[test]
fn real_entries_vote_on_the_captured_frame_and_seed_index() {
    use crate::frlg::{Entry, RunOptions, compile_project, project_texts, sample_summary};
    let Some(root) = std::env::var_os("FRLG_SCRIPT_PACKAGE") else {
        return;
    };
    let root = std::path::Path::new(&root);
    if crate::frlg::script_corpus(root).unwrap().version != Some("0.0.3") {
        return;
    }
    for entry in [Entry::Formal, Entry::Timeline] {
        let mut texts =
            project_texts(root, entry, &sample_summary(), &RunOptions::default(), None).unwrap();
        let original = texts.main.clone();
        let probe = r#"
$游戏版本 = 1
$Seed模式 = 0
$Seed最大索引 = 取Seed最大索引($游戏版本)
$目标索引 = 2107
$目标消耗帧 = 25296
$NXSeed平台偏移MS = -750
$遭遇类型 = 2
$遭遇方法 = 101
$遭遇地点 = 83
$目标全国图鉴编号 = 47
$性别阈值 = 127
$识图性格 = 1
$识图性别 = 0
$野生遭遇初始等级 = 49
$反查算法 = 199
$调试日志输出 = 1
$进入TV = 1
$TV单次消耗帧 = 314
$投票忽略 = 投票设置配置(40,81,6,13,314,2,1,20,41,4,3)
CALL 投票重置
$槽检查 = 加载野生遇敌槽数据()
$有效Seed容差 = 20
$有效最小消耗帧 = 24296
$有效最大消耗帧 = 26296
$HP最小 = 29
$HP最大 = 31
$ATK最小 = 4
$ATK最大 = 5
$DEF最小 = 0
$DEF最大 = 1
$SPA最小 = 21
$SPA最大 = 22
$SPD最小 = 28
$SPD最大 = 29
$SPE最小 = 10
$SPE最大 = 11
$本次结果 = 执行反查扫描()
PRINT 实测| & $槽检查 & "|" & $本次结果 & "|" & $本轮候选命中计数 & "|" & $命中Seed & "|" & $命中SeedMS & "|" & $命中反查算法 & "|" & $命中消耗帧 & "|" & $命中Seed索引 & "|" & $命中野生PID尝试 & "|" & $当前候选绝对帧
PRINT 个体| & $命中HPIV & "|" & $命中ATKIV & "|" & $命中DEFIV & "|" & $命中SPAIV & "|" & $命中SPDIV & "|" & $命中SPEIV
RETURN
"#;
        for fixed in [false, true] {
            // 最小反例只取一个 Seed 的一帧；修复后覆盖实测的 41 × 2001 个候选位置。
            let (main, input) = if fixed {
                (prepare(&original, true).unwrap(), probe.to_owned())
            } else {
                (
                    original.clone(),
                    probe
                        .replace("2107", "2108")
                        .replace("容差 = 20", "容差 = 0")
                        .replace("24296", "25932")
                        .replace("26296", "25932"),
                )
            };
            assert_eq!(main.matches("# 唤醒设备").count(), 1);
            texts.main = main.replacen("# 唤醒设备", &input, 1);
            let (_, program) = compile_project(root, entry, &texts, fixed).unwrap();
            let lines = run_offline(program);
            eprintln!("{entry:?} 变换={fixed} {lines:?}");
            let expected = if fixed {
                "25932|2108|36|636"
            } else {
                "-1|0|0|-25297"
            };
            assert!(
                lines.contains(&format!("实测|1|1|1|BD96|66772|101|{expected}")),
                "{lines:?}"
            );
            assert!(lines.contains(&"个体|31|4|0|22|28|11".into()));
        }
        // H17：用实机数值替代读屏，保留包内的槽表、升级判断和投票。两种精度都不能把 2 票改为独立真值。
        let measured = r#"
$游戏版本 = 1
$Seed模式 = 8
$Seed最大索引 = 取Seed最大索引($游戏版本)
$目标索引 = 1966
$目标消耗帧 = 11985
$NXSeed平台偏移MS = -750
$遭遇类型 = 2
$遭遇方法 = 101
$遭遇地点 = 83
$目标全国图鉴编号 = 82
$性别阈值 = 255
$识图性格 = 24
$识图性别 = 2
$等级 = 49
$反查算法 = 199
$调试日志输出 = 1
$进入TV = 0
$投票忽略 = 投票设置配置(40,81,6,13,314,2,1,20,41,4,3)
CALL 投票重置
$槽检查 = 加载野生遇敌槽数据()
$Seed容差 = 20
$最小消耗帧 = 11885
$最大消耗帧 = 12085
$HP最小 = 25
$HP最大 = 26
$ATK最小 = 21
$ATK最大 = 22
$DEF最小 = 2
$DEF最大 = 3
$SPA最小 = 22
$SPA最大 = 23
$SPD最小 = 16
$SPD最大 = 17
$SPE最小 = 12
$SPE最大 = 13
$本次结果 = 执行识图反查直到候选唯一()
PRINT 双解| & $槽检查 & "|" & $本次结果 & "|" & $本轮候选命中计数 & "|" & $命中Seed & "|" & $命中消耗帧 & "|" & $本轮糖果次数 & "|" & $本轮真值解
RETURN
"#;
        let mut source = prepare(&original, true).unwrap();
        for header in [
            "FUNC 读取并输出识图结果(): INT\n",
            "FUNC 准备反查并重读非目标闪光(): INT\n",
        ] {
            let body = function(&source, header).unwrap();
            source = source.replacen(body, &format!("{header}    RETURN 1"), 1);
        }
        let exact = measured
            .replace("$HP最大 = 26", "$HP最大 = 25")
            .replace("$ATK最小 = 21", "$ATK最小 = 22")
            .replace("$DEF最小 = 2", "$DEF最小 = 3")
            .replace("$SPA最大 = 23", "$SPA最大 = 22")
            .replace("$SPD最大 = 17", "$SPD最大 = 16")
            .replace("$SPE最大 = 13", "$SPE最大 = 12");
        for input in [measured, exact.as_str()] {
            texts.main = source.replacen("# 唤醒设备", input, 1);
            let (_, program) = compile_project(root, entry, &texts, true).unwrap();
            let lines = run_offline(program);
            assert!(
                lines.contains(&"双解|1|1|2|9304|12010|0|0".to_owned()),
                "{lines:?}"
            );
        }
    }
}

fn array<const N: usize>(values: [i32; N]) -> ScriptValue {
    ScriptValue::Array(values.map(ScriptValue::Int).to_vec())
}

fn grass() -> ScriptValue {
    let area = frlg_rng::data::encounter("Cerulean Cave 1F", "Grass", "fr_nx2").unwrap();
    ScriptValue::Array(
        area.slots
            .iter()
            .map(|slot| {
                ScriptValue::Int(
                    i32::from(slot.species)
                        + (i32::from(slot.min_level) << 9)
                        + (i32::from(slot.max_level) << 16),
                )
            })
            .collect(),
    )
}

// H13：非法范围、空区间和失去执行权不能伪装成正常的查空。
#[test]
fn invalid_scan_arguments_and_lost_lease_do_not_produce_frames() {
    use ScriptValue::{Array, Int};
    let args = [
        array([1, 0, -750, 2087, 2127, 24296, 26296]),
        array([199, 101, 5, 2, 255, 200, 1, 101, 58]),
        array([1, 2, 2, 3, 12, 13, 4, 5, 27, 27, 24, 25]),
        grass(),
        array([-1, -1, -1]),
    ];
    assert_eq!(
        next(&args, || Ok(())).unwrap(),
        array([2111, 25932, 101, 66839, 2, 8, 2, 3, 13, 4, 27, 24])
    );
    for (group, index, bad) in [
        (0, 0, 3),
        (0, 1, 10),
        (0, 3, -1),
        (0, 4, 2311),
        (0, 5, -1),
        (0, 6, 0),
        (1, 0, 3),
        (1, 2, 25),
        (1, 3, 3),
        (1, 4, 256),
        (1, 5, 0),
        (1, 7, 100),
        (4, 0, 2100),
    ] {
        let mut invalid = args.clone();
        let Array(values) = &mut invalid[group] else {
            panic!()
        };
        values[index] = Int(bad);
        assert_eq!(
            next(&invalid, || Ok(())).unwrap_err().code,
            "FRLG_SCAN_ARGUMENTS"
        );
    }
    for i in 0..6 {
        for (min, max) in [(-1, 31), (0, 32), (31, 0)] {
            let mut invalid = args.clone();
            let Array(values) = &mut invalid[2] else {
                panic!()
            };
            values[i * 2] = Int(min);
            values[i * 2 + 1] = Int(max);
            assert_eq!(
                next(&invalid, || Ok(())).unwrap_err().code,
                "FRLG_SCAN_ARGUMENTS"
            );
        }
    }
    let mut calls = 0;
    let error = next(&args, || {
        calls += 1;
        if calls == 4 {
            return Err(AdapterError {
                code: "STOP".into(),
                message: "已停止".into(),
            });
        }
        Ok(())
    })
    .unwrap_err();
    assert_eq!((error.code.as_str(), calls), ("STOP", 4));
}

// H13：三兽取低 8 位，能力页反算出的下限可大于游戏截断后的上限。
// 这种交集为空应交还原有的复核流程，其他畸形范围仍须拒绝。
#[test]
fn roamer_clamped_ranges_are_empty_searches() {
    for species in 243..=245 {
        for stat in 1..6 {
            let mut limits = [0, 31, 0, 7, 0, 0, 0, 0, 0, 0, 0, 0];
            for lower in [limits[stat * 2 + 1] + 1, 31] {
                limits[stat * 2] = lower;
                let args = [
                    array([1, 0, -750, 2107, 2107, 25296, 25296]),
                    array([1, species, 1, 2, 255, 0, 0, 0, -1]),
                    array(limits),
                    array([0; 12]),
                    array([-1, -1, -1]),
                ];
                assert_eq!(next(&args, || Ok(())).unwrap(), array([-1]));
            }
        }
    }
}

// H13：BD96/25932 和 25934 性格、IV、PID 相同，后一帧为豪力。仅保留前者。
#[test]
fn actual_parasect_candidate_in_tv_window() {
    let mut args = [
        array([1, 0, -750, 2087, 2127, 24296, 26296]),
        array([199, 47, 1, 0, 127, 200, 1, 101, 49]),
        array([29, 31, 4, 5, 0, 1, 21, 22, 28, 29, 10, 11]),
        grass(),
        array([-1, -1, -1]),
    ];
    assert_eq!(
        next(&args, || Ok(())).unwrap(),
        array([2108, 25932, 101, 66772, 0, 36, 31, 4, 0, 22, 28, 11])
    );
    args[4] = array([2108, 25932, 101]);
    assert_eq!(next(&args, || Ok(())).unwrap(), array([-1]));
}

// H17：同种同性格且六项完全相同的候选，等级变化也不能区分。
// 候选仍按多解处理，不得将路径估计标为独立真值；任一维不同仍应允许吃糖。
#[test]
fn candy_only_when_stats_can_disambiguate() {
    let input = r#"
FUNC 尝试收束候选(): INT
    RETURN 0
ENDFUNC
FUNC 输出最佳命中结果
    $已输出 += 1
ENDFUNC
FUNC 执行识图反查直到候选唯一(): INT
    FOR
        $候选收束成功 = 尝试收束候选()
        A 50
        RETURN 1
    NEXT
    RETURN 0
ENDFUNC
$已输出 = 0
$本轮真值解 = 0
$调试日志输出 = 0
$结果 = 执行识图反查直到候选唯一()
IF $本轮真值解 != 0 or $已输出 != $预期输出
    B 50
ENDIF
"#;
    for same in [1, 0] {
        for count in [2, 3, 30] {
            let prefix = format!(
                "$候选全部同IV = {same}\n$本轮候选命中计数 = {count}\n$预期输出 = {same}\n"
            );
            let patched = skip_redundant_candy(&format!("{prefix}{input}")).unwrap();
            let (keys, _) = playback(&patched);
            if same == 1 {
                assert!(keys.is_empty(), "{keys:?}");
            } else {
                assert_eq!(keys, [("A".into(), true, 0), ("A".into(), false, 50)]);
            }
        }
    }
}
