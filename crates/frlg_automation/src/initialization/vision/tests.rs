use super::{OPTIONS, Screen, fixture, recognize};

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
