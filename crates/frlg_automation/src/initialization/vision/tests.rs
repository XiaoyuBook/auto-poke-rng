use super::{
    Console, Look, OPTIONS, PATCHES, SWITCH_1_ICON, Screen, fixture, recognize, recognize_as,
    tv_screen,
};

// H22：实录淡入时选中点为 169，性格、等级和性别都能读到，但按键仍被吞掉。
// 分别覆盖全范围、限幅、黑电平偏移、两个页签、误翻到招式页和转场。
#[test]
fn summary_page_requires_lit_active_dot_and_correct_tab() {
    use super::{SummaryPage::*, summary_page};
    for (dots, expected) in [
        ([169u16, 35, 35], None),
        ([255, 67, 67], Some(Info)),
        ([189, 255, 69], Some(Stats)),
        ([189, 190, 255], None),
        ([255, 255, 255], None),
        ([0; 3], None),
    ] {
        for black in [0u8, 8, 16] {
            for scale in [86u16, 90, 100] {
                let mut gray = vec![black; 320 * 180];
                for (x, v) in [145, 162, 180].into_iter().zip(dots) {
                    for row in gray.chunks_exact_mut(320).skip(6).take(5) {
                        row[x..x + 4].fill(black.saturating_add((v * scale / 100) as u8));
                    }
                }
                assert_eq!(summary_page(&gray), expected, "{dots:?}, {black}, {scale}");
            }
        }
    }
    assert_eq!(summary_page(&[]), None);
}

// H20：上下两块亮边、说明框和六行英文菜单同时成立才是首屏。淡入和待机电视均不能直接发 B。
#[test]
fn television_requires_the_menu_and_full_luma_for_cancel() {
    let mut reference = vec![0u8; 320 * 180];
    for y in 1..174 {
        reference[y * 320 + 30..y * 320 + 290].fill(197);
    }
    for y in 122..173 {
        reference[y * 320 + 30..y * 320 + 290].fill(233);
    }
    for y in 130..166 {
        reference[y * 320 + 47..y * 320 + 273].fill(68);
    }
    for y in 12..110 {
        reference[y * 320 + 53..y * 320 + 263].fill(140);
    }
    let lines = [18, 33, 49, 65, 80, 96];
    for row in lines {
        for y in row..row + 10 {
            reference[y * 320 + 66..y * 320 + 96].fill(242);
        }
    }
    for (percent, black, expected) in [
        (100, 0, Screen::TeachyTv),
        (88, 16, Screen::TeachyTv),
        (25, 0, Screen::DimTeachyTv),
        (22, 8, Screen::DimTeachyTv),
        (60, 0, Screen::Unknown),
    ] {
        let full = reference
            .iter()
            .map(|&v| (i32::from(v) * percent / 100 + black) as u8)
            .collect::<Vec<_>>();
        assert_eq!(tv_screen(&full), expected);
        for y in lines {
            let mut missing = full.clone();
            missing[y * 320..(y + 11) * 320].fill(0);
            assert_eq!(tv_screen(&missing), Screen::Unknown);
        }
    }
}

// H30：待机 HOME 仍能读到标题和游玩提示，但不足以确认关闭或启动。
#[test]
fn dim_home_only_authorizes_wakeup_with_all_three_anchors() {
    for action in ["play", "ready"] {
        let names = ["home", "online", action];
        for percent in [20u16, 25, 30] {
            for black in [0, 8, 16] {
                for missing in [None, Some("home"), Some("online"), Some(action)] {
                    let present: Vec<_> =
                        names.into_iter().filter(|&n| Some(n) != missing).collect();
                    let mut gray = fixture(&present);
                    for v in &mut gray {
                        *v = (u16::from(*v) * percent / 100) as u8 + black;
                    }
                    let got = recognize(&gray, |_| panic!(), &mut String::new()).unwrap();
                    if missing.is_some() {
                        assert_eq!(got, Screen::Unknown);
                    } else {
                        assert_eq!(got, Screen::DimHome, "{action} {percent}% +{black}");
                    }
                }
            }
        }
    }
}

// H18：待机标题峰值仅为正常画面的四分之一，相关度仍有 0.99。
// 这时第一个手柄事件可能只唤醒主机，不能据此认定可以直接按 A 读档。
#[test]
fn idle_or_fading_title_cannot_authorize_continue() {
    let image = fixture(&["title", "press"]);
    for percent in [20u16, 25, 30, 80, 90, 100] {
        for black in [0, 6, 16] {
            let gray: Vec<_> = image
                .iter()
                .map(|v| ((u16::from(*v) * percent / 100) as u8).saturating_add(black))
                .collect();
            let got = recognize(&gray, |_| panic!(), &mut String::new()).unwrap();
            let expected = if percent >= 80 {
                Screen::Title
            } else {
                Screen::DimTitle
            };
            assert_eq!(got, expected, "{percent}% 黑电平 {black}");
        }
    }
}

// H15：从选人后或片头启动时，只有四面黑边和完整星带同帧出现才允许跳过。
// 亮度覆盖预览与直采两种色阶，普通蓝色页面、黑屏和亮框均不授权。
#[test]
fn intro_needs_the_letterbox_and_stars() {
    for (dark, blue) in [(0, 35), (6, 45), (16, 55)] {
        let mut page = vec![dark; 320 * 180];
        let identify = |gray: &[u8]| recognize(gray, |_| panic!(), &mut String::new()).unwrap();
        for row in page.chunks_exact_mut(320).skip(36).take(104) {
            row[30..290].fill(blue);
        }
        assert_eq!(identify(&page), Screen::Unknown);
        for x in [100, 145, 219, 253, 267] {
            for y in 80..85 {
                page[y * 320 + x..y * 320 + x + 5].fill(230);
            }
        }
        assert_eq!(identify(&page), Screen::Intro);
        for row in page.chunks_exact_mut(320).take(20) {
            row.fill(blue);
        }
        assert_eq!(identify(&page), Screen::Unknown);
    }
}

// H09：直采中相同弹窗的两种边框动画。只保留提示文字、关闭区域和取消上沿的灰度。
#[test]
fn captured_close_requires_right_focus() {
    let data = include_bytes!("../../../tests/fixtures/close-dialog.bin");
    assert_eq!(data.len(), 2 * (83 * 19 * 2 + 72));
    let regions = [(139, 70, 83, 19), (155, 104, 83, 19), (74, 116, 72, 1)];
    for (phase, frame) in data.chunks_exact(83 * 19 * 2 + 72).enumerate() {
        let mut original = vec![0; 320 * 180];
        let mut pixels = frame.iter().copied();
        for (x, y, w, h) in regions {
            for row in y..y + h {
                for v in &mut original[row * 320 + x..row * 320 + x + w] {
                    *v = pixels.next().unwrap();
                }
            }
        }
        for offset in [0, -3, 3, -40] {
            let mut gray: Vec<_> = original
                .iter()
                .map(|v| v.saturating_add_signed(offset))
                .collect();
            let screen = |g: &[u8]| recognize(g, |_| panic!(), &mut String::new()).unwrap();
            let expected = if offset == -40 {
                Screen::Unknown
            } else {
                Screen::Close
            };
            assert_eq!(screen(&gray), expected, "动画 {phase} 亮度 {offset}");
            // 取消也高亮、只选取消、都没选，均不能确认关闭。
            let left = 116 * 320 + 74;
            let right = 116 * 320 + 164;
            gray.copy_within(right..right + 72, left);
            assert_eq!(screen(&gray), Screen::Unknown);
            gray[right..right + 72].fill(243);
            assert_eq!(screen(&gray), Screen::Unknown);
            gray[left..left + 72].fill(243);
            assert_eq!(screen(&gray), Screen::Unknown);
        }
    }
}

// 同一个源像素按原灰度和视频范围拉伸后的灰度分别回放。
fn full_range(v: u8) -> u8 {
    ((i32::from(v) - 16) * 255 / 219).clamp(0, 255) as u8
}

#[test]
fn user_prompt_requires_foreground_and_ready_hint() {
    for expanded in [true, false] {
        for present in [true, false] {
            let mut gray = fixture(if present {
                &["user", "ready"]
            } else {
                &["user"]
            });
            if expanded {
                gray.iter_mut().for_each(|v| *v = full_range(*v));
            }
            // 淡入早期的白色遮罩保留文字轮廓，但反差不足以确认选人。
            let veil: Vec<_> = gray.iter().map(|v| 127 + v / 2).collect();
            assert_eq!(
                recognize(&veil, |_| panic!(), &mut String::new()),
                Ok(Screen::Unknown)
            );
            for fade in [0, 1, 2, 3, 32, 80] {
                let image: Vec<_> = gray.iter().map(|v| v.saturating_sub(fade)).collect();
                let got = recognize(&image, |_| panic!(), &mut String::new()).unwrap();
                assert_eq!(
                    got == Screen::User,
                    present && fade <= 3,
                    "拉伸 {expanded} 提示 {present} 暗化 {fade}"
                );
            }
        }
    }
}

#[test]
fn options_cursor_is_unique_in_both_luma_ranges() {
    let mut page = fixture(&["options", "speed", "scene", "sound", "buttons", "cancel"]);
    for expanded in [true, false] {
        for mask in 0u8..128 {
            for row in 0..7 {
                let level = if mask & (1 << row) != 0 { 254 } else { 226 };
                for y in 68 + row * 14..74 + row * 14 {
                    page[y * 320 + 140..y * 320 + 160].fill(level);
                }
            }
            let mut gray = page.clone();
            if expanded {
                gray.iter_mut().for_each(|v| *v = full_range(*v));
            }
            let got = recognize(
                &gray,
                |name| {
                    Ok(if OPTIONS.iter().any(|group| name == group[0]) {
                        95
                    } else {
                        0
                    })
                },
                &mut String::new(),
            );
            if mask.count_ones() == 1 {
                assert_eq!(
                    got,
                    Ok(Screen::Options(mask.trailing_zeros() as u8, [0; 4])),
                    "拉伸 {expanded} 掩码 {mask}"
                );
            } else if mask == 0 || mask == 127 {
                // 七行等亮时没有可辨的光标，多行相对背景同时高亮才属于歧义。
                assert_eq!(got, Ok(Screen::Unknown));
            } else {
                assert!(got.is_err(), "拉伸 {expanded} 掩码 {mask}");
            }
        }
    }
}

const LEAF: Look = Look {
    console: Console::Switch2,
    leaf_green: true,
    no_pokedex: false,
    safari: false,
};
const FIRST: Look = Look {
    console: Console::Switch,
    leaf_green: false,
    no_pokedex: false,
    safari: false,
};

/// 把名称栏左右翻转，当作另一个游戏名：同样的底色和字体，笔画位置不同。
fn other_title(mut gray: Vec<u8>) -> Vec<u8> {
    for row in 38..48 {
        gray[row * 320 + 4..row * 320 + 116].reverse();
    }
    gray
}

fn dimmed(gray: &[u8], percent: u16) -> Vec<u8> {
    gray.iter()
        .map(|&v| (u16::from(v) * percent / 100) as u8)
        .collect()
}

// #104：叶绿不拿火红的游戏名和标题比对。HOME 只要名称栏有字就认，标题一律认不出。
// 其余条件不放宽：缺图标、缺按键提示、名称栏空白或标签不符时仍等待。火红照旧只认自己的游戏名。
#[test]
fn leaf_green_reads_home_without_the_fire_red_title() {
    let label = |playing: i32, wrong: i32| {
        move |name: &str| {
            Ok(match name {
                "主页_NS2" => 100,
                "正确退出_NS2" => playing,
                "错误退出_NS2" => wrong,
                _ => 0,
            })
        }
    };
    let see = |look, gray: &[u8], playing, wrong| {
        recognize_as(look, gray, label(playing, wrong), &mut String::new()).unwrap()
    };
    for (prompt, playing, shown) in [("play", 100, Screen::Playing), ("ready", 0, Screen::Closed)] {
        let fire = fixture(&["home", "online", prompt]);
        let leaf = other_title(fire.clone());
        assert_eq!(see(LEAF, &leaf, playing, 0), shown);
        assert_eq!(see(Look::default(), &leaf, playing, 0), Screen::Unknown);
        assert_eq!(see(Look::default(), &fire, playing, 0), shown);
        // 选中的是火红时也认，不核对版本。
        assert_eq!(see(LEAF, &fire, playing, 0), shown);
        assert_eq!(see(LEAF, &leaf, playing, 100), Screen::Unknown);
        assert_eq!(see(LEAF, &dimmed(&leaf, 25), playing, 0), Screen::DimHome);
        assert_eq!(see(LEAF, &dimmed(&leaf, 60), playing, 0), Screen::Unknown);
        let mut blank = leaf.clone();
        for row in 38..48 {
            blank[row * 320 + 4..row * 320 + 116].fill(236);
        }
        assert_eq!(see(LEAF, &blank, playing, 0), Screen::Unknown);
        for missing in ["online", prompt] {
            let names: Vec<_> = ["home", "online", prompt]
                .into_iter()
                .filter(|name| *name != missing)
                .collect();
            let gray = other_title(fixture(&names));
            assert_eq!(see(LEAF, &gray, playing, 0), Screen::Unknown, "{missing}");
        }
    }
    let title = fixture(&["title", "press"]);
    for percent in [25, 100] {
        let gray = dimmed(&title, percent);
        assert_eq!(see(LEAF, &gray, 0, 0), Screen::Unknown);
        assert_ne!(see(Look::default(), &gray, 0, 0), Screen::Unknown);
    }
}

// #104：Switch 1 的 HOME 只按图库标签认，门槛与 Switch 2 相同，变暗另看图标亮度。
// Switch 2 的七块样本就算出现在画面上也不算数。
#[test]
fn switch_1_reads_home_from_its_own_labels_only() {
    let scene = |icon: u8| {
        let mut gray = vec![icon.saturating_add(90); 320 * 180];
        let [x, y, w, h] = SWITCH_1_ICON;
        for row in y..y + h {
            gray[row * 320 + x..row * 320 + x + w].fill(icon);
        }
        gray
    };
    let see = |gray: &[u8], scores: [i32; 6]| {
        let score = |name: &str| {
            let names = [
                "主页",
                "正确退出",
                "HOME_BUFFER正确退出",
                "错误退出",
                "正在关闭",
                "正在关闭_暗",
            ];
            let at = names.iter().position(|own| *own == name);
            Ok(scores[at.unwrap_or_else(|| panic!("不应使用 {name}"))])
        };
        recognize_as(FIRST, gray, score, &mut String::new()).unwrap()
    };
    let lit = scene(143);
    for (scores, shown) in [
        ([100, 100, 40, 0, 0, 0], Screen::Playing),
        ([95, 40, 95, 89, 94, 94], Screen::Playing),
        ([100, 40, 40, 0, 0, 0], Screen::Closed),
        ([100, 89, 89, 89, 94, 94], Screen::Closed),
        // 分数在两个门槛之间不下结论。
        ([100, 90, 40, 0, 0, 0], Screen::Unknown),
        ([100, 94, 94, 0, 0, 0], Screen::Unknown),
        // 错误退出、正在关闭时不算到位。
        ([100, 100, 40, 90, 0, 0], Screen::Unknown),
        ([100, 40, 40, 90, 0, 0], Screen::Unknown),
        ([100, 40, 40, 0, 95, 0], Screen::Unknown),
        ([100, 40, 40, 0, 0, 95], Screen::Unknown),
        ([94, 100, 100, 0, 0, 0], Screen::Unknown),
    ] {
        assert_eq!(see(&lit, scores), shown, "{scores:?}");
    }
    // 待机时整屏约为原亮度的五分之一，视频范围又抬高 16。
    for icon in [143 / 5, 143 / 5 + 16, 60] {
        for playing in [100, 40] {
            let got = see(&scene(icon), [100, playing, 40, 0, 0, 0]);
            assert_eq!(got, Screen::DimHome, "{icon}");
        }
    }
    let names: Vec<_> = PATCHES[..7].iter().map(|patch| patch.0).collect();
    for shown in [&names[..], &["user", "ready"], &["home", "online", "play"]] {
        assert_eq!(see(&fixture(shown), [0; 6]), Screen::Unknown, "{shown:?}");
    }
    // 游戏内的画面两种主机相同，标题照常核对火红。
    let title = fixture(&["title", "press"]);
    assert_eq!(see(&title, [0; 6]), Screen::Title);
}

// #104：没有图鉴时主菜单上移，领取御三家之前两行、之后一行。光标按实际显示的行数，菜单以外的画面不算。
// 平时的七行菜单不认，说明存档不符合准备要求。有图鉴的存档不受影响，上移的菜单也不认。
#[test]
fn menus_without_a_pokedex_are_read_from_shifted_rows() {
    let starter = Look {
        no_pokedex: true,
        ..Look::default()
    };
    let see = |look, gray: &[u8]| recognize_as(look, gray, |_| Ok(0), &mut String::new());
    for hidden in 0..=3usize {
        let base = fixture(&["bag", "option"]);
        // 窗口以外是地图，明暗不定，不能当成光标。
        let mut menu: Vec<u8> = (0..320 * 180).map(|i| 90 + (i % 97) as u8).collect();
        let rows = 7 - hidden;
        for y in 4..14 + 16 * rows {
            menu[y * 320 + 216..y * 320 + 300].fill(248);
        }
        for (name, x, y, w, h) in PATCHES {
            if matches!(name, "bag" | "option") && y >= 16 * hidden {
                for row in y..y + h {
                    let to = (row - 16 * hidden) * 320 + x;
                    menu[to..to + w].copy_from_slice(&base[row * 320 + x..row * 320 + x + w]);
                }
            }
        }
        for row in 0..rows {
            let mut gray = menu.clone();
            for y in 12 + 16 * row..21 + 16 * row {
                gray[y * 320 + 222..y * 320 + 230].fill(120);
            }
            let cursor = Ok(Screen::Menu(row as u8));
            // 领取之后的菜单另有名称，OPTION 不在同一行。
            let starters = if hidden == 1 {
                Ok(Screen::Claimed(row as u8))
            } else {
                cursor.clone()
            };
            let (usual, shifted) = (see(Look::default(), &gray), see(starter, &gray));
            if hidden == 0 {
                assert_eq!((usual, shifted), (cursor, Ok(Screen::Unknown)), "{row}");
            } else if hidden < 3 {
                assert_eq!(
                    (usual, shifted),
                    (Ok(Screen::Unknown), starters),
                    "{hidden} {row}"
                );
            } else {
                assert_eq!((usual, shifted), (Ok(Screen::Unknown), Ok(Screen::Unknown)));
            }
        }
    }
}

// Issue #43 / R.5：狩猎地带的主菜单首行是 RETIRE，BAG 从第三行移到第四行，OPTION 仍在第六行。
// 狩猎地带的路线两种都认，因为首轮检查在园外。其余路线只认平时的，园内的菜单照旧认不出。
#[test]
fn the_safari_menu_is_read_only_on_safari_routes() {
    let safari = Look {
        safari: true,
        ..Look::default()
    };
    let menu = |look, bag_row: usize, cursor: usize| {
        let mut gray = fixture(&["option"]);
        let bag = fixture(&["bag"]);
        for y in 0..15 {
            let (from, to) = ((42 + y) * 320, (10 + 16 * bag_row + y) * 320);
            gray[to + 229..to + 253].copy_from_slice(&bag[from + 229..from + 253]);
        }
        for y in 8..128 {
            gray[y * 320 + 220..y * 320 + 229].fill(255);
        }
        for y in 0..9 {
            gray[(12 + 16 * cursor + y) * 320 + 222..][..5].fill(60);
        }
        recognize_as(look, &gray, |_| panic!(), &mut String::new()).unwrap()
    };
    for cursor in 0..7 {
        let shown = Screen::Menu(cursor as u8);
        assert_eq!(menu(Look::default(), 2, cursor), shown);
        assert_eq!(menu(Look::default(), 3, cursor), Screen::Unknown);
        assert_eq!(menu(safari, 2, cursor), shown);
        assert_eq!(menu(safari, 3, cursor), shown);
        for row in [1, 4] {
            assert_eq!(menu(safari, row, cursor), Screen::Unknown, "{row}");
        }
    }
}
