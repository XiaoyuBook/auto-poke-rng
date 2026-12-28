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

/// 与参照的差别只有左上角的地名牌。淡入淡出也会改变左上角，但同时压暗其余各格：最后一级
/// （原亮度的 15/16）已让常见亮度差 6 以上，而盖着地名牌的静止地图只剩 1～2 级采集误差。
#[cfg(test)]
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
    let images = super::images::Images::embedded().unwrap();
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
mod tests {
    use super::*;
    use video_hub::{PixelFormat, PlaneLayout};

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
                    same_regions(Look::default(), Screen::Close, &basis, &gray_frame(1, next))
                        .unwrap();
                assert_eq!(same, change <= 4, "边线 {x} 灰度差 {change}");
            }
        }
    }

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
                let video = super::super::VideoWatch::default();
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
                let video = super::super::VideoWatch::default();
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
            let video = super::super::VideoWatch::default();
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
                let screen =
                    recognize(view, &templates, None, &mut log, home_only, || Ok(())).unwrap();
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
            let video = super::super::VideoWatch::default();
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
        for (base, offset, percent, black) in [(235, 4, 100, 0), (250, 0, 86, 16), (235, 8, 86, 16)]
        {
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

    // AUT.3 / #104：没有样本的系统页发键前确认不是游戏，没有样本的标题发键前确认是游戏。
    #[test]
    fn unseen_pages_are_rechecked_by_kind_before_a_key() {
        let dir = tempfile::tempdir().unwrap();
        let options = crate::GatewayOptions::new(dir.path(), dir.path().join("scripts"));
        let gateway = CoreGateway::new(options).unwrap();
        let hub = gateway.frames.as_ref();
        let token = arbiter::CancelSource::new().token();
        let gate = RunGate::new(&token, &|| Ok(()));
        let video = super::super::VideoWatch::default();
        let templates = Templates::new();
        let mut port = Port {
            gateway: &gateway,
            generation: hub.generation(),
            gate: &gate,
            sink: &mut Offline,
            look: Look {
                console: Console::Switch,
                leaf_green: true,
                no_pokedex: false,
                safari: false,
            },
            templates: &templates,
            debug: false,
            video: &video,
            frame: None,
            map: None,
            scores: String::new(),
        };
        let page = |shade: u8| vec![shade; 320 * 180];
        // 依据帧与当前帧不同才会真的比较画面。
        for (seq, (picture, system, game)) in [
            (game_picture(), false, true),
            (page(235), true, false),
            (page(50), true, false),
            // 启动途中的黑屏不是游戏，也不能在标题上按 A。
            (page(0), true, false),
        ]
        .into_iter()
        .enumerate()
        {
            let seq = seq as u64 * 2 + 1;
            for (step, gray) in [page(120), picture].into_iter().enumerate() {
                let mut frame = gray_frame(hub.generation(), enlarge(&gray));
                frame.frame_seq = seq + step as u64;
                frame.frame_id = frame.frame_seq;
                frame.captured_at_ms = gateway.clock.now_ms();
                let frame = Arc::new(frame);
                hub.publish(frame.clone()).unwrap();
                if step == 0 {
                    port.frame = Some(frame);
                }
            }
            let deadline = port.now_ms() + 60_000;
            assert_eq!(
                port.agrees(Screen::UnseenPage, deadline),
                Ok(system),
                "{seq}"
            );
            assert_eq!(
                port.agrees(Screen::UnseenTitle, deadline),
                Ok(game),
                "{seq}"
            );
        }
    }

    // SPEC-FRLG / AUT.3：发键前按最新一帧复核。有参照时必须仍是那处地图，菜单和对话框盖上来就不算；
    // 没有参照时只要求游戏画幅还在，之后由菜单出现确认。
    #[test]
    fn the_map_is_rechecked_against_its_reference() {
        let dir = tempfile::tempdir().unwrap();
        let options = crate::GatewayOptions::new(dir.path(), dir.path().join("scripts"));
        let gateway = CoreGateway::new(options).unwrap();
        let hub = gateway.frames.as_ref();
        let generation = hub.generation();
        let token = arbiter::CancelSource::new().token();
        let gate = RunGate::new(&token, &|| Ok(()));
        let clean = vision::map_fixture();
        let covered = |[x, y, w, h]: [usize; 4]| {
            let mut gray = clean.clone();
            for row in gray.chunks_exact_mut(320).skip(y).take(h) {
                row[x..x + w].fill(248);
            }
            gray
        };
        let map = LumaGrid::from_gray(&clean, 320, 180).unwrap();
        let mut seq = 0;
        for (name, gray, on_map, on_field) in [
            ("地图", clean.clone(), true, true),
            ("地名牌", covered([25, 0, 144, 36]), true, true),
            ("菜单", covered([214, 6, 80, 130]), false, true),
            ("对话框", covered([25, 130, 270, 50]), false, true),
            ("黑屏", vec![0; 320 * 180], false, false),
        ] {
            for (source, known, expected) in [
                (Screen::Map, Some(map), on_map),
                (Screen::Map, None, false),
                (Screen::Field, None, on_field),
            ] {
                let mut publish = |gray: &[u8]| {
                    seq += 1;
                    let mut frame = gray_frame(generation, enlarge(gray));
                    (frame.frame_seq, frame.frame_id) = (seq, seq);
                    let frame = Arc::new(frame);
                    hub.publish(frame.clone()).unwrap();
                    frame
                };
                let basis = publish(&clean);
                publish(&gray);
                let mut port = Port {
                    gateway: &gateway,
                    generation,
                    gate: &gate,
                    sink: &mut Offline,
                    look: Look::default(),
                    templates: &Templates::new(),
                    debug: false,
                    video: &super::super::VideoWatch::default(),
                    frame: Some(basis),
                    map: known,
                    scores: String::new(),
                };
                let deadline = port.now_ms() + 60_000;
                assert_eq!(
                    port.agrees(source, deadline),
                    Ok(expected),
                    "{name} {source:?} 参照={}",
                    known.is_some()
                );
            }
        }
    }

    #[test]
    fn bad_mjpg_must_not_rescore_older_pixels() {
        let dir = tempfile::tempdir().unwrap();
        let gateway = CoreGateway::new(crate::GatewayOptions::new(
            dir.path(),
            dir.path().join("scripts"),
        ))
        .unwrap();
        let hub = gateway.frames.as_ref();
        let generation = hub.generation();
        let old = Arc::new(gray_frame(generation, vec![0; 1920 * 1080]));
        hub.publish(old.clone()).unwrap();
        while video_hub::monotonic_ms() == 0 {
            std::thread::yield_now();
        }
        hub.publish_pending_jpeg_for_test(generation, 2, 1920, 1080, Arc::from([1u8, 2, 3]), None)
            .unwrap();
        assert_eq!(hub.latest_meta(generation).unwrap().frame_seq, 2);
        let token = arbiter::CancelSource::new().token();
        let gate = RunGate::new(&token, &|| Ok(()));
        let mut port = Port {
            gateway: &gateway,
            generation,
            gate: &gate,
            sink: &mut Offline,
            look: Look::default(),
            templates: &Templates::new(),
            debug: false,
            video: &super::super::VideoWatch::default(),
            frame: Some(old),
            map: None,
            scores: String::new(),
        };
        let deadline = port.now_ms() + 120;
        let observed = port.observe(0, deadline, true);
        assert!(port.now_ms() >= deadline, "FR-78：单张坏帧应继续等到原期限");
        assert!(
            observed.is_err() && port.scores.is_empty(),
            "{observed:?} {}",
            port.scores
        );

        // FR-78：同代坏帧后有新帧到达时，读取须恢复且只返回新像素。
        // 用剩余预算回调精确控制新帧在解码回退之后发布，避免靠线程调度撞时序。
        for next in [3, 5, 7] {
            let published = std::cell::Cell::new(false);
            let deadline = port.now_ms() + 1000;
            let frame = fresh_frame(&gateway, generation, next - 1, &gate, || {
                if !published.replace(true) {
                    let mut fresh = gray_frame(generation, vec![next as u8; 1920 * 1080]);
                    fresh.frame_id = next;
                    fresh.frame_seq = next;
                    fresh.captured_at_ms = video_hub::monotonic_ms();
                    hub.publish(Arc::new(fresh)).unwrap();
                }
                port.remaining(deadline)
            })
            .unwrap();
            assert_eq!(frame.frame_seq, next);
            assert_eq!(frame.bytes[0], next as u8);
            hub.publish_pending_jpeg_for_test(
                generation,
                next + 1,
                1920,
                1080,
                Arc::from([1u8, 2, 3]),
                None,
            )
            .unwrap();
        }
    }

    #[test]
    fn deadline_after_materializing_a_good_frame_is_a_soft_timeout() {
        let dir = tempfile::tempdir().unwrap();
        let gateway = CoreGateway::new(crate::GatewayOptions::new(
            dir.path(),
            dir.path().join("scripts"),
        ))
        .unwrap();
        let hub = gateway.frames.as_ref();
        let generation = hub.generation();
        hub.publish(Arc::new(gray_frame(generation, vec![0; 1920 * 1080])))
            .unwrap();
        let token = arbiter::CancelSource::new().token();
        let gate = RunGate::new(&token, &|| Ok(()));
        // SPEC-FRLG：按需解码可能在 hub.latest 返回好帧后才越过期限，观察者应结束本窗口，
        // 让捕获后的地图确认继续尝试后续窗口，而不是把正常期限耗尽升级为视频故障。
        let result = fresh_frame(&gateway, generation, 1, &gate, || {
            Err(FreshFrameError::Deadline)
        });
        assert!(matches!(result, Err(FreshFrameError::Deadline)));
    }

    #[test]
    fn failed_mjpg_materialization_remains_a_hard_read_error() {
        let dir = tempfile::tempdir().unwrap();
        let gateway = CoreGateway::new(crate::GatewayOptions::new(
            dir.path(),
            dir.path().join("scripts"),
        ))
        .unwrap();
        let hub = gateway.frames.as_ref();
        let generation = hub.generation();
        hub.publish_pending_jpeg_for_test(generation, 1, 1920, 1080, Arc::from([1_u8, 2, 3]), None)
            .unwrap();
        let token = arbiter::CancelSource::new().token();
        let gate = RunGate::new(&token, &|| Ok(()));
        let result = fresh_frame(&gateway, generation, 1, &gate, || Ok(100));
        assert!(matches!(result, Err(FreshFrameError::Failed(reason)) if reason == "未收到画面"));
    }

    /// FR-86 / R.4：枚举好/坏 MJPG 帧与期限前后相位边界，并验证每实例测试钩子互相隔离，不依赖墙钟竞争。
    #[test]
    fn fr86_mjpg_materialization_and_deadline_phase_matrix() {
        use std::sync::atomic::{AtomicBool, AtomicUsize, Ordering};

        #[derive(Clone, Copy, Debug)]
        enum FrameKind {
            DecodedGood,
            PendingGoodMjpg,
            PendingBadMjpgNoPrior,
            PendingBadMjpgAfterPrior,
        }

        #[derive(Clone, Copy, Debug)]
        enum Phase {
            BeforeDeadline,
            AtOrAfterDeadline,
        }

        let good_jpeg = video_hub::LatestFrameHub::encode_test_jpeg(1920, 1080, 17);
        let bad_jpeg: Arc<[u8]> = Arc::from([1_u8, 2, 3]);

        for kind in [
            FrameKind::DecodedGood,
            FrameKind::PendingGoodMjpg,
            FrameKind::PendingBadMjpgNoPrior,
            FrameKind::PendingBadMjpgAfterPrior,
        ] {
            for phase in [Phase::BeforeDeadline, Phase::AtOrAfterDeadline] {
                let dir = tempfile::tempdir().unwrap();
                let gateway = CoreGateway::new(crate::GatewayOptions::new(
                    dir.path(),
                    dir.path().join("scripts"),
                ))
                .unwrap();
                let hub = gateway.frames.as_ref();
                let generation = hub.generation();
                let expected_seq = match kind {
                    FrameKind::DecodedGood => {
                        hub.publish(Arc::new(gray_frame(generation, vec![11; 1920 * 1080])))
                            .unwrap();
                        1
                    }
                    FrameKind::PendingGoodMjpg => {
                        hub.publish_pending_jpeg_for_test(
                            generation,
                            2,
                            1920,
                            1080,
                            good_jpeg.clone(),
                            None,
                        )
                        .unwrap();
                        2
                    }
                    FrameKind::PendingBadMjpgNoPrior => {
                        hub.publish_pending_jpeg_for_test(
                            generation,
                            1,
                            1920,
                            1080,
                            bad_jpeg.clone(),
                            None,
                        )
                        .unwrap();
                        1
                    }
                    FrameKind::PendingBadMjpgAfterPrior => {
                        hub.publish(Arc::new(gray_frame(generation, vec![1; 1920 * 1080])))
                            .unwrap();
                        hub.publish_pending_jpeg_for_test(
                            generation,
                            2,
                            1920,
                            1080,
                            bad_jpeg.clone(),
                            None,
                        )
                        .unwrap();
                        2
                    }
                };

                let hook_hits = Arc::new(AtomicUsize::new(0));
                let hits_clone = hook_hits.clone();
                let deadline_crossed = Arc::new(AtomicBool::new(false));
                let crossed_clone = deadline_crossed.clone();
                *gateway.frlg.fresh_frame_hook.lock().unwrap() = Some(Box::new(move |_| {
                    hits_clone.fetch_add(1, Ordering::SeqCst);
                    if matches!(phase, Phase::AtOrAfterDeadline) {
                        crossed_clone.store(true, Ordering::SeqCst);
                    }
                }));

                let token = arbiter::CancelSource::new().token();
                let gate = RunGate::new(&token, &|| Ok(()));
                let recovered = std::cell::Cell::new(false);
                let result = fresh_frame(&gateway, generation, expected_seq, &gate, || {
                    if deadline_crossed.load(Ordering::SeqCst) {
                        return Err(FreshFrameError::Deadline);
                    }
                    // FR-78：坏 MJPG 回退到旧帧号且未到期限时，等下一张有效帧到达后恢复。
                    if matches!(kind, FrameKind::PendingBadMjpgAfterPrior)
                        && !recovered.replace(true)
                    {
                        let mut next = gray_frame(generation, vec![99; 1920 * 1080]);
                        next.frame_id = 3;
                        next.frame_seq = 3;
                        hub.publish(Arc::new(next)).unwrap();
                    }
                    Ok(100)
                });

                match (kind, phase) {
                    (
                        FrameKind::DecodedGood | FrameKind::PendingGoodMjpg,
                        Phase::BeforeDeadline,
                    ) => {
                        let frame = result.expect("期限前有效帧应成功返回");
                        assert_eq!(frame.frame_seq, expected_seq, "{kind:?}/{phase:?}");
                        assert_eq!(hook_hits.load(Ordering::SeqCst), 1, "{kind:?}/{phase:?}");
                    }
                    (FrameKind::PendingBadMjpgAfterPrior, Phase::BeforeDeadline) => {
                        let frame = result.expect("期限前坏帧回退后收到新帧应恢复");
                        assert_eq!(frame.frame_seq, 3, "{kind:?}/{phase:?}");
                        assert_eq!(hook_hits.load(Ordering::SeqCst), 1, "{kind:?}/{phase:?}");
                    }
                    (
                        FrameKind::DecodedGood
                        | FrameKind::PendingGoodMjpg
                        | FrameKind::PendingBadMjpgAfterPrior,
                        Phase::AtOrAfterDeadline,
                    ) => {
                        assert!(
                            matches!(result, Err(FreshFrameError::Deadline)),
                            "{kind:?}/{phase:?}: {result:?}"
                        );
                        assert_eq!(hook_hits.load(Ordering::SeqCst), 1, "{kind:?}/{phase:?}");
                    }
                    (FrameKind::PendingBadMjpgNoPrior, _) => {
                        assert!(
                            matches!(result, Err(FreshFrameError::Failed(ref reason)) if reason == "未收到画面"),
                            "{kind:?}/{phase:?}: {result:?}"
                        );
                        assert_eq!(hook_hits.load(Ordering::SeqCst), 0, "{kind:?}/{phase:?}");
                    }
                }
            }
        }

        // 实例隔离：给 gateway_a 安装的 fresh_frame_hook 不会影响并行/独立的 gateway_b。
        let dir_a = tempfile::tempdir().unwrap();
        let dir_b = tempfile::tempdir().unwrap();
        let gw_a = CoreGateway::new(crate::GatewayOptions::new(
            dir_a.path(),
            dir_a.path().join("scripts"),
        ))
        .unwrap();
        let gw_b = CoreGateway::new(crate::GatewayOptions::new(
            dir_b.path(),
            dir_b.path().join("scripts"),
        ))
        .unwrap();
        let a_fired = Arc::new(AtomicBool::new(false));
        let a_flag = a_fired.clone();
        *gw_a.frlg.fresh_frame_hook.lock().unwrap() = Some(Box::new(move |_| {
            a_flag.store(true, Ordering::SeqCst);
        }));
        let gen_b = gw_b.frames.generation();
        gw_b.frames
            .publish(Arc::new(gray_frame(gen_b, vec![7; 1920 * 1080])))
            .unwrap();
        let token = arbiter::CancelSource::new().token();
        let gate = RunGate::new(&token, &|| Ok(()));
        let frame_b = fresh_frame(&gw_b, gen_b, 1, &gate, || Ok(100)).unwrap();
        assert_eq!(frame_b.frame_seq, 1);
        assert!(!a_fired.load(Ordering::SeqCst));
        assert!(gw_a.frlg.fresh_frame_hook.lock().unwrap().is_some());
    }
}
