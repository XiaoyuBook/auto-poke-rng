//! 音量读数。时刻由用例给出，不读真实时钟（R.4）。
use super::*;
use audio_hub::{AudioFormat, RawAudioPacket};

const MS: u64 = 1_000_000;
const START: u64 = 100 * SECOND;

/// 从 [`START`] 起每 20 毫秒一块，峰值由 `peak` 按毫秒给出，录到 `until` 毫秒。
fn recorded(until: u64, peak: impl Fn(u64) -> f32) -> AudioBuffer {
    let buffer = AudioBuffer::new();
    let format = AudioFormat {
        sample_rate: 8_000,
        channels: 1,
    };
    buffer.set_status(AudioStatus::Connected {
        device_id: "{mic}".into(),
        device_name: "采集卡".into(),
        session_id: 1,
        format,
    });
    for at in (0..until).step_by(20) {
        let mut samples = vec![0.0; 160];
        // 负的一侧也算。
        samples[7] = -peak(at);
        let packet = RawAudioPacket {
            timestamp_ns: START + at * MS,
            sample_rate: format.sample_rate,
            channels: format.channels,
            silent: false,
            discontinuity: false,
            timestamp_error: false,
            samples,
        };
        let arrived = START + (at + 20) * MS;
        buffer.publish(1, packet, arrived).unwrap();
    }
    buffer
}

fn level(until: u64, peak: impl Fn(u64) -> f32) -> Level {
    read(&recorded(until, peak), START + until * MS)
}

// #36：录满 5 秒都低于判“音量过低”的门槛才提示，期间响过一声就不提示。
#[test]
fn a_recorder_is_quiet_only_after_five_silent_seconds() {
    assert!(!level(4_900, |_| 0.0).quiet, "还没有录满");
    assert!(level(5_000, |_| 0.0).quiet);
    assert!(level(9_000, |at| if at < 3_900 { 0.5 } else { 0.0 }).quiet);
    assert!(!level(9_000, |at| if at == 4_200 { 0.5 } else { 0.0 }).quiet);
    // 与听完整段时的判断同一门槛：四舍五入到 0.0010 就算有声音。
    assert!(level(6_000, |_| 0.000_94).quiet);
    assert!(!level(6_000, |_| 0.000_96).quiet);
}

#[test]
fn the_bar_follows_the_latest_peak() {
    let tone = |at| if at >= 5_800 { 0.25 } else { 0.75 };
    assert_eq!(level(6_000, tone).peak, 0.75);
    assert_eq!(level(6_200, tone).peak, 0.25);
    // 超出范围的样本不让音量条越界。
    assert_eq!(level(1_000, |_| 1.5).peak, 1.0);
}

// #36：打不开或断开时写明原因，读数归零，也不误报“没有声音”。
#[test]
fn a_lost_recorder_gives_its_reason() {
    let buffer = recorded(8_000, |_| 0.0);
    buffer.set_status(AudioStatus::Reconnecting {
        device_id: "{mic}".into(),
        attempt: 1,
        last_error: "录音设备已断开".into(),
        next_retry_at_ns: 0,
    });
    let lost = Level {
        state: "failed",
        reason: Some("录音设备已断开".into()),
        peak: 0.0,
        quiet: false,
    };
    assert_eq!(read(&buffer, START + 8_000 * MS), lost);
    let waiting = AudioBuffer::new();
    waiting.set_status(AudioStatus::Connecting {
        device_id: "{mic}".into(),
    });
    assert_eq!(read(&waiting, START).state, "connecting");
}

// 到期与续用抢在同一刻时，要么续上，要么重新打开，不能续用一个已经关掉的设备。
#[test]
fn an_expired_meter_cannot_be_renewed() {
    let meter = Meter {
        device: "{mic}".into(),
        buffer: Arc::default(),
        used: Mutex::new(Some(START)),
    };
    assert!(!meter.expire(START + LEASE_NS - 1));
    assert!(meter.renew(START + LEASE_NS));
    assert!(!meter.expire(START + LEASE_NS + 1));
    assert!(meter.expire(START + 2 * LEASE_NS));
    assert!(!meter.renew(START + 2 * LEASE_NS));
}
