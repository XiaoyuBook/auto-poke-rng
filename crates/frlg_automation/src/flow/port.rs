//! 流程能用的全部设备动作。网关接真实设备，测试接虚拟设备。
use crate::{
    grass::Timing,
    initialization::Screen,
    map_reference::{LearnOutcome, LumaGrid},
    sound::{SoundOutcome, WindowEvaluation},
};
use serde_json::Value;
use std::{fmt, time::Duration};

/// 流程会按的键，显示名与控制器端口的键名一致。
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Key {
    Home,
    Capture,
    A,
    B,
    X,
    Y,
    L,
    R,
    Up,
    Down,
    Left,
    Right,
}

impl fmt::Display for Key {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.write_str(match self {
            Self::Home => "HOME",
            Self::Capture => "CAPTURE",
            Self::A => "A",
            Self::B => "B",
            Self::X => "X",
            Self::Y => "Y",
            Self::L => "L",
            Self::R => "R",
            Self::Up => "UP",
            Self::Down => "DOWN",
            Self::Left => "LEFT",
            Self::Right => "RIGHT",
        })
    }
}

/// 一帧的采集序号和采集毫秒，后者与 [`Port::now`] 同一原点。
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct Frame {
    pub seq: u64,
    pub captured_ms: u64,
}

/// 开场等待的信号。
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Startup {
    /// 版权文字稳定出现，随后暗转。
    Copyright,
    /// 标题画面稳定。
    Title,
}

/// 战斗画面同一帧里的物种与闪光。
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Battle {
    Ordinary(u16),
    Shiny(u16),
}

/// 能力页信息页签读到的性格、等级和性别（0 公、1 母、2 无性别）。
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct Header {
    pub nature: u8,
    pub level: u8,
    pub gender: u8,
}

/// 能力值的一位数字。
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Place {
    Hundreds,
    Tens,
    Ones,
}

/// 一项能力在一帧里没有读出来的原因。
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Flaw {
    /// 这一位没有数字过门槛，带最高分。
    Low { place: Place, best: i32 },
    /// 这一位有两个数字并列最高分。
    Tie { place: Place, score: i32 },
    /// 首位读成 0。
    Zero { place: Place },
    /// 读出的值不合物种、等级和性格，带合法值的下限和上限。
    Outside { value: u16, range: (u16, u16) },
}

/// 一帧里的六项能力，顺序为 HP、攻击、防御、特攻、特防、速度。
pub type StatItems = [Result<u16, Flaw>; 6];

/// 当前帧没有读出六项能力的原因。
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Unread {
    /// 画面不是能力页。
    OtherPage,
    /// 第几项（从 0 起）先没读出来，之后的项没有识别。
    Item(usize, Flaw),
}

/// 后台听声音判闪的进展。
#[derive(Clone, Debug, PartialEq)]
pub enum Listening {
    /// 还没有结论。
    Pending,
    /// 还没有结论，但录音已经不完整，不可能再得出“没听到”，只剩听到或没听清。
    Lost,
    /// 已经听到闪光音效，这一段还没听完，分数未定。
    Shiny,
    /// 听完了。没听清不等于没有出闪，结果里必带原因。
    Done(WindowEvaluation),
}

impl Listening {
    /// 是否已经不可能得出“没听到”，也没有听到。
    pub fn lost(&self) -> bool {
        match self {
            Self::Lost => true,
            Self::Done(result) => matches!(result.outcome, SoundOutcome::Inconclusive { .. }),
            Self::Pending | Self::Shiny => false,
        }
    }
}

/// 流程记录的事件。写到哪里、保留多久由设备一侧决定。
#[derive(Clone, Copy, Debug)]
pub enum Event<'a> {
    /// 玩家可见的进度。
    State(&'a str),
    /// 判出闪光、保留现场的结论，玩家可见。之后只会再听完声音，任务算正常结束。
    Shiny(&'a str),
    /// 玩家可见的警告。
    Warning(&'a str),
    /// 识别完一帧。stage 是观察步骤名，可以为空。
    Seen {
        stage: &'a str,
        frame: Frame,
        matched: bool,
    },
    /// 正式轮的各段等待，在本轮第一次按键之前给出。
    Timing(Timing),
    /// 反查开始前的读数，中断后据此复查。
    Search(&'a Value),
    /// 本轮声音判闪的结果和分数，要写进日志。
    Sound(&'a WindowEvaluation),
    /// 已经听到闪光音效，分数未定，随后写下遇闪的结论。等分数时被打断就不会再有 [`Sound`](Self::Sound)。只供记录。
    Heard,
    /// 时差判闪的结论。每场战斗开始时先报一次 `None`，此前战斗的声音和时差结论作废。只供记录。
    Lag(Option<Lag>),
}

/// 时差判闪在一场战斗里的结论。
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Lag {
    /// 出场键撞上出闪动画，判为闪光。
    Shiny,
    /// 看到抓捕菜单，没有时差。
    Clear,
    /// 声音已听清没有闪光，不用时差。
    Unused,
    /// 出场键推迟之后声音才没听清，时差多半撞不上动画，不能据此排除闪光。
    Unreliable,
}

/// 按键、画面和声音共用一个单调时钟。时刻以时钟原点起的 [`Duration`] 表示，保留毫秒以下的精度：
/// 流程里每多花 8 ms，落点就晚 1 帧。
///
/// 所有方法返回的错误都会终止流程。识图方法只读最近一次 [`next_frame`](Self::next_frame) 或
/// [`current_frame`](Self::current_frame) 取到的那一帧，因此同一次判断不会混入两帧。
pub trait Port {
    /// 当前单调时刻，与 [`Frame::captured_ms`] 同一原点。
    fn now(&self) -> Duration;
    /// 复核停止、手柄与视频状态，失效时返回原因。
    fn check(&self) -> Result<(), String>;

    /// 按下一个键，写出后返回。调用方负责随后归中。
    fn down(&mut self, key: Key) -> Result<(), String>;
    /// 只松开这一个键，其余保持。走路时一直按着 B 换方向用，其他地方用 [`neutral`](Self::neutral)。
    fn up(&mut self, key: Key) -> Result<(), String>;
    /// 推动左摇杆，`y` 为竖直坐标：0 向上，128 回中，255 向下。水平始终居中。
    fn tilt(&mut self, y: u8) -> Result<(), String>;
    /// 松开全部按键并回中，包括摇杆。停止之后也必须执行。
    fn neutral(&mut self) -> Result<(), String>;
    /// 等到指定时刻。停止或设备失效时立即返回错误。
    fn wait_until(&mut self, at: Duration) -> Result<(), String>;

    /// 新观察的起点。只有采集晚于它的帧才能授权下一步（AUT.3）。
    fn floor(&self) -> Result<Frame, String>;
    /// 取一张晚于 `after` 的新帧供识图，`until` 前没有则返回 `None`。
    fn next_frame(&mut self, after: Frame, until: Duration) -> Result<Option<Frame>, String>;
    /// 重新取当前最新帧，允许与上次相同。`until` 前取不到则返回 `None`。
    fn current_frame(&mut self, until: Duration) -> Result<Option<Frame>, String>;
    /// 当前帧是哪个已知画面。地图因地点而异，不在其列，用 [`luma`](Self::luma) 与参照比对。
    /// 流程不区分领取御三家前后的菜单，取用时经 [`Screen::in_flow`]。
    fn screen(&self) -> Result<Screen, String>;
    /// 当前帧的亮度网格，与学习参照时同一口径。
    fn luma(&self) -> Result<LumaGrid, String>;
    /// 当前帧是否为亮起的 TEACHY TV 首屏。
    fn teachy_tv(&self) -> Result<bool, String>;
    /// 标签在当前帧上的分数，0～100。流程只用 [`labels`](super::labels) 里的标签。
    fn score(&self, label: &str) -> Result<i32, String>;
    /// 图库里有没有这张标签。流程只用它询问 [`Route::may_lack`](super::Route::may_lack) 列出的标签，
    /// 其余标签启动前已确认齐全。
    fn knows(&self, _label: &str) -> bool {
        true
    }
    /// 当前帧的战斗文字、名称和精灵图是否一致。
    fn battle(&self) -> Result<Option<Battle>, String>;
    /// 从当前帧读信息页签。`species` 只用来判断性别，等级由流程核对。
    fn header(&self, species: u16) -> Result<Option<Header>, String>;
    /// 从当前帧读六项能力。遇到第一项没读出来、或不符合该物种在此等级的取值范围就停下，返回这一项的原因。
    ///
    /// 不继续识别其余各项：每帧耗时变长会改变之后取到的帧，读数和重开的时刻随之改变。
    fn stats(&self, species: u16, header: Header) -> Result<Result<[u16; 6], Unread>, String>;
    /// 从当前帧逐项读完六项，不核对取值范围，不是能力页时返回 `None`。只在这一轮之后不再按键、要说明原因时用。
    fn stat_items(&self) -> Result<Option<StatItems>, String>;
    /// 在 `within` 内等开场信号，返回是否看到。
    fn startup(&mut self, signal: Startup, within: Duration) -> Result<bool, String>;
    /// 在后台听 `from` 到 `until` 这一段并判闪，取代上一次的监听。没有选声音来源时返回 `false`。
    ///
    /// AUT.1：立即返回。采集和打分都不占用流程线程，声音设备的故障只影响 [`heard`](Self::heard) 的结论。
    fn listen(&mut self, from: Duration, until: Duration) -> bool;
    /// 查看监听的进展，不等待。过了 `until` 之后一定会得到 [`Listening::Done`]，
    /// 设备断开或迟迟不给数据时也以“没听清”结束。报告过 [`Listening::Lost`] 的一段不会再得出“没听到”。
    fn heard(&mut self) -> Listening;
    /// SPEC-FRLG：到原定的出场时刻问一次，这一段是否已经不可能得出“没听到”。只看那一刻已有的录音，不等待。
    /// 返回 `true` 之后这一段同样不会再得出“没听到”。
    ///
    /// 到这一刻一直静音也算，而 [`heard`](Self::heard) 途中不能这样报告，因为之后可能还有声音。
    /// 缺省只看 `heard`，供不知道音量的实现使用。
    fn sound_lost(&mut self) -> bool {
        self.heard().lost()
    }

    /// 从地图或已发 HOME 的游戏关闭并重开，停在刚确认用户的时刻。
    /// `from_map` 有值表示仍停在地图上，尚未按 HOME。
    /// 实现方转交 [`launch_for_measurement`](crate::initialization::launch_for_measurement)。
    fn launch(&mut self, from_map: Option<&LearnOutcome>) -> Result<(), String>;

    /// 进入第 `round` 轮（从 1 起），之后的截图和结果归这一轮。
    fn enter_round(&mut self, round: u64) -> Result<(), String>;
    /// 保存当前帧，`name` 不含扩展名。
    fn save_frame(&mut self, name: &str) -> Result<(), String>;
    /// 保存本轮结果，返回写入的文件名。
    fn store_round(&mut self, result: &Value) -> Result<&'static str, String>;
    fn log(&mut self, event: Event<'_>);
}
