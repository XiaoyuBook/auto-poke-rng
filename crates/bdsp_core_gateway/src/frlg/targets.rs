//! 选目标时就要知道的两件事：能不能自动运行，以及开跑前准备什么。

use frlg_automation::{
    builtin_images::is_supported_species,
    flow::Route,
    project::{PlanSummary, RunOptions, run_support},
};
use frlg_rng::{
    data,
    planner::{PlanRequest, SUPPORTED_GAMES, route_support, static_categories, static_targets},
};
use serde::{Deserialize, Serialize};
use serde_json::{Value, json};

use crate::GatewayError;

#[derive(Deserialize)]
#[serde(deny_unknown_fields)]
pub(super) struct TargetsCommand {
    game: String,
}

/// 类别和地点相同、结论也相同的一组目标。
#[derive(Serialize)]
struct Group {
    category: String,
    /// 英文地点名，定点为空。
    location: String,
    pokemon: Vec<String>,
    /// 开跑前的准备事项，取自路线表。不能运行时为空。
    needs: Vec<String>,
    /// 不能自动运行的原因，`None` 表示可以运行。
    reason: Option<String>,
    /// 能运行，但没有在实机上验证过，取自 [`Route::unverified`]。为假时不写这一项，与资格检查相同。
    #[serde(skip_serializing_if = "std::ops::Not::not")]
    unverified: bool,
    /// 能不能搜索方案。不能搜的一定不能运行，`reason` 是搜索会给出的原因。
    searchable: bool,
}

/// 列出 `game` 的全部目标，与 `frlg.options` 的 `statics`、`wild` 相同。不认识的游戏键返回 `INVALID_PAYLOAD`。
pub(super) fn list(command: &TargetsCommand) -> Result<Value, GatewayError> {
    let game = command.game.as_str();
    if !SUPPORTED_GAMES.contains(&game) {
        return Err(GatewayError::coded(
            "INVALID_PAYLOAD",
            format!("不支持的游戏 {game}"),
        ));
    }
    let version = if game.starts_with("lg") { "lg" } else { "fr" };
    let mut groups: Vec<Group> = Vec::new();
    let mut add = |method: &str, category: &str, location: &str, pokemon: String| {
        let refused = unsearchable(game, method, category, location, &pokemon);
        let searchable = refused.is_none();
        let verdict = refused.map_or_else(
            || judge(game, method, category, location, &pokemon),
            Err,
        );
        let (needs, unverified, reason) = match verdict {
            Ok((needs, unverified)) => (needs, unverified, None),
            Err(reason) => (Vec::new(), false, Some(reason)),
        };
        if let Some(last) = groups.last_mut()
            && (last.category.as_str(), last.location.as_str()) == (category, location)
            && (&last.needs, &last.reason) == (&needs, &reason)
            && (last.searchable, last.unverified) == (searchable, unverified)
        {
            last.pokemon.push(pokemon);
            return;
        }
        groups.push(Group {
            category: category.into(),
            location: location.into(),
            pokemon: vec![pokemon],
            needs,
            reason,
            unverified,
            searchable,
        });
    };
    for category in static_categories() {
        for pokemon in static_targets(version, category) {
            add("Static 1", category, "", pokemon.to_string());
        }
    }
    for (location, category) in data::encounter_keys(version) {
        for species in data::encounter_species(&location, &category, version) {
            let pokemon = data::species_name(species);
            add("All Wild Methods", &category, &location, pokemon);
        }
    }
    Ok(json!(groups))
}

/// 这个目标搜不了方案的原因，能搜时为 `None`，例如日版只支持御三家。
///
/// R.3：用搜索自己的校验。目标以外的条件取一组合法的，异色条件是游走宝可梦必需的。
fn unsearchable(
    game: &str,
    method: &str,
    category: &str,
    location: &str,
    pokemon: &str,
) -> Option<String> {
    let request = PlanRequest {
        game: game.into(),
        method: method.into(),
        category: category.into(),
        location: location.into(),
        pokemon: pokemon.into(),
        shiny: "Star/Square".into(),
        ..PlanRequest::default()
    };
    request.validate().err().map(|error| error.to_string())
}

/// 一个目标能否运行，可以时返回准备事项和是否未经实机验证。
///
/// R.3：依次调用资格检查用的同几个判定，不另写条件。与 Seed、帧数和存档设置有关的检查要等有了方案，
/// 由 `frlg.eligibility` 回答。
fn judge(
    game: &str,
    method: &str,
    category: &str,
    location: &str,
    pokemon: &str,
) -> Result<(Vec<String>, bool), String> {
    let species = data::species_id(pokemon)?;
    let support = route_support(method, category, location, Some(game), Some(pokemon));
    let summary = PlanSummary {
        game: game.into(),
        method: method.into(),
        category: category.into(),
        location: location.into(),
        species_id: u16::try_from(species).map_err(|_| "图鉴编号超出范围".to_owned())?,
        seed: String::new(),
        advances: 0,
        seed_mode: 0,
        can_start: support.can_start,
        route_summary: support.summary.into(),
    };
    if let Some(reason) = run_support(&summary).reason {
        return Err(reason);
    }
    is_supported_species(summary.species_id)?;
    let route = Route::find(&summary, &RunOptions::default())?;
    let needs = route.needs.iter().map(|need| need.describe());
    Ok((needs.collect(), route.unverified))
}
