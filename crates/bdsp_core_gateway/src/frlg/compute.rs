//! FRLG-01：已核对的 0.0.3 入口把计时、内置表和个体反查交给 Rust。扩窗和投票使用本轮配置。
use ecs_runtime::{AdapterError, ScriptValue};
use frlg_automation::scan::{self, Encounter, Observation, Position};
use frlg_rng::{EncounterSlot, pokemon::EncounterType};

pub(super) const CAPABILITIES: &[&str] = &["@builtin.OCR", "frlg.反查下一帧", "frlg.等待开场"];

// AUT.5：所有切点限定在唯一的顶层函数内；母本变动时不能给另一个流程局部套用。
fn function<'a>(main: &'a str, header: &str) -> Result<&'a str, String> {
    let mut starts = main.match_indices(header);
    let (Some((start, _)), None) = (starts.next(), starts.next()) else {
        return Err(format!("运行入口缺少唯一的 {header}"));
    };
    let (body, _) = main[start..]
        .split_once("\nENDFUNC")
        .ok_or_else(|| format!("{header} 缺少结束行"))?;
    Ok(body)
}

// H12：NX2 的 R 须赶在星光动画前的暗转按下。提前量全部补入保持段，
// 松开、最小可执行 Seed 和时间轴截止点都以同一组毫秒值计算。
fn blackout(main: &str) -> Result<String, String> {
    let startup = function(main, "FUNC 执行RNG启动与目标获取(): INT\n")?;
    const TIMING: &str = "    $SeedBlackout肩键保持MS = 25820 + $NXSeed平台偏移MS\n    $SeedBlackout最短MS = 4700 + $SeedBlackout肩键保持MS\n";
    const WAIT: &str = "        WAIT 4700\n";
    if startup.matches(TIMING).count() != 1 || startup.matches(WAIT).count() != 1 {
        return Err("Blackout 肩键时序与已验证入口不符".into());
    }
    let timing = r#"    $SeedBlackoutR提前MS = 0
    IF ($Seed模式 == 4 or $Seed模式 == 6 or $Seed模式 == 8) and $NXSeed平台偏移MS < 0
        $SeedBlackoutR提前MS = 1000
    ENDIF
    $SeedBlackout起始等待MS = 4700 - $SeedBlackoutR提前MS
    $SeedBlackout肩键保持MS = 25820 + $NXSeed平台偏移MS + $SeedBlackoutR提前MS
    $SeedBlackout最短MS = $SeedBlackout起始等待MS + $SeedBlackout肩键保持MS
"#;
    let new = startup
        .replace(TIMING, timing)
        .replace(WAIT, "        WAIT $SeedBlackout起始等待MS\n");
    Ok(main.replacen(startup, &new, 1))
}

// H12 / H15：已核对的英文火红路线才用画面授时。两版入口在归还控制后仍各按自己的
// 相对等待或绝对时间轴收尾。正式轮只移动肩键按下时刻，测量轮才能缩短标题等待。
fn follow_screen(main: &str) -> Result<String, String> {
    const HEADER: &str = "FUNC 执行RNG启动与目标获取(): INT\n";
    let start = function(main, HEADER)?;
    const DOWN: &str = "        WAIT $SeedBlackout起始等待MS\n";
    const HOLD: &str = "        WAIT $SeedBlackout肩键保持MS\n";
    const FORMAL: &str = "        WAIT $SeedMS_Blackout\n    ELSE\n        WAIT $SeedMS\n    ENDIF\n    $time_OP = TIME()";
    const TIMELINE: &str = "        $Seed时间轴结果 = 执行时间轴等待到($time_start, $SeedMS)\n    ELSE\n        $Seed时间轴结果 = 执行时间轴等待到($time_start, $SeedMS)\n    ENDIF\n    $time_OP = TIME()";
    if start.matches(DOWN).count() != 1
        || start.matches(HOLD).count() != 1
        || start.matches(FORMAL).count() + start.matches(TIMELINE).count() != 1
    {
        return Err("开场按键或计时尾段与已验证入口不符".into());
    }
    let mut result = start
        .replace(
            HEADER,
            r#"EXTERN FUNC 等待开场($信号: INT, $预算: INT): INT FROM "frlg"
FUNC 执行RNG启动与目标获取(): INT
    $开场按下MS = -1
    $开场松开MS = -1
    $开场版权 = 0
    $开场节省MS = 0
"#,
        )
        .replace(
            DOWN,
            r#"        $开场原点 = TIME()
        $开场版权 = 等待开场(1, $SeedBlackout起始等待MS - 16)
        $开场余量 = $SeedBlackout起始等待MS - (TIME() - $开场原点)
        IF $开场版权 == 0 and $开场余量 > 0
            WAIT $开场余量
        ENDIF
"#,
        )
        .replace(
            HOLD,
            r#"        $开场按下MS = TIME() - $开场原点
        $开场保持MS = $SeedBlackout最短MS - $开场按下MS
        IF $开场保持MS > 0
            WAIT $开场保持MS
        ENDIF
"#,
        );
    let (anchor, tail) = if start.contains(FORMAL) {
        (
            FORMAL,
            r#"        $开场松开MS = TIME() - $开场原点
        $开场尾段 = $SeedMS_Blackout
    ELSE
        $开场尾段 = $SeedMS
    ENDIF"#,
        )
    } else {
        (
            TIMELINE,
            r#"        $开场松开MS = TIME() - $开场原点
    ENDIF
    $开场尾段 = $SeedMS - (TIME() - $time_start)"#,
        )
    };
    let wait = if anchor == FORMAL {
        "    IF $开场尾段 > 0\n        WAIT $开场尾段\n    ENDIF"
    } else {
        "    $Seed时间轴结果 = 执行时间轴等待到($time_start, $SeedMS - $开场节省MS)"
    };
    let replacement = format!(
        r#"{tail}
    IF $循环计数 == 0 and $开场尾段 > 100
        $标题等待起点 = TIME()
        $标题已到 = 等待开场(2, $开场尾段 - 100)
        $开场尾段 -= TIME() - $标题等待起点
        IF $标题已到 == 1 and $开场尾段 > 0
            $开场节省MS = $开场尾段
            $第0轮Seed等待请求 -= $开场节省MS
            $开场尾段 = 0
        ENDIF
    ENDIF
{wait}
    $time_OP = TIME()"#
    );
    result = result.replace(anchor, &replacement);
    if anchor == TIMELINE {
        result = result
            .replace(
                "$Seed时间轴截止 = $time_start + $SeedMS",
                "$Seed时间轴截止 = $time_start + $SeedMS - $开场节省MS",
            )
            .replace(
                "$Seed时间轴超时 = $Seed时间轴实际 - $SeedMS",
                "$Seed时间轴超时 = $Seed时间轴实际 - ($SeedMS - $开场节省MS)",
            )
            .replace(
                "PRINT Seed绝对时间轴: 请求 & $SeedMS &",
                "PRINT Seed绝对时间轴: 请求 & ($SeedMS - $开场节省MS) &",
            );
    }
    // 诊断在计时动作结束后发布，避免串口发键或定时等待被日志写盘拖慢。
    result = result.replace(
        "    CALL 清空获取结果\n",
        r#"    CALL 清空获取结果
    IF $调试日志输出 == 1
        PRINT "开场校时: 模式 " & $Seed模式 & "  暗转 " & $开场版权 & "  肩键按下 " & $开场按下MS & " ms  松开 " & $开场松开MS & " ms  标题节省 " & $开场节省MS & " ms"
    ENDIF
"#);
    Ok(main.replacen(start, &result, 1))
}

// H20：电视淡入时发 B 会被吞，随后 X 仍留在节目列表。两个入口都用原等待
// 覆盖可操作信号，已花掉的识图时间从相对等待或时间轴中扣掉，回地图后才允许 X。
fn television(main: &str) -> Result<String, String> {
    let body = function(main, "FUNC 执行TV等待流程\n")?;
    const RELATIVE: &str = "    WAIT $TV等待MS\n";
    const ABSOLUTE: &str = "    $Seed时间轴开始 = TIME()\n    $Seed时间轴结果 = 执行时间轴等待到($Seed时间轴开始, $TV等待MS)\n";
    const EXIT: &str = "        $time_TV等待结束 = TIME()\n    ENDIF\n    B\n    1500\n";
    if body.matches(EXIT).count() != 1
        || body.matches(RELATIVE).count() + body.matches(ABSOLUTE).count() != 1
    {
        return Err("电视等待和退出与已核对的入口不符".into());
    }
    let patched = body
        .replace(
            RELATIVE,
            r#"    $电视原点 = TIME()
    $电视已到 = 等待开场(3, 4000)
    $电视剩余 = $TV等待MS - (TIME() - $电视原点)
    IF $电视剩余 > 0
        WAIT $电视剩余
    ENDIF
"#,
        )
        .replace(
            ABSOLUTE,
            r#"    $Seed时间轴开始 = TIME()
    $电视已到 = 等待开场(3, 4000)
    $Seed时间轴结果 = 执行时间轴等待到($Seed时间轴开始, $TV等待MS)
"#,
        )
        .replace(
            EXIT,
            r#"        $time_TV等待结束 = TIME()
        $第0轮TV等待请求 = $time_TV等待结束 - $time_TV等待开始
    ENDIF
    B
    $退电视原点 = TIME()
    $退电视已到 = 等待开场(4, 4000)
    $退电视剩余 = 1500 - (TIME() - $退电视原点)
    IF $退电视剩余 > 0
        WAIT $退电视剩余
    ENDIF
"#,
        );
    Ok(main.replacen(body, &patched, 1))
}

// H13 / SPEC-30：FOR 计数器只属于当前调用帧。反查把位置和个体显式交给原投票回调，
// 同帧多方法及同 PID 多起点都要按原顺序投票。扩窗、吃糖后每次从空游标独立扫描。
pub(super) fn prepare(main: &str, native: bool) -> Result<String, String> {
    let mut main = blackout(main)?;
    if native {
        main = television(&follow_screen(&main)?)?;
    }
    const HEADER: &str = "FUNC 执行反查扫描(): INT\n";
    const START: &str = "    FOR $种子索引 = $扫描起始索引 TO $扫描结束索引\n";
    const END: &str = "    IF $找到候选Seed == 0\n";
    let scan = function(&main, HEADER)?;
    if scan.matches(START).count() != 1 || scan.matches(END).count() != 1 {
        return Err("反查循环与已验证的入口不符".into());
    }
    let (before, body) = scan.split_once(START).ok_or("缺少反查入口")?;
    let (_, after) = body.split_once(END).ok_or("反查循环顺序错误")?;
    let before = before.replace(HEADER, r#"EXTERN FUNC 反查下一帧($窗口: INT[], $观测: INT[], $范围: INT[], $槽表: INT[], $游标: INT[]): INT[] FROM "frlg"
FUNC 执行反查扫描(): INT
    $反查开始MS = TIME()
    $候选全部同IV = 1
"#);
    let updated = format!(
        r#"{before}    $反查窗口 = [$游戏版本,$Seed模式,$NXSeed平台偏移MS,$扫描起始索引,$扫描结束索引,$有效最小消耗帧,$有效最大消耗帧]
    $反查观测 = [$反查算法,$目标全国图鉴编号,$识图性格,$识图性别,$性别阈值,$野生PID尝试上限,$野生槽验证启用,$遭遇方法,$野生遭遇初始等级]
    $反查范围 = [$HP最小,$HP最大,$ATK最小,$ATK最大,$DEF最小,$DEF最大,$SPA最小,$SPA最大,$SPD最小,$SPD最大,$SPE最小,$SPE最大]
    $反查游标 = [-1,-1,-1]
    FOR
        $反查帧信息 = 反查下一帧($反查窗口, $反查观测, $反查范围, $当前野生槽打包表, $反查游标)
        IF $反查帧信息[0] == -2
            BREAK
        ENDIF
        $找到候选Seed = 1
        IF $反查帧信息[0] == -1
            BREAK
        ENDIF
        $种子索引 = $反查帧信息[0]
        $当前消耗帧 = $反查帧信息[1]
        $当前反查算法 = $反查帧信息[2]
        $反查游标 = [$种子索引,$当前消耗帧,$当前反查算法]
        $当前Seed = 取SeedHEX($游戏版本, $种子索引, $Seed模式)
        $当前MS = $反查帧信息[3]
        $差索引 = $种子索引 - $目标索引
        $个体性格 = $识图性格
        $个体性别 = $反查帧信息[4]
        $野生锁定性格 = -1
        IF $当前反查算法 >= 101
            $野生锁定性格 = $个体性格
        ENDIF
        $野生PID尝试 = $反查帧信息[5]
        $个体HPIV = $反查帧信息[6]
        $个体ATKIV = $反查帧信息[7]
        $个体DEFIV = $反查帧信息[8]
        $个体SPAIV = $反查帧信息[9]
        $个体SPDIV = $反查帧信息[10]
        $个体SPEIV = $反查帧信息[11]
        IF $本轮候选命中计数 > 0 and ($个体HPIV != $命中HPIV or $个体ATKIV != $命中ATKIV or $个体DEFIV != $命中DEFIV or $个体SPAIV != $命中SPAIV or $个体SPDIV != $命中SPDIV or $个体SPEIV != $命中SPEIV)
            $候选全部同IV = 0
        ENDIF
        $匹配 = 1
        CALL 处理匹配候选
    NEXT

    IF $调试日志输出 == 1
        $反查耗时MS = TIME() - $反查开始MS
        PRINT 原生反查: Seed索引 & $扫描起始索引 & "-" & $扫描结束索引 & "，耗时 " & $反查耗时MS & " ms"
    ENDIF
{END}{after}"#
    );
    let main = main.replacen(scan, &updated, 1);
    const COUNTER: &str = "\n$本轮候选命中计数 = 0\n";
    if main.matches(COUNTER).count() != 1 {
        return Err("反查候选计数器没有唯一的入口声明".into());
    }
    let main = main.replacen(COUNTER, "\n$候选全部同IV = 0\n$本轮候选命中计数 = 0\n", 1);
    if native {
        skip_redundant_candy(&main)
    } else {
        Ok(main)
    }
}

fn invalid() -> AdapterError {
    AdapterError {
        code: "FRLG_SCAN_ARGUMENTS".into(),
        message: "反查的 Seed、帧区间、方法或个体范围无效".into(),
    }
}

fn ints<const N: usize>(arg: &ScriptValue) -> Result<[i32; N], AdapterError> {
    let ScriptValue::Array(values) = arg else {
        return Err(invalid());
    };
    if values.len() != N {
        return Err(invalid());
    }
    let mut out = [0; N];
    for (dst, value) in out.iter_mut().zip(values) {
        let ScriptValue::Int(n) = value else {
            return Err(invalid());
        };
        *dst = *n;
    }
    Ok(out)
}

fn kind(method: i32) -> Result<EncounterType, AdapterError> {
    match method {
        101 => Ok(EncounterType::Grass),
        102 => Ok(EncounterType::Surfing),
        103 => Ok(EncounterType::RockSmash),
        201 => Ok(EncounterType::OldRod),
        202 => Ok(EncounterType::GoodRod),
        203 => Ok(EncounterType::SuperRod),
        _ => Err(invalid()),
    }
}

// FRLG-01：入口负责选取本轮地点。普通草丛、狩猎区及复核流程可能使用不同的槽表，
// 此处只解码本次传来的物种与等级。投票仍用原版的行号、帧号和方法编号。
pub(super) fn next(
    args: &[ScriptValue],
    mut check: impl FnMut() -> Result<(), AdapterError>,
) -> Result<ScriptValue, AdapterError> {
    use ScriptValue::{Array, Int};
    let [window, observed, limits, packed, cursor] = args else {
        return Err(invalid());
    };
    let [game, mode, offset, first, last, start, end] = ints(window)?;
    let [
        method,
        species,
        nature,
        gender,
        ratio,
        attempts,
        enabled,
        area,
        level,
    ] = ints(observed)?;
    let limits = ints::<12>(limits)?;
    let packed = ints::<12>(packed)?;
    let game = match (game, offset) {
        (1, 0) => "fr_nx",
        (1, -750) => "fr_nx2",
        (2, 0) => "lg_nx",
        (2, -750) => "lg_nx2",
        _ => return Err(invalid()),
    };
    if !(0..=9).contains(&mode)
        || first < 0
        || last < first
        || start < 0
        || end < start
        || !matches!(method, 1 | 2 | 4 | 101 | 102 | 104 | 199)
        || !(1..=386).contains(&species)
        || !(0..25).contains(&nature)
        || !(-1..=2).contains(&gender)
        || !(0..=255).contains(&ratio)
        || (method >= 101 && attempts <= 0)
        || !(0..=1).contains(&enabled)
        || limits.iter().any(|iv| !(0..=31).contains(iv))
    {
        return Err(invalid());
    }
    // H13：游走三兽只保留低八位。脚本先按能力求下限，再截断上限。
    // 只接受由该截断造成的空交集，普通反向区间仍是参数错误。
    let mut empty = false;
    for (pair, cap) in limits.chunks_exact(2).zip([31, 7, 0, 0, 0, 0]) {
        if pair[0] > pair[1] {
            if !matches!(species, 243..=245) || pair[1] != cap {
                return Err(invalid());
            }
            empty = true;
        }
    }
    let after = match ints(cursor)? {
        [-1, -1, -1] => None,
        [row, advances, id]
            if (first..=last).contains(&row)
                && (start..=end).contains(&advances)
                && (id == method && method != 199
                    || method == 199 && matches!(id, 101 | 102 | 104)) =>
        {
            Some(Position {
                row: row as usize,
                advances: advances as u32,
                method: id as u8,
            })
        }
        _ => return Err(invalid()),
    };
    check()?;
    let seeds = scan::seed_rows(game, mode as u8).ok_or_else(invalid)?;
    // -2 表示没有可用种子，-1 表示有种子但没有更多候选。两者的扩窗诊断不同。
    if seeds.is_empty() {
        return Ok(Array(vec![Int(-2)]));
    }
    if last as usize >= seeds.len() {
        return Err(invalid());
    }
    if empty {
        return Ok(Array(vec![Int(-1)]));
    }
    let slots = packed.map(|value| EncounterSlot {
        species: (value & 511) as u16,
        min_level: ((value >> 9) & 127) as u8,
        max_level: ((value >> 16) & 127) as u8,
        form: 0,
        gender_ratio: ratio as u8,
    });
    let encounter = if enabled == 1 && method >= 101 {
        Some(Encounter {
            kind: kind(area)?,
            slots: &slots,
            level,
        })
    } else {
        None
    };
    let request = Observation {
        method: method as u8,
        species: species as u16,
        nature: nature as u8,
        gender: u8::try_from(gender).ok(),
        gender_ratio: ratio as u8,
        pid_limit: attempts.max(0) as u32,
        min: std::array::from_fn(|i| limits[i * 2] as u8),
        max: std::array::from_fn(|i| limits[i * 2 + 1] as u8),
        encounter,
    };
    let Some(hit) = request.next(
        &seeds,
        first as usize..=last as usize,
        start as u32..=end as u32,
        after,
        check,
    )?
    else {
        return Ok(Array(vec![Int(-1)]));
    };
    let pos = hit.position;
    let mut values = vec![
        Int(pos.row as i32),
        Int(pos.advances as i32),
        Int(i32::from(pos.method)),
        Int(seeds[pos.row].ms),
        Int(i32::from(hit.gender)),
        Int(hit.attempts as i32),
    ];
    values.extend(hit.ivs.map(|iv| Int(i32::from(iv))));
    Ok(Array(values))
}

// H17：同一物种和性格的六项 IV 全同，升级只会得到完全相同的能力。
// 保留所有候选和原有投票，不能把多解标为独立真值。
fn skip_redundant_candy(main: &str) -> Result<String, String> {
    let body = function(main, "FUNC 执行识图反查直到候选唯一(): INT\n")?;
    const ANCHOR: &str = "        $候选收束成功 = 尝试收束候选()\n";
    if body.matches(ANCHOR).count() != 1 {
        return Err("候选细分缺少唯一的收束判断".into());
    }
    let replacement = r#"        IF $本轮候选命中计数 > 1 and $候选全部同IV == 1
            IF $调试日志输出 == 1
                PRINT 停糖原因: & $本轮候选命中计数 & " 个候选六项 IV 相同，升级无法区分，保留全部候选投票"
            ENDIF
            CALL 输出最佳命中结果
            RETURN 1
        ENDIF
"#;
    let updated = body.replacen(ANCHOR, &format!("{replacement}{ANCHOR}"), 1);
    Ok(main.replacen(body, &updated, 1))
}

#[cfg(test)]
mod tests;
