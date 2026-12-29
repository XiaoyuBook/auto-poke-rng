mod frames;
mod home;

use super::*;
use video_hub::{PixelFormat, PlaneLayout};

/// 与参照的差别只有左上角的地名牌。淡入淡出也会改变左上角，但同时压暗其余各格：最后一级
/// （原亮度的 15/16）已让常见亮度差 6 以上，而盖着地名牌的静止地图只剩 1～2 级采集误差。
fn only_nameplate_differs(map: &LumaGrid, frame: &LumaGrid) -> bool {
    map.nameplate_differs(frame) && map.compare(frame).max_cell_diff <= 2
}

// 实录回放放行地名牌遮挡的帧，不能连带放行淡入。最后一级淡入仍在 8 级容差内，会被认成地图。
#[test]
fn the_nameplate_exception_rejects_fades() {
    let cells = |scale: u16, corner: u8| {
        LumaGrid::from_cells(std::array::from_fn(|i| {
            let plate = frlg_automation::map_reference::is_excluded_cell(i % 15, i / 15);
            let full = if plate { corner } else { [100, 118][i % 2] };
            (u16::from(full) * scale / 16) as u8
        }))
    };
    let map = cells(16, 160);
    assert!(only_nameplate_differs(&map, &cells(16, 240)));
    assert!(!only_nameplate_differs(&map, &map));
    let fade = cells(15, 160);
    assert!(map.compare(&fade).is_map() && map.nameplate_differs(&fade));
    for corner in [160, 240] {
        for scale in 0..16 {
            assert!(
                !only_nameplate_differs(&map, &cells(scale, corner)),
                "{scale}/16"
            );
        }
    }
}

#[test]
fn recorded_package_and_frames() {
    use Screen::*;
    use vision_ops::pixel::{PixelFormat, Plane, decode_image};
    let Some(dir) = std::env::var_os("FRLG_INIT_FIXTURES").map(PathBuf::from) else {
        eprintln!("缺少 FRLG_INIT_FIXTURES，跳过实录素材回放");
        return;
    };
    let images = super::super::images::Images::embedded().unwrap();
    let templates: Templates = vision::labels(Console::Switch2)
        .map(|key| Ok((key, images.template(key)?)))
        .collect::<Result<_, String>>()
        .unwrap();
    let grid = |gray: &[u8]| LumaGrid::from_gray(gray, 320, 180).unwrap();
    // 直采和预览各取自己的一张静止地图作参照，逐帧核对淡入、开菜单、滚动等相邻反例。
    // 地名牌不参与比对：不在清单里却相符的帧，只能是其余画面全亮、左上角被地名牌盖住的地图。
    let check_map = |source: &str, i: usize, map: &LumaGrid, gray: &[u8], expected: bool| {
        for shift in [-1, 0, 1] {
            let shifted = gray
                .iter()
                .map(|v| v.saturating_add_signed(shift))
                .collect::<Vec<_>>();
            let mut scores = String::new();
            let got = vision::recognize(&shifted, |_| Ok(0), &mut scores)
                .and_then(|page| vision::with_map(page, Some(map), || Ok(grid(&shifted))));
            let plate = only_nameplate_differs(map, &grid(gray));
            assert!(
                (got == Ok(Map)) == expected || !expected && plate,
                "{source}{i} 偏移={shift} {got:?} {scores}"
            );
        }
    };
    let raw = std::fs::read(dir.join("gray320.raw")).unwrap();
    assert_eq!(raw.len(), 3130 * 320 * 180);
    let map = grid(&raw[1650 * 320 * 180..][..320 * 180]);
    for (i, gray) in raw.chunks_exact(320 * 180).enumerate() {
        // H12：两次启动标识可以重叠，四行文字完全亮起的任一帧都能授时。
        if (625..=720).contains(&i) || !(590..=750).contains(&i) {
            assert_eq!(
                vision::copyright(gray),
                (625..=720).contains(&i),
                "版权 F{i}"
            );
        }
        check_map(
            "F",
            i,
            &map,
            gray,
            matches!(i,1621..=1660|1663..=1677|2925..=3129),
        );
    }
    println!("直采 3130 帧，静止地图 260 帧");
    // 相邻稳定帧序号不同也要放行。退包后转地图、OPTION 转 SAVE 须丢弃依据。
    let mut samples = BTreeMap::new();
    let mut errors = vec![];
    let open = |i: usize| {
        let file = format!("frames/s{}/{:03}.png", i / 65, i % 65 + 1);
        decode_image(&std::fs::read(dir.join(file)).unwrap()).unwrap()
    };
    let map = grid(open(137).resize_box(320, 180).unwrap().to_gray().bytes());
    for i in 0..260 {
        let expected = match i {
            15..=19 => Playing,
            21..=22 => Close,
            27..=31 => Closed,
            33..=37 => User,
            66..=69 => Intro,
            80..=85 | 88..=92 => Title,
            99..=102 => Continue,
            107..=112 | 117..=121 | 126 | 133 => Recap,
            135..=139 | 244..=259 => Map,
            140..=145 => Menu(0),
            146..=157 => Menu(1),
            158..=161 | 193 => Menu(2),
            167..=171 => Items,
            174..=179 => Keys,
            194..=195 => Menu(3),
            196..=197 => Menu(4),
            198..=199 | 242..=243 => Menu(5),
            206..=224 => Options(0, [0; 4]),
            225..=236 => Options(1 + ((i - 225) / 2) as u8, [0; 4]),
            _ => Unknown,
        };
        let image = open(i);
        let view = ImageView::new(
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
        .unwrap();
        let mut log = String::new();
        let got = recognize(view, &templates, Some(&map), &mut log, false, || Ok(())).unwrap();
        if matches!(
            expected,
            Intro | Title | Continue | Recap | Map | Items | Keys
        ) {
            assert_eq!(
                recognize(view, &templates, None, &mut String::new(), true, || Ok(())).unwrap(),
                InGame,
                "P{i} 应有游戏画幅"
            );
        }
        let gray = image.resize_box(320, 180).unwrap().to_gray();
        if (51..=59).contains(&i) || !(49..=62).contains(&i) {
            assert_eq!(
                vision::copyright(gray.bytes()),
                (51..=59).contains(&i),
                "版权 P{i}"
            );
        }
        check_map("P", i, &map, gray.bytes(), expected == Map);
        let plate =
            expected == Unknown && got == Map && only_nameplate_differs(&map, &grid(gray.bytes()));
        if got != expected && !plate {
            if errors.len() < 4 {
                println!("P{i} {log}");
            }
            errors.push((i, expected, got));
        }
        if matches!(i, 193 | 196 | 198 | 199 | 244) {
            samples.insert(
                i,
                RawFrame {
                    source_id: "实录".into(),
                    frame_id: i as u64,
                    frame_seq: i as u64,
                    video_generation: 1,
                    captured_at_ms: i as u64,
                    width: 1920,
                    height: 1080,
                    pixel_format: video_hub::PixelFormat::Rgba8,
                    planes: vec![video_hub::PlaneLayout {
                        offset: 0,
                        stride: 1920 * 4,
                    }],
                    bytes: Arc::new(image.into_bytes()),
                },
            );
        }
    }
    assert!(same_regions(Look::default(), Menu(5), &samples[&198], &samples[&199]).unwrap());
    assert!(!same_regions(Look::default(), Menu(5), &samples[&198], &samples[&196]).unwrap());
    assert!(!same_regions(Look::default(), Menu(2), &samples[&193], &samples[&244]).unwrap());
    assert!(errors.is_empty(), "{errors:?}");
    // 软件预览经过缩放，只核验退包黑屏、菜单和地图，不能用于 1080p 包内标签。
    println!("PNG 260 帧，静止地图 21 帧");
    for (prefix, count) in [("all", 124), ("tail", 300)] {
        let preview = |i: usize| {
            let image = decode_image(
                &std::fs::read(dir.join(format!("fail/{prefix}_{i:04}.jpg"))).unwrap(),
            )
            .unwrap();
            let view = ImageView::new(
                image.bytes(),
                image.width(),
                image.height(),
                PixelFormat::Rgba8,
                Plane {
                    offset: 0,
                    stride: image.width() as usize * 4,
                },
                None,
            )
            .unwrap();
            let preview = view
                .crop_rgba(Rect {
                    x: 1109,
                    y: 65,
                    width: 1044,
                    height: 587,
                })
                .unwrap();
            preview.resize_box(320, 180).unwrap().to_gray()
        };
        let map = grid(preview(if prefix == "all" { 18 } else { 140 }).bytes());
        for i in 1..=count {
            let gray = preview(i);
            let expected = match prefix {
                "all" => matches!(i, 13..=24 | 109),
                _ => matches!(i,138..=143|147..=148|204..=208),
            };
            check_map(prefix, i, &map, gray.bytes(), expected);
            if prefix != "tail" || !(187..=208).contains(&i) {
                continue;
            }
            let expected = match i {
                187..=195 => Unknown,
                196..=203 => Menu(2),
                _ => Map,
            };
            let mut log = String::new();
            let got = vision::recognize(gray.bytes(), |_| panic!("预览不能读包内标签"), &mut log)
                .and_then(|page| vision::with_map(page, Some(&map), || Ok(grid(gray.bytes()))))
                .unwrap();
            assert_eq!(got, expected, "T{i} {log}");
        }
        println!("{prefix} {count} 帧，静止地图 13 帧");
    }
}

// H10：纯黑和全幅测试卡没有游戏信号；画面出现在 3:2 区域才允许回 HOME。
#[test]
fn intro_layout_requires_visible_content_and_dark_sidebars() {
    for level in [0, 16, 28, 29, 64, 255] {
        let mut gray = vec![level; 320 * 180];
        assert!(!game_visible(&gray));
        for row in gray.chunks_exact_mut(320) {
            row[25..295].fill(35);
        }
        assert_eq!(game_visible(&gray), level <= 28);
    }
}

#[test]
fn map_uses_rgb_even_when_capture_alpha_is_zero() {
    let gray = vision::map_fixture();
    let map = LumaGrid::from_gray(&gray, 320, 180).unwrap();
    for alpha in [255, 0, 1, 127] {
        let mut bytes = Vec::with_capacity(1920 * 1080 * 4);
        for y in 0..1080 {
            for x in 0..1920 {
                let v = gray[y / 6 * 320 + x / 6];
                bytes.extend_from_slice(&[v, v, v, alpha]);
            }
        }
        let view = ImageView::new(
            &bytes,
            1920,
            1080,
            vision_ops::pixel::PixelFormat::Bgra8,
            vision_ops::pixel::Plane {
                offset: 0,
                stride: 1920 * 4,
            },
            None,
        )
        .unwrap();
        assert_eq!(
            recognize(
                view,
                &Templates::new(),
                Some(&map),
                &mut String::new(),
                false,
                || Ok(())
            )
            .unwrap(),
            Screen::Map,
            "alpha={alpha}"
        );
        assert_eq!(luma(view).unwrap(), map, "alpha={alpha}");
    }
}

#[test]
fn cancellation_is_checked_before_analyzing_pixels() {
    let image = [0u8; 4];
    let view = ImageView::new(
        &image,
        1,
        1,
        vision_ops::pixel::PixelFormat::Bgra8,
        vision_ops::pixel::Plane {
            offset: 0,
            stride: 4,
        },
        None,
    )
    .unwrap();
    assert_eq!(
        recognize(
            view,
            &Templates::new(),
            None,
            &mut String::new(),
            false,
            || Err("已超时".into())
        )
        .unwrap_err(),
        "已超时"
    );
}

#[test]
fn cancellation_inside_one_large_label() {
    let data = vec![80u8; 256 * 128 * 4];
    let view = ImageView::new(
        &data,
        256,
        128,
        vision_ops::pixel::PixelFormat::Bgra8,
        vision_ops::pixel::Plane {
            offset: 0,
            stride: 256 * 4,
        },
        None,
    )
    .unwrap();
    let template = Template {
        range: Rect::full(256, 128),
        image: Arc::new(RgbaImage::new(19, 17, vec![80; 19 * 17 * 4]).unwrap()),
        method: SearchMethod::CcoeffNormed,
    };
    let checks = std::cell::Cell::new(0);
    let result = match_template(view, &template, || {
        checks.set(checks.get() + 1);
        if checks.get() == 3 {
            return Err("块内停止".into());
        }
        Ok(())
    });
    assert_eq!(result, Err("块内停止".into()));
}

fn gray_frame(generation: u64, pixels: Vec<u8>) -> RawFrame {
    RawFrame {
        source_id: "旧画面".into(),
        frame_seq: 1,
        frame_id: 1,
        video_generation: generation,
        captured_at_ms: 0,
        width: 1920,
        height: 1080,
        pixel_format: PixelFormat::Gray8,
        planes: vec![PlaneLayout {
            offset: 0,
            stride: 1920,
        }],
        bytes: Arc::new(pixels),
    }
}

#[test]
fn close_rechecks_both_button_edges_before_a() {
    // FRLG-01：只改一条边线时，整个按钮的平均差仍可能小于 4。
    let basis = gray_frame(1, vec![243; 1920 * 1080]);
    for x in [74, 164] {
        for change in [0, 3, 45, 80] {
            let mut next = basis.bytes.as_ref().clone();
            for y in 116 * 6..117 * 6 {
                let start = y * 1920 + x * 6;
                next[start..start + 72 * 6].fill(243 - change);
            }
            let same =
                same_regions(Look::default(), Screen::Close, &basis, &gray_frame(1, next)).unwrap();
            assert_eq!(same, change <= 4, "边线 {x} 灰度差 {change}");
        }
    }
}
