use super::{OPTIONS, Screen, fixture, recognize, tv_screen};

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

// Issue #43 / R.5：狩猎地带的主菜单首行是 RETIRE，BAG 从第三行移到第四行，OPTION 仍在第六行。
// 平常的主菜单照常认出光标，狩猎地带的认不出，所以那里的路线写明缺图，不能运行。
// 补上识别后先改这里，再去掉路线表里的原因。
#[test]
fn the_safari_menu_is_not_recognized_yet() {
    let menu = |bag_row: usize, cursor: usize| {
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
        recognize(&gray, |_| panic!(), &mut String::new()).unwrap()
    };
    for cursor in 0..7 {
        assert_eq!(menu(2, cursor), Screen::Menu(cursor as u8));
        assert_eq!(menu(3, cursor), Screen::Unknown);
    }
}
