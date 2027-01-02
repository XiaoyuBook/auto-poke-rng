//! 把场景清单里的旷野场景变成生成器和筛选条件，并按提取器的写法输出结果。

use serde_json::Value;
use swsh_rng::{
    encounter::{self, Species, Version, Weather},
    environment::{Approach, Fly, Rain},
    filter::{Filter, HeightBand, IvFilter},
    generate::{Gender, Generator, LeadAbility, NATURES, Setup, Shiny, Target},
    mark::Mark,
    menu_close::MenuClose,
    observe::Motion,
    profile::Profile,
    search::{DEFAULT_LIMIT, Hit, search},
};

use super::vectors::{state_of, words};
use swsh_rng::jump::jump;

fn text(value: &Value) -> &str {
    value.as_str().unwrap()
}

fn flag(value: &Value) -> bool {
    value.as_bool().unwrap()
}

fn number<T: TryFrom<u64, Error: std::fmt::Debug>>(value: &Value) -> T {
    value.as_u64().unwrap().try_into().unwrap()
}

fn species(key: &str) -> &'static Species {
    encounter::species(key).unwrap_or_else(|| panic!("没有物种 {key}"))
}

pub fn menu_close_of(case: &Value) -> Option<MenuClose> {
    let close = case["menu_close"].as_object()?;
    Some(MenuClose {
        npcs: number(&close["npcs"]),
        holding_direction: flag(&close["holding"]),
    })
}

pub fn weather_of(case: &Value) -> Weather {
    Weather::from_key(text(&case["weather"])).unwrap()
}

pub fn setup_of(case: &Value) -> Setup {
    let fly = case["fly"].as_object().map(|fly| Fly {
        area_load: number(&fly["area_load"]),
        npcs: number(&fly["npcs"]),
    });
    let rain = case["rain"].as_object().map(|rain| {
        let [area_load, encounter] =
            ["area_load", "encounter"].map(|key| number::<u16>(&rain[key]));
        // 两段不会同时有雨点，本项目只存一个数。
        let (used, unused) = if fly.is_some() {
            (area_load, encounter)
        } else {
            (encounter, area_load)
        };
        assert_eq!(unused, 0);
        Rain { ticks: used }
    });
    let mut recommended = [None; 4];
    for (slot, value) in recommended
        .iter_mut()
        .zip(case["dex_rec"].as_array().unwrap())
    {
        *slot = value.as_str().map(species);
    }
    let kos = number(&case["kos"]);
    let target = match text(&case["kind"]) {
        "static" => Target::Static {
            species: text(&case["species"]).to_owned(),
        },
        "symbol" => Target::Symbol { recommended, kos },
        "hidden" => Target::Hidden { recommended },
        "fishing" => Target::Fishing { recommended, kos },
        other => panic!("不认识的类型 {other}"),
    };
    Setup {
        profile: Profile {
            version: match text(&case["game"]) {
                "Sword" => Version::Sword,
                "Shield" => Version::Shield,
                other => panic!("不认识的版本 {other}"),
            },
            tid: number(&case["tid"]),
            sid: number(&case["sid"]),
            shiny_charm: flag(&case["shiny_charm"]),
            mark_charm: flag(&case["mark_charm"]),
        },
        // 清单里还有故意写的无影响特性和空串。
        lead: LeadAbility::from_ability(text(&case["lead"])).unwrap_or_default(),
        area: text(&case["area"]).to_owned(),
        weather: weather_of(case),
        approach: Approach {
            menu_close: menu_close_of(case),
            rain,
            fly,
        },
        target,
    }
}

pub fn filter_of(case: &Value) -> Filter {
    let raw = &case["filter"];
    if raw.is_null() {
        return Filter::default();
    }
    let list = |key: &str| raw[key].as_array().unwrap().iter().map(text);
    let aura: Vec<_> = list("aura").collect();
    let bound = |key: &str, index: usize| number(&raw[key][index]);
    let heights = list("scale").flat_map(|name| match name {
        // “最小或最大”就是两端的两档。
        "MinOrMax" => vec![HeightBand::Xxxs, HeightBand::Xxxl],
        _ => vec![
            *HeightBand::ALL
                .iter()
                .find(|band| format!("{band:?}").eq_ignore_ascii_case(name))
                .unwrap(),
        ],
    });
    Filter {
        species: raw["species"].as_str().map(species),
        brilliant: match aura[..] {
            ["Brilliant"] => Some(true),
            ["None"] => Some(false),
            // 两种都勾等于不筛。
            [] | ["None", "Brilliant"] => None,
            ref other => panic!("不认识的气场条件 {other:?}"),
        },
        nature: raw["nature"].as_str().map(|nature| {
            let index = NATURES.iter().position(|name| *name == nature);
            index.unwrap() as u8
        }),
        rare_ec: flag(&raw["rare_ec"]),
        shiny: list("shiny")
            .map(|kind| match kind {
                "None" => Shiny::None,
                "Star" => Shiny::Star,
                "Square" => Shiny::Square,
                other => panic!("不认识的闪光种类 {other}"),
            })
            .collect(),
        heights: heights.collect(),
        marks: list("mark")
            .map(|mark| (mark != "-").then(|| Mark::from_key(mark).unwrap()))
            .collect(),
        ivs: std::array::from_fn(|index| {
            let (min, max) = (bound("min_ivs", index), bound("max_ivs", index));
            match text(&raw["iv_mode"][index]) {
                "Range" => IvFilter::Within(min, max),
                "Or" => IvFilter::Either(min, max),
                other => panic!("不认识的比较方式 {other}"),
            }
        }),
        max_step: Some(number(&raw["max_step"])).filter(|max| *max > 0),
    }
}

/// 用本项目的搜索跑一个场景，结果按提取器的格式逐行写出。
pub fn rows_of(case: &Value, filter: &Filter) -> Vec<String> {
    let setup = setup_of(case);
    let generator = Generator::new(&setup).unwrap();
    // `origin` 是先前进再从 0 编号。
    let origin = jump(state_of(case), number(&case["origin"]));
    let last = number(&case["last"]);
    let output = search(
        &generator,
        filter,
        origin,
        0..=last,
        DEFAULT_LIMIT,
        &|| false,
        &|_| (),
    );
    assert!(!output.truncated && !output.cancelled);
    let tsv = setup.profile.tsv();
    output.hits.iter().map(|hit| row(hit, tsv)).collect()
}

fn or_dash<T: ToString>(value: Option<T>) -> String {
    value.map_or_else(|| "-".to_owned(), |value| value.to_string())
}

pub fn motion_letter(motion: Motion) -> char {
    match motion {
        Motion::Physical => 'P',
        Motion::Special => 'S',
    }
}

/// 列的含义见提取器的 README。
fn row(hit: &Hit, tsv: u16) -> String {
    let frame = &hit.frame;
    let xor = (frame.pid >> 16) as u16 ^ frame.pid as u16 ^ tsv;
    let kind = match xor {
        0 => Shiny::Square,
        1..16 => Shiny::Star,
        _ => Shiny::None,
    };
    assert_eq!(frame.shiny, kind);
    let species = frame.species;
    let ability = usize::from(frame.ability);
    let cells = [
        hit.advances.to_string(),
        frame.jump.to_string(),
        words(frame.state),
        motion_letter(frame.motion()).to_string(),
        or_dash(frame.step),
        species.key.to_owned(),
        frame.level.to_string(),
        or_dash((xor < 16).then_some(xor)),
        match frame.gender {
            Gender::Genderless => "-",
            Gender::Female => "F",
            Gender::Male => "M",
            Gender::OppositeOfLead => "C",
        }
        .to_owned(),
        frame
            .nature
            .map_or("Sync", |index| NATURES[usize::from(index)])
            .to_owned(),
        format!(
            "{} ({})",
            species.abilities[ability],
            ["1", "2", "H"][ability]
        ),
        or_dash(frame.item),
        format!("{:08X}", frame.ec),
        format!("{:08X}", frame.pid),
        frame.ivs.map(|iv| iv.to_string()).join("/"),
        frame.height.to_string(),
        or_dash(frame.mark.map(Mark::key)),
        or_dash(frame.brilliant.map(|aura| if aura { "Y" } else { "N" })),
        or_dash(
            frame
                .egg_move
                .map(|index| species.egg_moves[usize::from(index)]),
        ),
    ];
    cells.join("|")
}
