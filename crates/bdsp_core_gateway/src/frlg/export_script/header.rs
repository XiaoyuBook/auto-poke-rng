//! 复现脚本头部的方案和结果说明。
use super::RoundKeys;
use frlg_rng::data;

pub(super) fn header(round: &RoundKeys, run: &str) -> Vec<String> {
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
        _ if round.retried => "上一次作废时的画面",
        0 => "点「开始」时的画面",
        1 => "测量轮结束时的地图",
        _ if round.from_info => "上一轮结束时的信息页",
        _ => "上一轮结束时的能力页",
    };
    let mut lines = vec![
        "火红叶绿复现脚本，由程序导出。只重放按键，不看画面，也不作判断。".into(),
        format!("运行 {run}，{name}"),
        format!("目标：{}", target.join("，")),
    ];
    // #104：记录里的标记在运行时取自路线表，旧记录没有这一项。
    if plan["unverified"] == true {
        lines.push("该目标未经实机验证".into());
    }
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
            // #86：连续校准里能力没读出来的一轮也有结果，六项为空。
            if result["stats"].is_null() {
                "没读出来".to_owned()
            } else {
                result["stats"].to_string()
            }
        ));
        let hits = result["candidates"]
            .as_array()
            .map_or(&[][..], Vec::as_slice);
        if result["stats"].is_null() {
            lines.push("反查：没有进行".into());
        } else if hits.is_empty() {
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
    match failed.count() {
        0 => {}
        n => lines.push(format!("另有 {n} 次按键写入失败，未收入。")),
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
