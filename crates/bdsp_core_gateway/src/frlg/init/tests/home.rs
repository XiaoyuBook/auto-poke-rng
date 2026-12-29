use super::*;

#[test]
fn fr80_home_timeout_diagnoses_levels_and_shift_without_authorizing_keys() {
    let dir = tempfile::tempdir().unwrap();
    let gateway = CoreGateway::new(crate::GatewayOptions::new(
        dir.path(),
        dir.path().join("scripts"),
    ))
    .unwrap();
    let token = arbiter::CancelSource::new().token();
    let gate = RunGate::new(&token, &|| Ok(()));
    for prompt in ["play", "ready"] {
        let original = vision::fixture(&["home", "online", prompt]);
        for (dx, dy, expected) in [
            (0, 0, "色阶"),
            (-3, 0, "缩放"),
            (3, 0, "缩放"),
            (0, -3, "缩放"),
            (0, 3, "缩放"),
        ] {
            let pixels = (0..1920 * 1080)
                .map(|i: i32| {
                    let x = (i % 1920 - dx).clamp(0, 1919) as usize;
                    let y = (i / 1920 - dy).clamp(0, 1079) as usize;
                    let value = original[y / 6 * 320 + x / 6];
                    if dx == 0 && dy == 0 {
                        (16 + u16::from(value) * 219 / 255) as u8
                    } else {
                        value
                    }
                })
                .collect();
            let video = crate::frlg::VideoWatch::default();
            let port = Port {
                gateway: &gateway,
                generation: 1,
                gate: &gate,
                sink: &mut Offline,
                look: Look::default(),
                templates: &Templates::new(),
                debug: false,
                video: &video,
                frame: Some(Arc::new(gray_frame(1, pixels))),
                map: None,
                scores: String::new(),
            };
            let frame = port.frame.as_ref().unwrap();
            let screen = recognize(
                frame_image(frame).unwrap(),
                port.templates,
                None,
                &mut String::new(),
                true,
                || Ok(()),
            )
            .unwrap();
            assert_eq!(screen, Screen::Unknown, "{prompt} {dx} {dy}");
            port.fail("第 0 轮等待 HOME 超时");
            let error = &video.0.get().unwrap().reason;
            assert!(error.contains(expected), "{prompt} {dx} {dy} {error}");
        }
    }
}

// #45：HOME 上选中的不是火红时认不出页面，不会发键，超时后要说明可能选错了游戏。
// 选中的就是火红时不能这样说。
#[test]
fn home_timeout_names_a_different_game() {
    let dir = tempfile::tempdir().unwrap();
    let gateway = CoreGateway::new(crate::GatewayOptions::new(
        dir.path(),
        dir.path().join("scripts"),
    ))
    .unwrap();
    let token = arbiter::CancelSource::new().token();
    let gate = RunGate::new(&token, &|| Ok(()));
    for prompt in ["play", "ready"] {
        let fire = vision::fixture(&["home", "online", prompt]);
        // 名称栏左右翻转，当作另一个名称：同样的底色和字体，笔画位置不同。
        let mut other = fire.clone();
        for row in 38..48 {
            other[row * 320 + 4..row * 320 + 116].reverse();
        }
        let mut blank = fire.clone();
        for row in 38..48 {
            blank[row * 320 + 4..row * 320 + 116].fill(236);
        }
        for (gray, reason, hinted) in [
            (&other, "第 0 轮等待 HOME 超时", true),
            (&other, "视频断开", false),
            (&fire, "第 0 轮等待 HOME 超时", false),
            (&blank, "第 0 轮等待 HOME 超时", false),
        ] {
            let pixels = (0..1920 * 1080)
                .map(|i: usize| gray[i / 1920 / 6 * 320 + i % 1920 / 6])
                .collect();
            let video = crate::frlg::VideoWatch::default();
            let port = Port {
                gateway: &gateway,
                generation: 1,
                gate: &gate,
                sink: &mut Offline,
                look: Look::default(),
                templates: &Templates::new(),
                debug: false,
                video: &video,
                frame: Some(Arc::new(gray_frame(1, pixels))),
                map: None,
                scores: String::new(),
            };
            if !std::ptr::eq(gray, &fire) {
                let view = frame_image(port.frame.as_ref().unwrap()).unwrap();
                let screen =
                    recognize(view, port.templates, None, &mut String::new(), true, || {
                        Ok(())
                    });
                assert_eq!(screen.unwrap(), Screen::Unknown, "{prompt}");
            }
            port.fail(reason);
            let error = &video.0.get().unwrap().reason;
            assert_eq!(error.contains("不是英文火红"), hinted, "{prompt} {error}");
        }
    }
}

// #46：存档选了 Switch 2，HOME 却是 Switch 1 的。认不出页面，不发键，超时后说明机型选错。
// 图标用素材包里两种主机各自的图，按各自的位置贴到浅色桌面上。另加视频色阶、偏移 3 像素和变暗：
// Switch 1 的照样提示，Switch 2 的都不能误报。
#[test]
fn home_timeout_names_the_wrong_console() {
    let dir = tempfile::tempdir().unwrap();
    let gateway = CoreGateway::new(crate::GatewayOptions::new(
        dir.path(),
        dir.path().join("scripts"),
    ))
    .unwrap();
    let token = arbiter::CancelSource::new().token();
    let gate = RunGate::new(&token, &|| Ok(()));
    let images = crate::frlg::images::Images::embedded().unwrap();
    let templates: Templates = vision::labels(Console::Switch2)
        .chain([vision::home_label(Console::Switch)])
        .map(|key| (key, images.template(key).unwrap()))
        .collect();
    #[derive(Clone, Copy, Debug)]
    enum Capture {
        Plain,
        Levels,
        Shift(i32, i32),
        Dim,
    }
    let desktop = |console: Option<Console>, capture: Capture| {
        let (dx, dy) = match capture {
            Capture::Shift(dx, dy) => (dx, dy),
            _ => (0, 0),
        };
        let mut pixels = vec![235u8; 1920 * 1080 * 4];
        if let Some(console) = console {
            let icon = &templates[vision::home_label(console)];
            let (width, range) = (icon.image.width() as usize, icon.range);
            for (row, line) in icon.image.bytes().chunks_exact(width * 4).enumerate() {
                let x = (range.x as i32 + 4 + dx) as usize;
                let y = (range.y as i32 + 4 + dy) as usize + row;
                let at = (y * 1920 + x) * 4;
                pixels[at..at + width * 4].copy_from_slice(line);
            }
        }
        for pixel in pixels.chunks_exact_mut(4) {
            for value in &mut pixel[..3] {
                *value = match capture {
                    Capture::Levels => (16 + u16::from(*value) * 219 / 255) as u8,
                    Capture::Dim => *value / 2,
                    Capture::Plain | Capture::Shift(..) => *value,
                };
            }
            pixel[3] = 255;
        }
        let mut frame = gray_frame(1, Vec::new());
        frame.pixel_format = PixelFormat::Rgba8;
        frame.planes[0].stride = 1920 * 4;
        frame.bytes = Arc::new(pixels);
        frame
    };
    let timeout = "第 0 轮等待 HOME 超时";
    let captures = [
        Capture::Plain,
        Capture::Levels,
        Capture::Shift(3, 0),
        Capture::Shift(-3, 0),
        Capture::Shift(0, 3),
        Capture::Shift(0, -3),
        Capture::Dim,
    ];
    let mut scenes = vec![
        (Some(Console::Switch), Capture::Plain, "视频断开", false),
        (None, Capture::Plain, timeout, false),
    ];
    for capture in captures {
        scenes.push((Some(Console::Switch), capture, timeout, true));
        scenes.push((Some(Console::Switch2), capture, timeout, false));
    }
    for (console, capture, reason, hinted) in scenes {
        let video = crate::frlg::VideoWatch::default();
        let port = Port {
            gateway: &gateway,
            generation: 1,
            gate: &gate,
            sink: &mut Offline,
            look: Look::default(),
            templates: &templates,
            debug: false,
            video: &video,
            frame: Some(Arc::new(desktop(console, capture))),
            map: None,
            scores: String::new(),
        };
        let view = frame_image(port.frame.as_ref().unwrap()).unwrap();
        for home_only in [true, false] {
            let mut log = String::new();
            let screen = recognize(view, &templates, None, &mut log, home_only, || Ok(())).unwrap();
            assert_eq!(screen, Screen::Unknown, "{console:?} {capture:?} {log}");
        }
        port.fail(reason);
        let error = &video.0.get().unwrap().reason;
        assert_eq!(
            error.contains("像是 Switch 1"),
            hinted,
            "{console:?} {capture:?} {error}"
        );
    }
    // #104：反过来，存档选了 Switch 1、HOME 却是 Switch 2 的，同样只在超时后说明。
    for (console, hinted) in [(Console::Switch2, true), (Console::Switch, false)] {
        let video = crate::frlg::VideoWatch::default();
        let port = Port {
            gateway: &gateway,
            generation: 1,
            gate: &gate,
            sink: &mut Offline,
            look: Look {
                console: Console::Switch,
                ..Look::default()
            },
            templates: &templates,
            debug: false,
            video: &video,
            frame: Some(Arc::new(desktop(Some(console), Capture::Plain))),
            map: None,
            scores: String::new(),
        };
        port.fail(timeout);
        let error = &video.0.get().unwrap().reason;
        assert_eq!(
            error.contains("像是 Switch 2"),
            hinted,
            "{console:?} {error}"
        );
        assert!(!error.contains("不是英文火红"), "{error}");
    }
}

// #104：把内置的 Switch 1 标签贴到各自的位置，经真实匹配器认出 HOME 的三种状态和待机。
// 只核对图片、区域、阈值和底色彼此相容，真实画面要等实机确认。
#[test]
fn switch_1_home_is_read_from_the_embedded_labels() {
    use frlg_automation::builtin_images::find_label;
    let images = crate::frlg::images::Images::embedded().unwrap();
    let templates: Templates = vision::labels(Console::Switch)
        .map(|key| (key, images.template(key).unwrap()))
        .collect();
    let look = Look {
        console: Console::Switch,
        ..Look::default()
    };
    // `offset` 是图标在识别区域里的偏移，`percent` 是亮度，`black` 是黑电平。
    let see = |labels: &[&str], base: u8, offset: usize, percent: u16, black: u16| {
        let scale = |value: u8| (u16::from(value) * percent / 100 + black).min(255) as u8;
        let mut pixels = vec![scale(base); 1920 * 1080 * 4];
        for name in labels {
            let label = find_label(name).unwrap();
            let image = vision_ops::pixel::decode_image(label.bytes).unwrap();
            let width = image.width() as usize * 4;
            let [x, y, w, h] = label.area.map(|v| v as usize);
            let spare = (w - image.width() as usize, h - image.height() as usize);
            let (x, y) = (x + offset.min(spare.0), y + offset.min(spare.1));
            for (row, line) in image.bytes().chunks_exact(width).enumerate() {
                let at = ((y + row) * 1920 + x) * 4;
                let to = pixels[at..at + width].iter_mut();
                to.zip(line).for_each(|(to, from)| *to = scale(*from));
            }
        }
        let mut frame = gray_frame(1, Vec::new());
        frame.pixel_format = PixelFormat::Rgba8;
        frame.planes[0].stride = 1920 * 4;
        frame.bytes = Arc::new(pixels);
        let mut log = String::new();
        let view = frame_image(&frame).unwrap();
        let screen = recognize_as(look, view, &templates, None, &mut log, true, || Ok(()));
        (screen.unwrap(), log)
    };
    for (base, offset, percent, black) in [(235, 4, 100, 0), (250, 0, 86, 16), (235, 8, 86, 16)] {
        for (labels, expected) in [
            (&["主页", "正确退出"][..], Screen::Playing),
            (&["主页", "HOME_BUFFER正确退出"], Screen::Playing),
            (&["主页"], Screen::Closed),
            (&["主页", "正在关闭"], Screen::Unknown),
            (&["主页", "正在关闭_暗"], Screen::Unknown),
            (&["主页", "正确退出", "错误退出"], Screen::Unknown),
            (&["正确退出"], Screen::Unknown),
            (&[], Screen::Unknown),
        ] {
            let (screen, log) = see(labels, base, offset, percent, black);
            assert_eq!(
                screen, expected,
                "{labels:?} {base} {offset} {percent}{log}"
            );
        }
    }
    for labels in [&["主页", "正确退出"][..], &["主页"]] {
        let (screen, log) = see(labels, 235, 4, 22, 0);
        assert_eq!(screen, Screen::DimHome, "{labels:?}{log}");
    }
}
