use super::*;

fn imported_reader() -> Reader {
    // Issue #10 P2：直接使用内置识图库，不依赖 FRLG_SCRIPT_PACKAGE 或外部导入。
    Reader::load(
        &Images::embedded().unwrap(),
        &frlg_automation::flow::ROUTES[0],
    )
    .unwrap()
}

// R.5：流程中途才发现缺模板就已经按过键了，每条路线启动前必须载入流程用到的全部标签。
#[test]
fn every_route_loads_all_labels_used_by_the_flow() {
    use frlg_automation::flow::{Kind, Target};
    let images = Images::embedded().unwrap();
    for route in frlg_automation::flow::ROUTES {
        // 凤王缺图，启动前即被拒绝，见 each_target_needs_every_one_of_its_labels。
        if route.target.species(route.game) == [250] {
            assert!(Reader::load(&images, route).is_err());
            continue;
        }
        let reader = Reader::load(&images, route).unwrap();
        for label in labels(route) {
            // 游走三兽缺喷雾用完的提示，另有走法，见 beasts_start_without_only_the_repel_prompt。
            let known = !(route.kind == Kind::Roaming && label == "喷雾用完");
            assert_eq!(reader.knows(label), known, "{label}");
        }
        if route.kind == Kind::Roaming {
            let beast = route.target.species(route.game)[0];
            assert!(reader.sprites.contains_key(&beast) && reader.sprites.len() > 1);
            continue;
        }
        // 战斗里可能遇到该地点的任何一种，普通、闪光和名字的每一位都要载入。
        for (id, sprite) in &reader.sprites {
            let names = frlg_automation::builtin_images::species_name_labels(*id).unwrap();
            for label in names
                .into_iter()
                .chain([sprite.clone(), format!("{sprite}_闪")])
            {
                assert!(reader.labels.contains_key(&label), "{label}");
            }
        }
        let place = route.target.place();
        let species = match route.target {
            // 波克比不进战斗，要认的是核对 Seed 的水面野生。
            _ if route.kind == Kind::Egg => {
                data::encounter_species("Five Island Water Labyrinth", "Surfing", route.game)
            }
            Target::Wild {
                location, category, ..
            } => data::encounter_species(location, category, route.game),
            Target::Static { species, .. } => vec![species],
        };
        assert!(!species.is_empty(), "{place:?}");
        // 领取类没有战斗，不需要精灵图。
        if matches!(route.kind, Kind::Gift { .. } | Kind::Starter) {
            assert!(reader.sprites.is_empty(), "{place:?}");
            continue;
        }
        assert!(reader.sprites.keys().eq(&species), "{place:?}");
    }
}

// R.5 / Issue #40：逐个定点列出识别要用的标签，图库里缺任何一张都要在启动前失败。
// 清单不从 needed 推出，漏加或改名都会在这里暴露。
#[test]
fn each_target_needs_every_one_of_its_labels() {
    use frlg_automation::flow::{ROUTES, Target};
    let images = Images::embedded().unwrap();
    let available: BTreeSet<&str> = images.names().collect();
    let mut shared: BTreeSet<String> = [
        "HOME_BUFFER正确退出_NS2",
        "错误退出_NS2",
        "野生出现",
        "抓捕就绪",
        "时差检测",
        "我方HP",
        "某一方死了",
        "野生逃跑",
        "抓获成功",
        "晃0下",
        "晃1下",
        "晃2下",
        "晃3下",
        "出闪",
        "公图标",
        "母图标",
        "神奇糖果",
        "学习招式",
        "想要学习招式",
        "正在进化",
        "引梦游戏厅",
        "LV_个位_空",
        "LV_个位_0",
        "LV_十位_3",
        "LV_十位_5",
        "LV_十位_7",
        "HP_百位_4",
        "SPE_个位_9",
        "SPA_十位_0",
        "性格Hardy",
        "性格Quirky",
    ]
    .map(str::to_owned)
    .into();
    shared.extend(vision::labels(Console::Switch2).map(str::to_owned));
    let targets = [
        (97, "097_引梦貘人", "HYPNO"),
        (101, "101_顽皮雷弹", "ELECTRODE"),
        (143, "143_卡比兽", "SNORLAX"),
        (144, "144_急冻鸟", "ARTICUNO"),
        (145, "145_闪电鸟", "ZAPDOS"),
        (146, "146_火焰鸟", "MOLTRES"),
        (150, "150_超梦", "MEWTWO"),
        (249, "249_洛奇亚", "LUGIA"),
        (386, "386_代欧奇希斯", "DEOXYS"),
    ];
    let find = |id: u16| {
        let same = |route: &&Route| matches!(route.target, Target::Static { species, .. } if species == id);
        ROUTES.iter().find(same).unwrap()
    };
    for (id, sprite, name) in targets {
        let route = find(id);
        let reader = Reader::load(&images, route).unwrap();
        let mut labels = shared.clone();
        labels.extend([sprite.to_owned(), format!("{sprite}_闪")]);
        for (index, letter) in name.chars().enumerate() {
            labels.insert(format!("抓捕名称第{:02}位_{letter}", index + 1));
        }
        assert!(needed(&available, route).is_ok());
        for label in &labels {
            let known = vision::labels(Console::Switch2).any(|key| key == label);
            assert!(known || reader.labels.contains_key(label), "{name} {label}");
            let mut fewer = available.clone();
            assert!(fewer.remove(label.as_str()), "图库没有 {label}");
            assert!(needed(&fewer, route).is_err(), "{name} 缺 {label} 仍能启动");
        }
    }
    // 凤王缺普通和闪光精灵图，也缺名称里的连字符。三张补齐后把它移进上面的清单，
    // 并去掉 validate_images 的排除。
    assert!(!available.iter().any(|name| name.starts_with("250_")));
    assert!(needed(&available, find(250)).is_err());
    let error = frlg_automation::builtin_images::species_name_labels(250).unwrap_err();
    assert!(error.contains("Ho-Oh") && error.contains("'-'"), "{error}");
}

// R.5 / #104：游走三兽只差喷雾用完的提示，没有它也能启动，流程改走不补喷雾的一支。
// 其余标签缺任何一张都不能启动。图库补图后自动载入。
#[test]
fn beasts_start_without_only_the_repel_prompt() {
    use frlg_automation::flow::{Kind, ROUTES};
    let images = Images::embedded().unwrap();
    let mut available: BTreeSet<&str> = images.names().collect();
    let beasts = || ROUTES.iter().filter(|route| route.kind == Kind::Roaming);
    // 两个版本、两种主机各三只。
    assert_eq!(beasts().count(), 12);
    for route in beasts() {
        let (names, _) = needed(&available, route).unwrap();
        assert!(!names.contains("喷雾用完"));
    }
    available.insert("喷雾用完");
    for route in beasts() {
        let (names, sprites) = needed(&available, route).unwrap();
        // 草丛里原有的宝可梦也要认得出来。
        assert!(sprites.contains_key(&16) && sprites.len() > 1);
        for label in ["2号道路", "换区", "森林", "喷雾用完"] {
            assert!(names.contains(label), "{label}");
            let mut fewer = available.clone();
            fewer.remove(label);
            let refused = needed(&fewer, route).is_err();
            assert_eq!(refused, label != "喷雾用完", "缺 {label}");
        }
    }
}

// 定点没有遭遇表：刚捕获时只接受固定等级，读错一位就等下一帧。
#[test]
fn stationary_targets_accept_only_their_own_level() {
    use frlg_automation::flow::{ROUTES, Target};
    for route in ROUTES {
        let Target::Static { species, level, .. } = route.target else {
            continue;
        };
        assert_eq!(route.target.species(route.game), [species]);
        for read in 0..=100 {
            assert_eq!(
                route.target.allows(route.game, species, read),
                read == level
            );
        }
        assert!(!route.target.allows(route.game, species + 1, level));
    }
}

fn frame_view(image: &vision_ops::pixel::RgbaImage) -> ImageView<'_> {
    use vision_ops::pixel::{PixelFormat, Plane};
    assert_eq!((image.width(), image.height()), (1920, 1080));
    ImageView::new(
        image.bytes(),
        1920,
        1080,
        PixelFormat::Rgba8,
        Plane {
            offset: 0,
            stride: 1920 * 4,
        },
        None,
    )
    .unwrap()
}

// Issue #41：两张提示图各自只认自己的画面，空白对话框两张都不认。把内置图片按标注位置贴到
// 对话框底色上，只核对图片、区域和阈值彼此相容，真实画面要等实机确认。
#[test]
fn bite_prompts_are_told_apart() {
    use frlg_automation::builtin_images::find_label;
    let reader = imported_reader();
    let prompts = ["钓鱼咬钩", "钓鱼没咬钩"];
    for shown in [None, Some(prompts[0]), Some(prompts[1])] {
        let mut pixels = vec![248; 1920 * 1080 * 4];
        if let Some(label) = shown.map(|name| find_label(name).unwrap()) {
            let image = vision_ops::pixel::decode_image(label.bytes).unwrap();
            let [left, top, width, height] = label.area.map(|value| value as usize);
            let size = (image.width() as usize, image.height() as usize);
            assert!(size.0 <= width && size.1 <= height, "{}", label.name);
            for y in 0..size.1 {
                let to = ((top + y) * 1920 + left) * 4;
                let from = y * size.0 * 4;
                pixels[to..to + size.0 * 4]
                    .copy_from_slice(&image.bytes()[from..from + size.0 * 4]);
            }
        }
        let frame = vision_ops::pixel::RgbaImage::new(1920, 1080, pixels).unwrap();
        for name in prompts {
            let score = reader.score(frame_view(&frame), name, || Ok(())).unwrap();
            assert_eq!(score > 95, shown == Some(name), "{shown:?} {name} {score}");
        }
    }
}

// H28：两次战斗超时的原始帧分别处于待机和亮屏，均应直接进入回 HOME 流程。
#[test]
fn recorded_battle_allows_only_the_home_entry() {
    use frlg_automation::initialization::Screen;
    use vision_ops::pixel::decode_image;

    let Some(dir) = std::env::var_os("FRLG_START_FIXTURES") else {
        return;
    };
    for file in ["start-1797989707182.png", "start-1797989897301.png"] {
        let bytes = std::fs::read(std::path::Path::new(&dir).join(file)).unwrap();
        let image = decode_image(&bytes).unwrap();
        for (home_only, expected) in [(true, Screen::InGame), (false, Screen::Unknown)] {
            let page = init::recognize(
                frame_view(&image),
                &Default::default(),
                None,
                &mut String::new(),
                home_only,
                || Ok(()),
            )
            .unwrap();
            assert_eq!(page, expected, "{file}");
        }
    }
}

// H30：待机桌面三处标志同时命中，只可唤醒。
#[test]
fn recorded_idle_home_needs_wakeup() {
    use frlg_automation::initialization::Screen;
    use vision_ops::pixel::decode_image;

    let Some(dir) = std::env::var_os("FRLG_START_FIXTURES") else {
        return;
    };
    let bytes = std::fs::read(std::path::Path::new(&dir).join("start-1797990897987.png")).unwrap();
    let image = decode_image(&bytes).unwrap();
    let got = init::recognize(
        frame_view(&image),
        &Default::default(),
        None,
        &mut String::new(),
        true,
        || Ok(()),
    )
    .unwrap();
    assert_eq!(got, Screen::DimHome);
}

// H19：蓝色招式背景的百变怪两张图得 82/92。只要缺一位名称就没有物种结论。
#[test]
fn missing_or_low_letter_never_confirms_a_sprite() {
    let known = BTreeMap::from([(132, "百变怪".to_owned())]);
    for (ordinary, shiny) in [(82, 92), (92, 82), (96, 96), (84, 84), (85, 84), (84, 85)] {
        for weakest in 0..=100 {
            for i in 1..=5 {
                let prefix = format!("抓捕名称第{i:02}位_");
                let result = recognize_battle(&known, |key| {
                    Ok(match key {
                        "百变怪" => ordinary,
                        "百变怪_闪" => shiny,
                        key if key.starts_with(&prefix) => weakest,
                        _ => 100,
                    })
                })
                .unwrap();
                let expected = if weakest < THRESHOLD
                    || ordinary == shiny
                    || ordinary.max(shiny) < THRESHOLD
                {
                    None
                } else if ordinary > shiny {
                    Some(Battle::Ordinary(132))
                } else {
                    Some(Battle::Shiny(132))
                };
                assert_eq!(
                    result, expected,
                    "普通 {ordinary} 闪 {shiny} 第 {i} 位 {weakest}"
                );
            }
        }
    }
}

// H19：原生单轮必须在同一帧核对战斗文字和精灵，回放可用实际过渡帧与稳定战斗帧。
#[test]
fn recorded_encounter_requires_visible_species() {
    use vision_ops::pixel::decode_image;
    let Some(dir) = std::env::var_os("FRLG_BATTLE_FIXTURES").map(std::path::PathBuf::from) else {
        return;
    };
    let reader = imported_reader();
    let mut observations = Vec::new();
    for file in ["transition.png", "parasect.jpg"] {
        let image = decode_image(&std::fs::read(dir.join(file)).unwrap()).unwrap();
        let view = frame_view(&image);
        observations.push(reader.battle(view, || Ok(())).unwrap());
    }
    assert_eq!(observations, [None, Some(Battle::Ordinary(47))]);
    let expected = Header {
        nature: 6,
        level: 49,
        gender: 1,
    };
    for (file, header, stats) in [
        ("info.png", Some(expected), None),
        ("stats.jpg", None, Some([118, 110, 96, 77, 97, 48])),
        ("fade.png", None, None),
    ] {
        let image = decode_image(&std::fs::read(dir.join(file)).unwrap()).unwrap();
        let view = frame_view(&image);
        assert_eq!(
            reader.header(view, 47, || Ok(())).unwrap(),
            header,
            "{file}"
        );
        assert_eq!(
            reader.stats(view, 47, expected, || Ok(())).unwrap().ok(),
            stats,
            "{file}"
        );
    }
    use frlg_automation::initialization::Screen;
    for (file, expected) in [
        ("tv.png", Screen::TeachyTv),
        ("tv-dim.jpg", Screen::DimTeachyTv),
    ] {
        let image = decode_image(&std::fs::read(dir.join(file)).unwrap()).unwrap();
        let view = frame_view(&image);
        let gray = init::thumbnail(view).unwrap();
        assert_eq!(vision::tv_screen(gray.bytes()), expected);
        let page = init::recognize(
            view,
            &Default::default(),
            None,
            &mut String::new(),
            false,
            || Ok(()),
        )
        .unwrap();
        assert_eq!(page, expected);
    }
}

// FRLG-01 / AUT.4：实机前三轮只用原始战斗、性格和能力页反算下一轮，
// 不借用结果文件里的候选。第四轮的闪光战斗帧已经足够停机，未捕获就没有能力页。
#[test]
fn recorded_continuous_run_reaches_the_shiny_golbat() {
    use frlg_automation::grass::{Calibration, Capture, Measurement, Plan};
    use vision_ops::pixel::decode_image;
    let Some(dir) = std::env::var_os("FRLG_CONTINUOUS_RUN").map(std::path::PathBuf::from) else {
        return;
    };
    let reader = imported_reader();
    let read = |page: &str| decode_image(&std::fs::read(dir.join(page)).unwrap()).unwrap();
    let mut summary = crate::frlg::sample_summary();
    summary.game = "fr_nx2".into();
    summary.seed_mode = 8;
    summary.seed = "B744".into();
    summary.advances = 11985;
    let plan = Plan::new(&summary, &Default::default()).unwrap();
    let measured = Measurement {
        f1_ms: 3500,
        f2_ms: 8309,
    };
    let mut run = Calibration::new(&plan, measured, 51);
    let first = run.timing().unwrap();
    assert_eq!(
        (first.seed_ms, first.waits.f2, first.waits.menu),
        (64270, 10344, true)
    );
    for (folder, id, seed, delta, applied, wait) in [
        ("", 47, 0x31A1, (5, 25), (4, 25), (64202, 10450)),
        ("rounds/2/", 82, 0xFDD8, (1, -16), (4, 9), (64202, 10466)),
        ("rounds/3/", 47, 0x47C0, (2, 0), (5, 9), (64186, 10466)),
    ] {
        let battle = read(&format!("{folder}battle.png"));
        assert_eq!(
            reader.battle(frame_view(&battle), || Ok(())).unwrap(),
            Some(Battle::Ordinary(id))
        );
        let info = read(&format!("{folder}summary.png"));
        let header = reader
            .header(frame_view(&info), id, || Ok(()))
            .unwrap()
            .unwrap();
        let page = read(&format!("{folder}stats.png"));
        let stats = reader
            .stats(frame_view(&page), id, header, || Ok(()))
            .unwrap()
            .unwrap();
        let capture = Capture {
            species: id,
            level: header.level,
            nature: header.nature,
            gender: header.gender,
            stats,
        };
        let hits = plan.search(capture, || Ok(())).unwrap();
        let [hit] = hits.as_slice() else {
            panic!("{folder} 应当反查到唯一普通个体")
        };
        let (entry, row, frames) = plan.offsets(hit).unwrap();
        assert_eq!((entry.value, (row, frames)), (seed, delta));
        let next = run.observe(&hits, 38448).unwrap().unwrap();
        assert_eq!(run.applied(), applied);
        assert_eq!((next.seed_ms, next.waits.f2), wait);
        assert!(!next.waits.menu);
    }
    let battle = read("rounds/4/battle.png");
    assert_eq!(
        reader.battle(frame_view(&battle), || Ok(())).unwrap(),
        Some(Battle::Shiny(plan.target_species))
    );
}

// H23：同一对草丛实录从战斗文字到两页读数，覆盖自动复测所使用的所有字段。
#[test]
fn recorded_verification_recognizes_both_stat_pages() {
    use vision_ops::pixel::decode_image;
    let Some(dir) = std::env::var_os("FRLG_NATIVE_RUN").map(std::path::PathBuf::from) else {
        return;
    };
    let reader = imported_reader();
    for (prefix, nature, stats) in [
        ("", 8, [116, 63, 110, 113, 82, 82]),
        ("verify-", 2, [122, 72, 101, 137, 75, 74]),
    ] {
        let read = |page: &str| {
            decode_image(&std::fs::read(dir.join(format!("{prefix}{page}.png"))).unwrap()).unwrap()
        };
        let battle = read("battle");
        assert_eq!(
            reader.battle(frame_view(&battle), || Ok(())).unwrap(),
            Some(Battle::Ordinary(82))
        );
        let header = Header {
            nature,
            level: 49,
            gender: 2,
        };
        let summary = read("summary");
        assert_eq!(
            reader.header(frame_view(&summary), 82, || Ok(())).unwrap(),
            Some(header)
        );
        assert!(
            reader
                .score(frame_view(&summary), "出闪", || Ok(()))
                .unwrap()
                < 85
        );
        let page = read("stats");
        assert_eq!(
            reader
                .stats(frame_view(&page), 82, header, || Ok(()))
                .unwrap(),
            Ok(stats)
        );
    }
}

// 把内置数字图按各自的识别区域贴到同底色的画面上，经真实模板匹配读回。
// 覆盖个位数等级和一到三位的能力值，空白格不会被当成数字，数字也不会被当成空白。
#[test]
fn short_numbers_are_read_from_the_embedded_digits() {
    use frlg_automation::builtin_images::find_label;
    use vision_ops::pixel::decode_image;
    let reader = imported_reader();
    let decode = |name: &str| decode_image(find_label(name).unwrap().bytes).unwrap();
    // 能力页数字底色取自数字图的角落，等级底色取自空白标签。
    let blank = |stat: &str| {
        let sample = match stat {
            "LV" => "LV_个位_空".to_owned(),
            _ => format!("{stat}_个位_1"),
        };
        decode(&sample).bytes()[..4].repeat(1920 * 1080)
    };
    // 只读识别区域里的像素，整张底图可以重复使用。
    let read_on = |base: &[u8], stat: &str, digits: &[(&str, u16)]| {
        let mut frame = base.to_vec();
        for (place, digit) in digits {
            let name = format!("{stat}_{place}位_{digit}");
            let [x, y, aw, ah] = find_label(&name).unwrap().area.map(|v| v as usize);
            let image = decode(&name);
            let (w, h) = (image.width() as usize, image.height() as usize);
            let (x, y) = (x + (aw - w) / 2, y + (ah - h) / 2);
            for (row, line) in image.bytes().chunks_exact(w * 4).enumerate() {
                let at = ((y + row) * 1920 + x) * 4;
                frame[at..at + w * 4].copy_from_slice(line);
            }
        }
        let image = vision_ops::pixel::RgbaImage::new(1920, 1080, frame).unwrap();
        number(stat, |key| reader.score(frame_view(&image), key, || Ok(())))
            .unwrap()
            .ok()
    };
    let base = blank("LV");
    let read = |stat: &str, digits: &[(&str, u16)]| read_on(&base, stat, digits);
    for level in (1..=11u16).chain([24, 35, 46, 58, 67, 79, 80, 93]) {
        let digits = match level {
            1..=9 => vec![("十", level)],
            _ => vec![("十", level / 10), ("个", level % 10)],
        };
        assert_eq!(read("LV", &digits), Some(level), "{level} 级");
    }
    assert_eq!(read("LV", &[]), None);
    assert_eq!(read("LV", &[("个", 5)]), None);
    for stat in STATS {
        let base = blank(stat);
        let read = |stat: &str, digits: &[(&str, u16)]| read_on(&base, stat, digits);
        for value in [1, 4, 8, 9, 10, 23, 57, 106, 239] {
            let mut digits = vec![("个", value % 10)];
            if value >= 10 {
                digits.push(("十", value / 10 % 10));
            }
            if value >= 100 {
                digits.push(("百", value / 100));
            }
            assert_eq!(read(stat, &digits), Some(value), "{stat} {value}");
        }
        assert_eq!(read(stat, &[]), None);
        assert_eq!(read(stat, &[("百", 1), ("个", 5)]), None);
    }
}

// Issue #96：没过门槛、并列和首位为 0 都要说出是哪一位和多少分，85 分的门槛差 1 分都不算。
#[test]
fn an_unread_number_names_its_digit_and_best_score() {
    use Place::{Hundreds, Ones, Tens};
    let read = |marks: &[(&str, i32)]| {
        let score = |key: &str| {
            let found = marks.iter().find(|(name, _)| key == format!("ATK_{name}"));
            Ok(found.map_or(30, |mark| mark.1))
        };
        number("ATK", score).unwrap()
    };
    for best in 0..=100 {
        let passed = best >= 85;
        let low = |place| {
            Err(Flaw::Low {
                place,
                best: best.max(30),
            })
        };
        let whole = [("百位_1", 90), ("十位_1", 90), ("个位_8", 90)];
        // 只有这一位的分数在变，其余两位都清楚。
        for (index, place) in [Hundreds, Tens, Ones].into_iter().enumerate() {
            let mut marks = whole;
            marks[index].1 = best;
            let expected = match place {
                _ if passed => Ok(118),
                // 百位没过门槛与空白分不开，读成两位数，由取值范围排除。
                Hundreds => Ok(18),
                _ => low(place),
            };
            assert_eq!(read(&marks), expected, "{place:?} {best}");
        }
        // 同一位另有一个数字并列。
        let tie = [
            ("十位_1", best),
            ("十位_7", best),
            ("百位_1", 90),
            ("个位_8", 90),
        ];
        let expected = if passed {
            Err(Flaw::Tie {
                place: Tens,
                score: best,
            })
        } else {
            low(Tens)
        };
        assert_eq!(read(&tie), expected, "{best}");
    }
    let zero = Err(Flaw::Zero { place: Tens });
    assert_eq!(read(&[("十位_0", 90), ("个位_8", 90)]), zero);
    assert_eq!(
        read(&[]),
        Err(Flaw::Low {
            place: Ones,
            best: 30
        })
    );
}

// Issue #96：前面的项读不出来时，后面的项照样给出读数。画面取自内置数字，经真实页面标志和模板匹配。
#[test]
fn one_bad_digit_leaves_the_other_items_readable() {
    use frlg_automation::builtin_images::find_label;
    use vision_ops::pixel::decode_image;
    let reader = imported_reader();
    let mut pixels = vec![40; 1920 * 1080 * 4];
    let mut paint = |[x, y, w, h]: [usize; 4], color: &dyn Fn(usize, usize) -> [u8; 4]| {
        for row in 0..h {
            for column in 0..w {
                let at = ((y + row) * 1920 + x + column) * 4;
                pixels[at..at + 4].copy_from_slice(&color(column, row));
            }
        }
    };
    // 页签的三个圆点，第二个亮起才是能力页。
    for (x, light) in [(145, 160), (162, 250), (180, 60)] {
        paint([x * 6, 36, 24, 30], &|_, _| [light, light, light, 255]);
    }
    paint([18, 24, 84, 72], &|_, _| [0, 0, 0, 255]);
    // 攻击的十位什么都不画。
    for stat in STATS {
        for (place, digit) in [("百", 1), ("十", 2), ("个", 7)] {
            let name = format!("{stat}_{place}位_{digit}");
            let label = find_label(&name).unwrap();
            let image = decode_image(label.bytes).unwrap();
            let (w, h) = (image.width() as usize, image.height() as usize);
            let [x, y, aw, ah] = label.area.map(|value| value as usize);
            let plain: [u8; 4] = image.bytes()[..4].try_into().unwrap();
            paint([x, y, aw, ah], &|_, _| plain);
            if (stat, place) == ("ATK", "十") {
                continue;
            }
            paint(
                [x + (aw - w) / 2, y + (ah - h) / 2, w, h],
                &|column, row| {
                    let at = (row * w + column) * 4;
                    image.bytes()[at..at + 4].try_into().unwrap()
                },
            );
        }
    }
    let image = vision_ops::pixel::RgbaImage::new(1920, 1080, pixels).unwrap();
    let view = frame_view(&image);
    let items = reader.items(view, || Ok(())).unwrap().unwrap();
    for (index, item) in items.into_iter().enumerate() {
        match item {
            Err(Flaw::Low { place, best }) => {
                assert_eq!((index, place), (1, Place::Tens));
                assert!(best < THRESHOLD);
            }
            read => assert_eq!(read, Ok(127), "{}", STATS[index]),
        }
    }
    assert!(items[1].is_err());
    // 期限内的读法停在第一项没读出来的地方，不为说明原因多识一张图，否则每帧变慢、取到的帧随之改变。
    let header = Header {
        nature: 0,
        level: 50,
        gender: 0,
    };
    reader.begin_scores();
    // 127 对 47 号的 HP 合法，因此先卡在攻击。
    let read = reader.stats(view, 47, header, || Ok(())).unwrap();
    assert_eq!(read, Err(Unread::Item(1, items[1].unwrap_err())));
    let scored = reader.take_scores();
    assert!(scored.contains_key("ATK_十位_9"));
    // 攻击的十位不过，个位和后面四项都不识别。
    let extra = ["ATK_个位", "DEF", "SPA", "SPD", "SPE"];
    let extra = |key: &String| extra.iter().any(|name| key.starts_with(name));
    assert!(!scored.keys().any(extra), "{scored:?}");
}
