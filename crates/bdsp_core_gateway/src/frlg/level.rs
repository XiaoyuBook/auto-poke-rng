//! 选声音来源时的音量读数：单独打开录音设备，只看不录，与运行中的判闪互不相干。

use std::{
    sync::{Arc, Mutex},
    thread,
    time::Duration,
};

use audio_hub::{AudioBackend, AudioBuffer, AudioCapture, AudioStatus, CaptureConfig};
use frlg_automation::sound::{MIN_PEAK_ROUNDED, round_decimal};
use serde::{Deserialize, Serialize};
use serde_json::{Value, json};

use crate::{CoreGateway, GatewayError};

const SECOND: u64 = 1_000_000_000;
/// 音量条取最近这么久里的峰值，长于界面两次读取的间隔，短促的声音也看得到。
const METER_NS: u64 = SECOND * 3 / 10;
/// 连续这么久都没有像样的声音才提示。换地图、开菜单时音乐会停一下，不能一静就报。
const QUIET_NS: u64 = 5 * SECOND;
/// 界面这么久没有来读就关掉设备。窗口重载或崩溃时没有机会发关闭请求。
const LEASE_NS: u64 = 3 * SECOND;
const CHECK: Duration = Duration::from_millis(200);

#[derive(Deserialize)]
#[serde(deny_unknown_fields)]
pub(super) struct LevelCommand {
    /// `frlg.soundDevices` 的 `id`。
    device: String,
}

#[derive(Debug, PartialEq, Serialize)]
#[serde(rename_all = "camelCase")]
struct Level {
    /// `connecting`、`connected` 或 `failed`。`failed` 之后仍会自动重试。
    state: &'static str,
    /// 打不开或断开的原因，只在 `failed` 时有。
    #[serde(skip_serializing_if = "Option::is_none")]
    reason: Option<String>,
    /// 最近的峰值，0～1。
    peak: f64,
    /// 接通后已有一段时间几乎没有声音，录音设备可能选错或被系统静音。
    quiet: bool,
}

/// 正在读音量的设备。
pub(crate) struct Meter {
    device: String,
    buffer: Arc<AudioBuffer>,
    /// 界面最近一次来读的时刻，单位纳秒。`None` 表示已经决定关闭，不能再续用。
    used: Mutex<Option<u64>>,
}

impl Meter {
    /// 在自己的线程里打开设备并立即返回。
    ///
    /// 关闭设备会等采集线程退出，驱动卡住时可能一直等下去，所以打开和关闭都不占用请求线程，
    /// 也不登记到退出时要等的线程里。
    fn open(backend: Arc<dyn AudioBackend>, device: &str) -> Result<Arc<Self>, String> {
        let capture = AudioCapture::start(backend, CaptureConfig::new(device))
            .map_err(|error| error.to_string())?;
        let meter = Arc::new(Self {
            device: device.into(),
            buffer: capture.buffer(),
            used: Mutex::new(Some(video_hub::monotonic_ns())),
        });
        let held = meter.clone();
        thread::Builder::new()
            .name("frlg-sound-level".into())
            .spawn(move || {
                while !held.expire(video_hub::monotonic_ns()) {
                    thread::park_timeout(CHECK);
                }
                drop(capture);
            })
            .map_err(|error| error.to_string())?;
        Ok(meter)
    }

    /// 到期就关闭，返回是否已经关闭。与 [`renew`](Self::renew) 用同一把锁，不会一边续用一边关掉。
    fn expire(&self, now: u64) -> bool {
        let mut used = self.used.lock().unwrap();
        *used = used.filter(|used| now.saturating_sub(*used) < LEASE_NS);
        used.is_none()
    }

    /// 续用一次。已经关闭的返回 `false`，需要重新打开。
    pub(super) fn renew(&self, now: u64) -> bool {
        let mut used = self.used.lock().unwrap();
        *used = used.map(|_| now);
        used.is_some()
    }

    fn close(&self) {
        *self.used.lock().unwrap() = None;
    }
}

/// `now` 时刻的读数。时间由调用方给出，不读时钟（R.4）。
fn read(buffer: &AudioBuffer, now: u64) -> Level {
    let from = now.saturating_sub(QUIET_NS);
    let window = buffer.snapshot_window(from, u64::MAX);
    let peak = |since: u64| {
        let blocks = window.blocks.iter().filter(|block| block.end_ns() > since);
        blocks
            .flat_map(|block| block.samples.iter())
            .fold(0.0_f32, |peak, sample| peak.max(sample.abs()))
    };
    let (state, reason) = match &window.status {
        AudioStatus::Connected { .. } => ("connected", None),
        AudioStatus::Reconnecting { last_error, .. } => ("failed", Some(last_error.clone())),
        AudioStatus::Stopped => ("failed", Some("录音已停止".into())),
        AudioStatus::Idle | AudioStatus::Connecting { .. } => ("connecting", None),
    };
    let connected = state == "connected";
    // 录满一整段才下结论。门槛与判“音频静音或音量过低”的相同，这里说没问题的设备运行时不会因此没听清。
    let whole = window.blocks.first().is_some_and(|b| b.timestamp_ns <= from);
    Level {
        state,
        reason,
        peak: if connected {
            f64::from(peak(now.saturating_sub(METER_NS))).min(1.0)
        } else {
            0.0
        },
        quiet: connected && whole && round_decimal(f64::from(peak(from)), 4) < MIN_PEAK_ROUNDED,
    }
}

impl CoreGateway {
    /// 读一次 `device` 的音量，第一次读时打开设备，换设备时关掉上一个。界面停止读取后自动关闭。
    pub(super) fn frlg_sound_level(&self, command: LevelCommand) -> Result<Value, GatewayError> {
        let failed = |reason: String| GatewayError::coded("AUDIO_UNAVAILABLE", reason);
        let device = command.device.trim();
        let now = video_hub::monotonic_ns();
        let mut slot = self.frlg.meter.lock().unwrap();
        if let Some(old) = slot.take_if(|meter| meter.device != device || !meter.renew(now)) {
            old.close();
        }
        if slot.is_none() {
            let backend = self.audio.clone().ok_or_else(|| failed(NO_AUDIO.into()))?;
            *slot = Some(Meter::open(backend, device).map_err(failed)?);
        }
        let level = read(&slot.as_ref().expect("已打开").buffer, now);
        Ok(json!(level))
    }
}

/// 系统没有录音功能时给玩家的说明，列设备和读音量共用。
pub(super) const NO_AUDIO: &str = "此系统不支持录音";

#[cfg(test)]
mod tests;
