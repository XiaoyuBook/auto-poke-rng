//! Issue #45：叶绿与火红的差异，以及选错版本时的拒绝。各批叶绿行的按键、时刻和反查由各批用例核对。
use super::case;
use crate::device;
use frlg_automation::{
    flow::{Need, ROUTES, Route, Target},
    grass::Plan,
    project::{PlanSummary, RunOptions},
};
use frlg_rng::data;

const FIRE: &str = "fr_nx2";
const LEAF: &str = "lg_nx2";

/// 同一批、同一目标的标识，不含版本。
fn place(route: &Route) -> (&'static str, &'static str, u16) {
    let (category, location) = route.target.place();
    let species = match route.target {
        Target::Wild { .. } => 0,
        Target::Static { species, .. } => species,
    };
    (category, location.unwrap_or_default(), species)
}

fn rows(game: &str) -> Vec<&'static Route> {
    ROUTES.iter().filter(|route| route.game == game).collect()
}

fn gift(game: &str, species: u16) -> PlanSummary {
    PlanSummary {
        game: game.into(),
        method: "Static 1".into(),
        category: "GameCorner".into(),
        location: String::new(),
        species_id: species,
        ..device::summary(&case("single"))
    }
}

// 两个版本的目标只差飞天螳螂和凯罗斯。其余各行的按键设置相同，叶绿不能借用火红的实测站位。
#[test]
fn the_versions_differ_only_where_the_games_do() {
    let (fire, leaf) = (rows(FIRE), rows(LEAF));
    // 另一半是 Switch 1 的行，见 `switch_1`。
    assert_eq!(2 * (fire.len() + leaf.len()), ROUTES.len());
    assert_eq!((fire.len(), leaf.len()), (301, 301));
    let only = |own: &[&Route], other: &[&Route]| -> Vec<u16> {
        let own = own.iter().map(|route| place(route));
        own.filter(|key| other.iter().all(|route| place(route) != *key))
            .map(|key| key.2)
            .collect()
    };
    assert_eq!(only(&fire, &leaf), [123]);
    assert_eq!(only(&leaf, &fire), [127]);
    for route in leaf {
        let key = place(route);
        let standing = |need: &&Need| matches!(need, Need::Standing(_));
        assert!(!route.needs.iter().any(|need| standing(&need)), "{key:?}");
        let Some(twin) = fire.iter().find(|other| place(other) == key) else {
            continue;
        };
        assert_eq!(route.trigger, twin.trigger, "{key:?}");
        assert_eq!(route.kind, twin.kind, "{key:?}");
        assert_eq!(route.tv, twin.tv, "{key:?}");
        assert_eq!(route.offset, twin.offset, "{key:?}");
        assert_eq!(route.party, twin.party, "{key:?}");
        // 游戏厅的代币数不同，其余准备项除站位外相同。
        if key.0 != "GameCorner" {
            let common: Vec<_> = twin.needs.iter().filter(|need| !standing(need)).collect();
            assert_eq!(route.needs.iter().collect::<Vec<_>>(), common, "{key:?}");
        }
    }
}

// #104：内置的 HOME 游戏名和标题标志只有火红的，叶绿不核对版本，也不拿火红的代替。
// 每一行都标为未经实机验证，开跑时写明没有核对版本。补上叶绿的样本时连同识别用例一起改。
#[test]
fn every_leaf_green_row_is_unverified_and_never_checks_the_version() {
    for route in rows(LEAF) {
        let (key, look) = (place(route), route.look());
        assert!(route.unverified, "{key:?}");
        assert!(look.leaf_green && !look.knows_title(), "{key:?}");
        let notes = route.notices();
        assert!(notes.iter().any(|note| note.contains("未核对游戏版本")));
        // 战斗里认不出普通还是闪光的两个目标不放行，狩猎地带要上水的两行另有原因。
        let sprite = [250, 386].contains(&key.2);
        let surfs = route.blocked == Some(super::safari::UNSAFE_SURF);
        assert_eq!(route.blocked.is_some(), sprite || surfs, "{key:?}");
    }
    for route in rows(FIRE) {
        assert!(route.look().knows_title());
        assert!(route.notices().iter().all(|note| !note.contains("版本")));
    }
}

// R.5：目标只在另一个版本里有时说明选错了版本。没有方案就没有流程，也就不会按键。
#[test]
fn a_target_of_the_other_version_is_refused_with_the_reason() {
    for (game, species, own, only) in [
        (FIRE, 127, "火红", "叶绿"),
        (LEAF, 123, "叶绿", "火红"),
        ("fr_nx", 127, "火红", "叶绿"),
        ("lg_nx", 123, "叶绿", "火红"),
    ] {
        for mystery_gift_enabled in [false, true] {
            let options = RunOptions {
                mystery_gift_enabled,
                ..Default::default()
            };
            assert_eq!(
                Plan::new(&gift(game, species), &options).err(),
                Some(format!(
                    "{own}没有这个目标，只有{only}能遇到，请核对存档的版本"
                ))
            );
        }
    }
    // 两个版本都没有的目标，以及日版，不能说成选错版本。
    let options = RunOptions::default();
    for (game, species) in [
        (FIRE, 151),
        (LEAF, 151),
        ("fr_nx", 151),
        ("fr_jpn_nx", 127),
        ("lg_jpn_nx2", 123),
    ] {
        let reason = Plan::new(&gift(game, species), &options).err().unwrap();
        assert!(
            reason.starts_with("原生校准的路线表里没有这个目标"),
            "{reason}"
        );
    }
}

// 遭遇表按版本取：地点相同、物种不同的地方，两个版本的行各自只接受自己的物种。
#[test]
fn wild_rows_use_their_own_encounter_table() {
    let mut different = 0;
    for route in rows(LEAF) {
        let Target::Wild {
            location, category, ..
        } = route.target
        else {
            continue;
        };
        let (own, fire) = (
            data::encounter_species(location, category, LEAF),
            data::encounter_species(location, category, FIRE),
        );
        assert_eq!(route.target.species(route.game), own, "{location}");
        assert_eq!(route.battle_species(), own, "{location}");
        different += usize::from(own != fire);
        for id in fire.into_iter().filter(|id| !own.contains(id)) {
            for level in 1..=100 {
                assert!(!route.target.allows(route.game, id, level), "{location}");
            }
        }
    }
    assert!(different > 50, "只有 {different} 个地点不同");
}
