//! FRLG-01：火红／叶绿原生流程的首轮设置检查与内置模板匹配，在工作线程原租约上执行。
use super::{CoreGateway, RunGate, check_label_bytes, clock, frame_image};
use ecs_runtime::{AdapterError, GamepadSink, ScriptInput, StickSide};
use frlg_automation::{
    console::Console,
    initialization::{self, Device, Key, Look, Observation, Screen, vision},
    map_reference::{LearnOutcome, LumaGrid},
};
use std::{collections::BTreeMap, path::PathBuf, sync::Arc, time::Duration};
use table_and_logs::{LogLevel, LogMessage};
use video_hub::{FrameHub, RawFrame};
use vision_ops::{
    image_label::{ExtendedMode, LabelDialect, SearchMethod, match_image_label_in},
    pixel::{ImageView, Rect, RgbaImage, encode_png},
};

// 测试用空设备实现：若在无设备路径上误触发按键，立即返回错误。
#[cfg(test)]
pub(super) struct Offline;

#[cfg(test)]
fn unexpected() -> AdapterError {
    AdapterError {
        code: "PROJECT_FAILED".into(),
        message: "无设备上下文中出现意外控制器操作".into(),
    }
}

#[cfg(test)]
impl GamepadSink for Offline {
    fn apply(&mut self, _: &ScriptInput) -> Result<(), AdapterError> {
        Err(unexpected())
    }
    fn neutral_for_pause(&mut self) -> Result<(), AdapterError> {
        Err(unexpected())
    }
}

pub(super) fn log(gateway: &CoreGateway, text: String) {
    #[cfg(test)]
    super::sim::note(|| format!("日志 {text}"));
    gateway.logs.publish(LogMessage::new(
        crate::wall_ms(),
        LogLevel::Info,
        "frlg",
        text,
    ));
    gateway.sync_logs();
}

#[derive(Clone)]
pub(super) struct Template {
    image: Arc<RgbaImage>,
    range: Rect,
    method: SearchMethod,
}

impl Template {
    pub(super) fn from_label(
        name: &str,
        label: &ecs_assets::ImageLabel,
        raw: Option<&[u8]>,
    ) -> Result<Self, String> {
        let image =
            check_label_bytes(name, label, raw)?.ok_or_else(|| format!("需要图像标签 {name}"))?;
        let method = SearchMethod::try_from(label.search_method as u16)
            .map_err(|_| format!("标签 {name} 方法无效"))?;
        let range = Rect {
            x: label.range_x as u32,
            y: label.range_y as u32,
            width: label.range_width as u32,
            height: label.range_height as u32,
        };
        Ok(Self {
            image: Arc::new(image),
            range,
            method,
        })
    }
}

pub(super) type Templates = BTreeMap<&'static str, Template>;

pub(crate) struct Initialization {
    dir: PathBuf,
    pub(super) look: Look,
    shortcut: u8,
    seed_mode: u8,
    templates: Templates,
    debug: bool,
    #[cfg(test)]
    pub(super) already_at_map: bool,
}

// BGRA 采集卡可能把第四字节留零。缩放与存图均按不透明视频处理，保留原始 RGB。
pub(super) fn opaque(view: ImageView<'_>) -> Result<RgbaImage, vision_ops::pixel::PixelError> {
    let (width, height) = view.dimensions();
    let mut bytes = view.crop_rgba(Rect::full(width, height))?.into_bytes();
    for pixel in bytes.chunks_exact_mut(4) {
        pixel[3] = 255;
    }
    RgbaImage::new(width, height, bytes)
}

pub(super) fn match_template(
    view: ImageView<'_>,
    template: &Template,
    check: impl Fn() -> Result<(), String>,
) -> Result<i32, String> {
    // SPEC-LOCK：按候选左上角分块。保留跨块模板的完整宽高，每块最多比较约四百万个像素。
    // 0.0.3 初始化标签为归一化差值和相关性，适配器均转换为分数越高越好。
    let (w, h) = (template.image.width(), template.image.height());
    let area = template.range;
    let columns = area.width - w + 1;
    let rows = area.height - h + 1;
    let positions = (4_000_000 / (w * h)).max(1);
    let dx = columns.min(positions);
    let dy = positions / dx;
    let mut best = i32::MIN;
    for y in (0..rows).step_by(dy as usize) {
        for x in (0..columns).step_by(dx as usize) {
            check()?;
            let block = Rect {
                x: area.x + x,
                y: area.y + y,
                width: w - 1 + dx.min(columns - x),
                height: h - 1 + dy.min(rows - y),
            };
            let value = match_image_label_in(
                view,
                block,
                &template.image,
                template.method,
                ExtendedMode::Compatible,
                LabelDialect::EasyCon164a,
            )
            .map_err(|e| e.to_string())?
            .ecs_value(template.method)
            .map_err(|e| e.to_string())?;
            best = best.max(value);
        }
    }
    check()?;
    Ok(best)
}

// H28 / FRLG-01：英文火红两侧留黑。首键 HOME 只要求画幅有内容，过滤纯黑和全幅彩条。
fn game_visible(gray: &[u8]) -> bool {
    let mut visible = 0;
    for row in gray.chunks_exact(320) {
        if row[..20].iter().chain(&row[300..]).any(|&v| v > 28) {
            return false;
        }
        // H15：直采星空背景约 45，范围拉伸后约 35，首颗星只有约 200 个亮点。
        visible += row[25..295].iter().filter(|&&v| v > 30).count();
    }
    visible > 320
}

// 初始化与正式开场共享 6:1 缩略图和灰度色阶。
pub(super) fn thumbnail(view: ImageView<'_>) -> Result<vision_ops::pixel::GrayImage, String> {
    opaque(view)
        .and_then(|image| image.resize_box(320, 180))
        .map(|image| image.to_gray())
        .map_err(|e| e.to_string())
}

/// 一帧的地图比对网格。学参照和之后的比对都从 320×180 缩略图计算，口径一致（R.3）。
pub(super) fn luma(view: ImageView<'_>) -> Result<LumaGrid, String> {
    #[cfg(test)]
    if let Some(luma) = super::sim::luma() {
        return Ok(luma);
    }
    grid(&thumbnail(view)?)
}

fn grid(gray: &vision_ops::pixel::GrayImage) -> Result<LumaGrid, String> {
    LumaGrid::from_gray(gray.bytes(), 320, 180).map_err(|e| e.to_string())
}

/// 按英文火红、Switch 2 认画面，见 [`recognize_as`]。
#[cfg(test)]
pub(super) fn recognize(
    view: ImageView<'_>,
    templates: &Templates,
    map: Option<&LumaGrid>,
    scores: &mut String,
    home_only: bool,
    check: impl Fn() -> Result<(), String>,
) -> Result<Screen, String> {
    recognize_as(
        Look::default(),
        view,
        templates,
        map,
        scores,
        home_only,
        check,
    )
}

/// `look` 是本次能认的画面，`map` 是本次运行学到的地图参照，没有就不会返回 `Map`。
pub(super) fn recognize_as(
    look: Look,
    view: ImageView<'_>,
    templates: &Templates,
    map: Option<&LumaGrid>,
    scores: &mut String,
    home_only: bool,
    check: impl Fn() -> Result<(), String>,
) -> Result<Screen, String> {
    check()?;
    #[cfg(test)]
    if let Some(screen) = super::sim::screen(home_only) {
        scores.push_str(" 虚拟画面");
        return vision::with_map(screen, map, || luma(view));
    }
    let gray = thumbnail(view)?;
    check()?;
    // H28：战斗无菜单锚点，背包也可能停在任意行。重开前无需解析游戏内光标与快捷登记。
    if home_only && game_visible(gray.bytes()) {
        scores.push_str(" 已确认游戏画幅");
        return Ok(Screen::InGame);
    }
    // AUT.3：同一张原帧同时求完一组候选，避免移动高亮时混入下一帧。
    let screen = vision::recognize_as(
        look,
        gray.bytes(),
        |name| match_template(view, &templates[name], &check),
        scores,
    )?;
    vision::with_map(screen, map, || grid(&gray))
}

// FRLG-01：关键区域使用 320×180 参考坐标。逐行光标单独比较，不能让背景稀释跳行差异。
// 只抽取区域内每 6 个原始像素中的一个，避免在提交路径重复整页缩放和模板搜索。
fn same_regions(
    look: Look,
    source: Screen,
    basis: &RawFrame,
    current: &RawFrame,
) -> Result<bool, String> {
    use Screen::*;
    let old = frame_image(basis).map_err(|e| e.to_string())?;
    let new = frame_image(current).map_err(|e| e.to_string())?;
    let same = |[x, y, width, height]: [u32; 4]| -> Result<bool, String> {
        let rect = Rect {
            x: x * 6,
            y: y * 6,
            width: width * 6,
            height: height * 6,
        };
        let a = old.crop_gray(rect).map_err(|e| e.to_string())?;
        let b = new.crop_gray(rect).map_err(|e| e.to_string())?;
        let mut difference = 0u32;
        for (l, r) in a.bytes().iter().zip(b.bytes()).step_by(6) {
            difference += u32::from(l.abs_diff(*r));
        }
        Ok(difference <= width * height * 6 * 4)
    };
    // 每一行分别比较，避免第二个箭头或高亮被整列背景稀释。
    for row in 0..7 {
        let cursor = match source {
            Menu(_) | Claimed(_) => [222, 12 + 16 * row, 8, 9],
            Options(..) => [140, 68 + 14 * row, 20, 6],
            _ => break,
        };
        if !same(cursor)? {
            return Ok(false);
        }
    }
    let areas: &[[u32; 4]] = match source {
        // #104：Switch 1 的图标和标志在别的位置。
        DimHome | Playing | Closed if look.console == Console::Switch => &vision::SWITCH_1_REGIONS,
        DimHome => &[[4, 38, 112, 10], [61, 134, 12, 12], [220, 163, 93, 13]],
        Playing | Closed => &[[4, 38, 112, 10], [50, 99, 28, 10], [220, 163, 93, 13]],
        // FRLG-01：边框只占按钮的一小部分。左右上沿各自复核，换边后丢弃本次确认依据。
        Close => &[
            [139, 70, 83, 19],
            [155, 104, 83, 19],
            vision::CLOSE_EDGES[0],
            vision::CLOSE_EDGES[1],
        ],
        User => &[[17, 82, 50, 11], [220, 163, 93, 13], [80, 98, 158, 6]],
        // H15：星星每帧移动，只对比动画上下黑边和不会被星星遮住的蓝底。
        Intro => &[
            [40, 8, 240, 20],
            [36, 40, 248, 12],
            [36, 124, 248, 11],
            [40, 149, 240, 18],
        ],
        DimTitle | Title => &[[86, 62, 78, 36], [76, 139, 98, 10]],
        Continue => &[[54, 13, 59, 15], [54, 81, 52, 16], [54, 117, 60, 14]],
        Recap => &[[30, 2, 134, 15]],
        TeachyTv | DimTeachyTv => &[[32, 20, 8, 20], [62, 125, 210, 2], [66, 136, 185, 20]],
        Menu(row) | Claimed(row) => &[
            [229, 10 + 16 * u32::from(row), 50, 15],
            [229, 42, 24, 15],
            [229, 90, 40, 16],
        ],
        Items => &[[39, 11, 77, 15], [126, 12, 78, 14]],
        Keys => &[[39, 11, 77, 15], [126, 12, 71, 14], [247, 13, 25, 14]],
        Options(..) => &[
            [53, 28, 46, 15],
            [185, 65, 42, 12],
            [185, 79, 42, 12],
            [185, 107, 42, 12],
            [185, 121, 42, 12],
        ],
        // 地图对照参照、游戏画幅对照黑边，都不在这里比较。
        Unknown | InGame | Map | Field | UnseenPage | UnseenTitle => return Ok(false),
    };
    for &area in areas {
        if !same(area)? {
            return Ok(false);
        }
    }
    Ok(true)
}

struct Port<'a> {
    gateway: &'a CoreGateway,
    generation: u64,
    gate: &'a RunGate<'a>,
    sink: &'a mut dyn GamepadSink,
    look: Look,
    templates: &'a Templates,
    debug: bool,
    video: &'a super::VideoWatch,
    frame: Option<Arc<RawFrame>>,
    map: Option<LumaGrid>,
    scores: String,
}

/// 读帧时把期限耗尽与视频故障分开，观察循环只吞掉前者。
#[derive(Debug)]
pub(super) enum FreshFrameError {
    Deadline,
    Failed(String),
}

impl std::fmt::Display for FreshFrameError {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        match self {
            Self::Deadline => f.write_str("等待新画面或识别超时，请手动检查"),
            Self::Failed(reason) => f.write_str(reason),
        }
    }
}

// FR-78 / AUT.3：坏 MJPG 会让总线退回旧像素。记住本次要求的最低序号，
// 用原步骤的剩余毫秒等下一帧，禁止旧帧重新授权发键。换源或改尺寸立即停机。
pub(super) fn fresh_frame(
    gateway: &CoreGateway,
    generation: u64,
    seq: u64,
    gate: &RunGate<'_>,
    remaining: impl Fn() -> Result<u64, FreshFrameError>,
) -> Result<Arc<RawFrame>, FreshFrameError> {
    let hub = gateway.frames.as_ref();
    let wake = hub
        .frame_wake()
        .ok_or_else(|| FreshFrameError::Failed("采集源没有新帧通知".into()))?;
    loop {
        let version = wake.version();
        gate.pass()
            .map_err(|e| FreshFrameError::Failed(e.message))?;
        let frame = hub
            .latest(generation)
            .map_err(|e| FreshFrameError::Failed(e.to_string()))?;
        #[cfg(test)]
        // FR-86 / R.4：按需解码在此完成，每实例测试钩子只在当前 CoreGateway 上触发，消除并行竞态。
        if let Some(hook) = gateway.frlg.fresh_frame_hook.lock().unwrap().take() {
            hook(gateway);
        }
        #[cfg(test)]
        super::sim::read(&frame);
        if frame.video_generation != generation
            || (frame.width, frame.height) != (super::FRAME_WIDTH, super::FRAME_HEIGHT)
        {
            return Err(FreshFrameError::Failed(format!(
                "视频采集换代或尺寸变化 {}×{}",
                frame.width, frame.height
            )));
        }
        // SPEC-FRLG：按需解码可能在 hub.latest 返回好帧后才越过期限，期限耗尽只结束当前观察窗口。
        let left = remaining()?;
        if frame.frame_seq >= seq {
            return Ok(frame);
        }
        clock::wait_frame(
            wake,
            version,
            Duration::from_millis(left.min(16)),
            gate.cancel,
        );
    }
}

impl Port<'_> {
    fn remaining(&self, deadline: u64) -> Result<u64, FreshFrameError> {
        self.check().map_err(FreshFrameError::Failed)?;
        let remaining = deadline.saturating_sub(self.now_ms());
        if remaining == 0 {
            return Err(FreshFrameError::Deadline);
        }
        Ok(remaining)
    }

    fn read(&self, seq: u64, deadline: u64) -> Result<Arc<RawFrame>, String> {
        fresh_frame(self.gateway, self.generation, seq, self.gate, || {
            self.remaining(deadline)
        })
        .map_err(|error| error.to_string())
    }

    fn analyze(
        &mut self,
        frame: Arc<RawFrame>,
        deadline: u64,
        home_only: bool,
    ) -> Result<Screen, String> {
        self.frame = Some(frame.clone());
        let frame_id = format!(
            "代={} 帧={} 采集={} ms",
            frame.video_generation, frame.frame_seq, frame.captured_at_ms
        );
        // 识图被截止时间打断时，日志区分当前截图与最近完成评分的帧。
        let previous = std::mem::take(&mut self.scores);
        self.scores = format!("{frame_id} 识别未完成，最近评分：{previous}");
        if (frame.width, frame.height) != (super::FRAME_WIDTH, super::FRAME_HEIGHT) {
            return Err(format!("采集尺寸变化 {}×{}", frame.width, frame.height));
        }
        self.remaining(deadline)
            .map_err(|error| error.to_string())?;
        // 在运行线程按块合作取消，收尾和排空都不会遗留后台匹配。
        #[cfg(test)]
        if let Some(hook) = self.gateway.frlg.init_match_hook.lock().unwrap().take() {
            hook(self.gate.cancel);
        }
        let mut scores = String::new();
        let result = recognize_as(
            self.look,
            frame_image(&frame).map_err(|e| e.to_string())?,
            self.templates,
            self.map.as_ref(),
            &mut scores,
            home_only,
            || {
                self.remaining(deadline)
                    .map(|_| ())
                    .map_err(|error| error.to_string())
            },
        );
        if let Some(trace) = &self.gate.trace {
            trace.frame(&frame);
            trace.event(
                serde_json::json!({"ms":self.now_ms(), "seq":frame.frame_seq,
                "capturedMs":frame.captured_at_ms,"scores":scores,"screen":format!("{result:?}")}),
            );
        }
        if !scores.is_empty() {
            self.scores = format!("{frame_id}{scores}");
        }
        self.remaining(deadline)
            .map_err(|error| error.to_string())?;
        result
    }

    fn submit(&mut self, source: Screen, input: &ScriptInput, deadline: u64) -> Result<(), String> {
        // SPEC-LOCK：独占租约同步写入，上一次按键的归中回执和目标页稳定均已收到。
        // 末次像素复核后直接调用租约适配器；后续仍存在手柄入队与采集延迟。
        initialization::confirm(self, source, deadline)?;
        self.sink.apply(input).map_err(|e| e.message)
    }
}

impl Device for Port<'_> {
    fn look(&self) -> Look {
        self.look
    }

    fn now_ms(&self) -> u64 {
        self.gateway.clock.now_ms()
    }

    fn check(&self) -> Result<(), String> {
        self.gate.pass().map_err(|e| e.message)
    }

    fn observe(
        &mut self,
        after: u64,
        deadline: u64,
        home_only: bool,
    ) -> Result<Observation, String> {
        let hub = self.gateway.frames.as_ref();
        let wake = hub.frame_wake().expect("实时总线提供帧通知");
        loop {
            let version = wake.version();
            let remaining = self
                .remaining(deadline)
                .map_err(|error| error.to_string())?;
            let meta = hub
                .latest_meta(self.generation)
                .map_err(|e| e.to_string())?;
            // AUT.3：异步解码可晚于松键，先按采集时间排除旧帧，旧帧上的歧义也不能中断新步骤。
            if meta.captured_at_ms <= after
                || self
                    .frame
                    .as_ref()
                    .is_some_and(|old| meta.frame_seq <= old.frame_seq)
            {
                clock::wait_frame(
                    wake,
                    version,
                    Duration::from_millis(remaining.min(16)),
                    self.gate.cancel,
                );
                continue;
            }
            let frame = self.read(meta.frame_seq, deadline)?;
            if frame.captured_at_ms <= after {
                continue;
            }
            let screen = self.analyze(frame.clone(), deadline, home_only)?;
            return Ok(Observation {
                seq: frame.frame_seq,
                captured_ms: frame.captured_at_ms,
                screen,
            });
        }
    }

    fn latest(&mut self, deadline: u64, home_only: bool) -> Result<Screen, String> {
        self.remaining(deadline)
            .map_err(|error| error.to_string())?;
        let meta = self
            .gateway
            .frames
            .latest_meta(self.generation)
            .map_err(|e| e.to_string())?;
        let frame = self.read(meta.frame_seq, deadline)?;
        self.analyze(frame, deadline, home_only)
    }

    fn luma(&self) -> Result<LumaGrid, String> {
        let frame = self.frame.as_ref().ok_or("尚未取得画面")?;
        luma(frame_image(frame).map_err(|e| e.to_string())?)
    }

    fn set_map(&mut self, map: LumaGrid) {
        self.map = Some(map);
    }

    fn agrees(&mut self, source: Screen, deadline: u64) -> Result<bool, String> {
        let Some(basis) = self.frame.as_ref() else {
            return Ok(false);
        };
        let meta = self
            .gateway
            .frames
            .latest_meta(self.generation)
            .map_err(|e| e.to_string())?;
        let current = self.read(meta.frame_seq, deadline)?;
        if current.frame_seq == basis.frame_seq {
            return Ok(true);
        }
        #[cfg(test)]
        if let Some(same) = super::sim::same(basis, &current) {
            self.gate.check_stop().map_err(|e| e.message)?;
            return Ok(same);
        }
        // H28：战斗和动画每帧都可能变化，提交 HOME 前只复核画幅，防止已切到系统页。
        // SPEC-FRLG：学不到参照的地图同样只复核画幅，之后由菜单出现确认。
        let view = || frame_image(&current).map_err(|e| e.to_string());
        let same = match source {
            Screen::InGame | Screen::Field | Screen::UnseenTitle => {
                game_visible(thumbnail(view()?)?.bytes())
            }
            // #104：没有样本的系统页只能确认没有回到游戏，避免把 A 按进游戏里。
            Screen::UnseenPage => !game_visible(thumbnail(view()?)?.bytes()),
            Screen::Map => match &self.map {
                Some(map) => map.compare(&luma(view()?)?).is_map(),
                None => false,
            },
            _ => same_regions(self.look, source, basis, &current)?,
        };
        self.gate.check_stop().map_err(|e| e.message)?;
        Ok(same)
    }

    fn fail(&self, reason: &str) {
        if self.gate.interrupted() || self.video.0.get().is_some() {
            return;
        }
        let frame = self
            .frame
            .clone()
            .or_else(|| self.gateway.frames.latest(self.generation).ok());
        // FR-80：启动未能确认桌面时才比对色阶和偏移，保留故障原帧及原超时原因。
        let hint = reason
            .contains("超时")
            .then(|| {
                let view = frame_image(frame.as_deref()?).ok()?;
                let gray = thumbnail(view).ok()?;
                // #45：色阶和偏移也会让游戏名认不出，先排除它们再说选错了机型或游戏。
                vision::home_capture_hint(gray.bytes())
                    .or_else(|| self.other_console_hint(view))
                    .or_else(|| {
                        // #104：只有火红、Switch 2 有游戏名样本，其他方案本来就不核对选中的游戏。
                        (self.look == Look::default())
                            .then(|| vision::other_game_hint(gray.bytes()))?
                    })
            })
            .flatten();
        self.video.0.get_or_init(|| super::InitFailure {
            reason: hint.map_or_else(|| reason.to_owned(), |hint| format!("{reason}。{hint}")),
            frame,
            scores: self.scores.clone(),
        });
    }

    fn press(&mut self, source: Screen, key: Key, ms: u64, deadline: u64) -> Result<(), String> {
        let button = |name: &str| ScriptInput::Button {
            key: name.into(),
            pressed: true,
        };
        let stick = |x, y| ScriptInput::Stick {
            side: StickSide::Left,
            x,
            y,
        };
        let input = match key {
            Key::Home => button("HOME"),
            Key::LClick => button("LCLICK"),
            Key::A => button("A"),
            Key::B => button("B"),
            Key::X => button("X"),
            // FRLG-01：从 BAG 下方开始时向上逐行回到检查入口。
            Key::Up => stick(128, 0),
            Key::Down => stick(128, 255),
            Key::Right => stick(255, 128),
            Key::Left => stick(0, 128),
        };
        self.submit(source, &input, deadline)?;
        // 只保持本次按键的脉宽，视频和宿主停止仍在保持期内复核。
        let due = clock::now() + Duration::from_millis(ms);
        loop {
            self.check()?;
            let now = clock::now();
            if now >= due {
                return Ok(());
            }
            clock::wait_cancelled(self.gate.cancel, due.min(now + Duration::from_millis(5)));
        }
    }

    fn neutral(&mut self) -> Result<(), String> {
        self.sink.neutral_for_pause().map_err(|e| e.message)
    }

    fn log(&self, message: &str) {
        if let Some(trace) = &self.gate.trace {
            trace.event(serde_json::json!({"ms":self.now_ms(),"state":message}));
        }
        #[cfg(test)]
        if message.starts_with("初始化结束")
            && message.contains("Err(")
            && let Some(hook) = self
                .gateway
                .frlg
                .init_step_error_hook
                .lock()
                .unwrap()
                .take()
        {
            hook(self.gateway);
        }
        // 正常运行只报告完成的步骤。完整分数由调试开关控制，故障始终保留现场。
        if self.debug || message.contains("Err(") {
            log(self.gateway, format!("{message} {}", self.scores));
        } else if message.starts_with("初始化结束") {
            log(self.gateway, message.to_owned());
        }
    }
}

impl Port<'_> {
    /// #46：HOME 上是另一种主机的图标时，说明存档的机型选错了。
    /// 仅用于启动失败提示，不改变页面和发键判定。
    fn other_console_hint(&self, view: ImageView<'_>) -> Option<&'static str> {
        let score = |console| {
            let template = self.templates.get(vision::home_label(console))?;
            match_template(view, template, || Ok(())).ok()
        };
        let (other, hint) = match self.look.console {
            Console::Switch2 => (Console::Switch, "HOME 像是 Switch 1 的，请核对存档的机型"),
            Console::Switch => (Console::Switch2, "HOME 像是 Switch 2 的，请核对存档的机型"),
        };
        (score(other)? >= 95 && score(self.look.console)? < 95).then_some(hint)
    }
}

impl Initialization {
    pub(super) fn from_images(
        dir: PathBuf,
        look: Look,
        shortcut: u8,
        seed_mode: u8,
        templates: Templates,
        debug: bool,
    ) -> Self {
        Self {
            dir,
            look,
            shortcut,
            seed_mode,
            templates,
            debug,
            #[cfg(test)]
            already_at_map: false,
        }
    }

    pub(super) fn screen(
        &self,
        view: ImageView<'_>,
        check: impl Fn() -> Result<(), String>,
    ) -> Result<Screen, String> {
        recognize_as(
            self.look,
            view,
            &self.templates,
            None,
            &mut String::new(),
            false,
            check,
        )
    }

    pub(super) fn launch(
        &self,
        gateway: &CoreGateway,
        generation: u64,
        gate: &RunGate<'_>,
        video: &super::VideoWatch,
        sink: &mut dyn GamepadSink,
        from_map: Option<&LearnOutcome>,
    ) -> Result<(), String> {
        let mut port = Port {
            gateway,
            generation,
            gate,
            sink,
            video,
            look: self.look,
            templates: &self.templates,
            debug: self.debug,
            frame: None,
            map: None,
            scores: String::new(),
        };
        initialization::launch_for_measurement(&mut port, from_map)
    }

    /// 执行首轮设置检查，成功时停在静止地图，返回途中学到的地图参照。失败登记并保存触发帧，停止按 `SCRIPT_STOPPED` 返回。
    pub(crate) fn run(
        &self,
        gateway: &CoreGateway,
        generation: u64,
        gate: &RunGate<'_>,
        video: &super::VideoWatch,
        sink: &mut dyn GamepadSink,
    ) -> Result<LearnOutcome, AdapterError> {
        // 交接测试从初始化刚确认地图的断点开始，之后的测量轮首键仍须读取实际总线。
        #[cfg(test)]
        if self.already_at_map {
            return Ok(super::sim::game::learned());
        }
        let mut port = Port {
            gateway,
            generation,
            gate,
            sink,
            video,
            look: self.look,
            templates: &self.templates,
            debug: self.debug,
            frame: None,
            map: None,
            scores: String::new(),
        };
        let reason = match initialization::initialize(&mut port, self.shortcut, self.seed_mode) {
            Ok(map) => {
                // 学到了只供排查，界面按「初始化结束」开头略过；学不到要让玩家看到原因。
                log(
                    gateway,
                    match map {
                        LearnOutcome::Adopted(_) => format!("初始化结束，{map}"),
                        LearnOutcome::Fallback(_) => map.to_string(),
                    },
                );
                return Ok(map);
            }
            Err(reason) => reason,
        };
        // FR-40：在存图前确定结束原因。存图或归中期间收到的停止不能抹去已登记故障。
        if gate.interrupted() {
            return Err(AdapterError {
                code: "SCRIPT_STOPPED".into(),
                message: reason,
            });
        }
        port.fail(&reason);
        let fault = video.0.get().expect("已登记首个故障");
        let reason = fault.reason.clone();
        log(gateway, format!("初始化失败 {reason} {}", fault.scores));
        #[cfg(test)]
        if let Some(hook) = gateway.frlg.init_failure_hook.lock().unwrap().take() {
            hook(gateway);
        }
        let message = match self.save_failure(fault, gate.trace.as_ref()) {
            Ok(()) => reason,
            Err(error) => format!("{reason}，{error}"),
        };
        Err(AdapterError {
            code: "FRLG_INIT_FAILED".into(),
            message,
        })
    }

    fn save_failure(
        &self,
        fault: &super::InitFailure,
        trace: Option<&super::diagnostics::Trace>,
    ) -> Result<(), String> {
        let frame = fault.frame.as_deref().ok_or("故障时无可读截图")?;
        let view = frame_image(frame).map_err(|error| format!("读取截图失败：{error}"))?;
        let png = opaque(view)
            .and_then(|image| encode_png(&image))
            .map_err(|error| format!("生成截图失败：{error}"))?;
        let saved = std::fs::write(self.dir.join("initialization.png"), &png);
        if let Some(trace) = trace {
            trace.failure_png.replace(Some(png));
        }
        saved.map_err(|error| format!("截图写入失败：{error}"))
    }
}

// 合成彩条不会进入任何需要 1080p 候选标签的已识别页面。
#[cfg(test)]
pub(super) fn unknown_screen_fixture(dir: &std::path::Path) -> Initialization {
    Initialization {
        already_at_map: false,
        dir: dir.to_owned(),
        look: Look::default(),
        shortcut: 1,
        seed_mode: 0,
        templates: Templates::new(),
        debug: false,
    }
}

/// 把 320×180 灰度图按 6 倍放大成 1080p 灰度像素，缩回后与原图逐像素相同。
#[cfg(test)]
pub(super) fn enlarge(gray: &[u8]) -> Vec<u8> {
    (0..1920 * 1080)
        .map(|i| gray[i / 1920 / 6 * 320 + i % 1920 / 6])
        .collect()
}

/// 两侧留黑、中间够亮的游戏画面。初始化据此认定可以按 HOME（H28）。
#[cfg(test)]
pub(super) fn game_picture() -> Vec<u8> {
    let mut gray = vec![0; 320 * 180];
    for row in gray.chunks_exact_mut(320) {
        row[25..295].fill(60);
    }
    gray
}

/// 「HOME 正在游玩」画面，与 [`playing_fixture`] 的图库配套。
#[cfg(test)]
pub(super) fn playing_picture() -> Vec<u8> {
    vision::fixture(&["home", "online", "play"])
}

/// 能认出 [`playing_picture`] 的最小图库：主页与正常退出标签取自该画面本身，
/// 其余标签取反色而不会命中。HOME 之后的流程因此能真的走到下一键。
#[cfg(test)]
pub(super) fn playing_fixture(dir: &std::path::Path) -> Initialization {
    let picture = playing_picture();
    let range = Rect {
        x: 4 * 6,
        y: 38 * 6,
        width: 112 * 6,
        height: 10 * 6,
    };
    let template = |invert: bool| {
        let mut bytes = Vec::new();
        for y in range.y..range.y + range.height {
            for x in range.x..range.x + range.width {
                let value = picture[(y / 6 * 320 + x / 6) as usize];
                let value = if invert { 255 - value } else { value };
                bytes.extend_from_slice(&[value, value, value, 255]);
            }
        }
        Template {
            image: Arc::new(RgbaImage::new(range.width, range.height, bytes).unwrap()),
            range,
            method: SearchMethod::CcoeffNormed,
        }
    };
    let (hit, miss) = (template(false), template(true));
    let mut init = unknown_screen_fixture(dir);
    init.templates = vision::labels(Console::Switch2)
        .map(|name| {
            let shown = matches!(name, "主页_NS2" | "正确退出_NS2");
            (name, if shown { hit.clone() } else { miss.clone() })
        })
        .collect();
    init
}

#[cfg(test)]
mod tests;
