//! `audio_hub` 模拟设备与可控时钟行为测试（零 `sleep` 等待）。
//!
//! 覆盖：PCM 解码与边界校验、与 `video_hub` 共用时钟、>=30 秒缓存与淘汰、
//! 系统标记透传、设备拔出/读取失败/无数据超时后的自动重连与下一轮恢复、
//! 格式变化以及后台线程异常隔离。

use audio_hub::{
    AudioBackend, AudioBuffer, AudioCapture, AudioClock, AudioDeviceInfo, AudioError, AudioFormat,
    AudioSession, AudioStatus, AudioStream, BufferLimits, CaptureConfig, MIN_RETENTION_NS,
    RawAudioPacket, ReadPoll, SampleFormat, SystemClock, decode_pcm,
};
use std::{
    collections::VecDeque,
    sync::{
        Arc, Mutex,
        atomic::{AtomicU64, Ordering},
    },
    time::Duration,
};

/// 完全可控的虚拟单调时钟（纳秒）。
struct ManualClock {
    now_ns: AtomicU64,
}

impl ManualClock {
    fn new(start_ns: u64) -> Self {
        Self {
            now_ns: AtomicU64::new(start_ns),
        }
    }

    fn advance_ns(&self, delta_ns: u64) -> u64 {
        self.now_ns.fetch_add(delta_ns, Ordering::SeqCst) + delta_ns
    }

    fn advance_ms(&self, delta_ms: u64) -> u64 {
        self.advance_ns(delta_ms * 1_000_000)
    }
}

impl AudioClock for ManualClock {
    fn now_ns(&self) -> u64 {
        self.now_ns.load(Ordering::SeqCst)
    }
}

enum ScriptStep {
    Packet {
        timestamp_ns: Option<u64>,
        sample_rate: u32,
        channels: u32,
        frames: usize,
        amplitude: f32,
        silent: bool,
        discontinuity: bool,
        timestamp_error: bool,
    },
    Error(AudioError),
    Panic(&'static str),
}

struct MockStream {
    format: AudioFormat,
    device_name: String,
    steps: VecDeque<ScriptStep>,
}

impl AudioStream for MockStream {
    fn format(&self) -> AudioFormat {
        self.format
    }

    fn device_name(&self) -> &str {
        &self.device_name
    }

    fn read_packet(&mut self, clock: &dyn AudioClock) -> Result<ReadPoll, AudioError> {
        match self.steps.pop_front() {
            None => Ok(ReadPoll::Empty),
            Some(ScriptStep::Error(err)) => Err(err),
            Some(ScriptStep::Panic(msg)) => panic!("{msg}"),
            Some(ScriptStep::Packet {
                timestamp_ns,
                sample_rate,
                channels,
                frames,
                amplitude,
                silent,
                discontinuity,
                timestamp_error,
            }) => {
                let sample_count = frames * channels as usize;
                let samples = if silent {
                    vec![0.0_f32; sample_count]
                } else {
                    vec![amplitude; sample_count]
                };
                Ok(ReadPoll::Packet(RawAudioPacket {
                    timestamp_ns: timestamp_ns.unwrap_or_else(|| clock.now_ns()),
                    sample_rate,
                    channels,
                    silent,
                    discontinuity,
                    timestamp_error,
                    samples,
                }))
            }
        }
    }
}

enum OpenPlan {
    Stream {
        format: AudioFormat,
        device_name: String,
        steps: VecDeque<ScriptStep>,
    },
    Fail(AudioError),
}

struct MockBackend {
    plans: Mutex<VecDeque<OpenPlan>>,
    open_calls: AtomicU64,
}

impl MockBackend {
    fn new(plans: Vec<OpenPlan>) -> Self {
        Self {
            plans: Mutex::new(plans.into()),
            open_calls: AtomicU64::new(0),
        }
    }

    fn open_calls(&self) -> u64 {
        self.open_calls.load(Ordering::SeqCst)
    }
}

impl AudioBackend for MockBackend {
    fn list_devices(&self) -> Result<Vec<AudioDeviceInfo>, AudioError> {
        Ok(vec![AudioDeviceInfo {
            id: "mock-mic".into(),
            name: "模拟录音设备".into(),
        }])
    }

    fn open_stream(
        &self,
        _device_id: &str,
        _clock: &dyn AudioClock,
    ) -> Result<Box<dyn AudioStream>, AudioError> {
        self.open_calls.fetch_add(1, Ordering::SeqCst);
        match self.plans.lock().unwrap().pop_front() {
            Some(OpenPlan::Stream {
                format,
                device_name,
                steps,
            }) => Ok(Box::new(MockStream {
                format,
                device_name,
                steps,
            })),
            Some(OpenPlan::Fail(err)) => Err(err),
            None => Err(AudioError::DeviceRemoved("设备未插入".into())),
        }
    }
}

fn make_continuous_steps(
    start_ns: u64,
    count: usize,
    sample_rate: u32,
    channels: u32,
    amplitude: f32,
) -> VecDeque<ScriptStep> {
    let frames = (sample_rate / 100) as usize; // 每块 10 ms
    let mut steps = VecDeque::with_capacity(count + 1);
    for i in 0..count {
        let ts = start_ns + (i as u64) * 10_000_000;
        steps.push_back(ScriptStep::Packet {
            timestamp_ns: Some(ts),
            sample_rate,
            channels,
            frames,
            amplitude,
            silent: false,
            discontinuity: false,
            timestamp_error: false,
        });
    }
    steps
}

#[test]
fn pcm_decode_covers_all_supported_bit_depths_silence_and_sanitization() {
    // 8 位无符号
    let u8_raw = [0u8, 128, 255];
    let pcm = decode_pcm(Some(&u8_raw), 3, SampleFormat::U8, false).unwrap();
    assert_eq!(pcm[0], -1.0);
    assert_eq!(pcm[1], 0.0);
    assert!(pcm[2] > 0.99);

    // 16 位有符号小端
    let i16_raw = [0x00u8, 0x80, 0xFF, 0x7F, 0x00, 0x00];
    let pcm = decode_pcm(Some(&i16_raw), 3, SampleFormat::I16, false).unwrap();
    assert_eq!(pcm[0], -1.0);
    assert!(pcm[1] > 0.999);
    assert_eq!(pcm[2], 0.0);

    // 24 位有符号小端
    let i24_raw = [0x00u8, 0x00, 0x80, 0xFF, 0xFF, 0x7F, 0xFF, 0xFF, 0xFF];
    let pcm = decode_pcm(Some(&i24_raw), 3, SampleFormat::I24, false).unwrap();
    assert_eq!(pcm[0], -1.0);
    assert!(pcm[1] > 0.999);
    assert!(pcm[2] < 0.0 && pcm[2] > -1e-5);

    // 32 位有符号小端
    let mut i32_raw = Vec::new();
    for v in [i32::MIN, i32::MAX, 0] {
        i32_raw.extend_from_slice(&v.to_le_bytes());
    }
    let pcm = decode_pcm(Some(&i32_raw), 3, SampleFormat::I32, false).unwrap();
    assert_eq!(pcm[0], -1.0);
    assert!(pcm[1] > 0.999);
    assert_eq!(pcm[2], 0.0);

    // 32 位浮点（含 NaN 与越界钳制）
    let mut f32_raw = Vec::new();
    for v in [0.25_f32, -0.5, f32::NAN, f32::INFINITY, 2.5, -3.0] {
        f32_raw.extend_from_slice(&v.to_le_bytes());
    }
    let pcm = decode_pcm(Some(&f32_raw), 6, SampleFormat::F32, false).unwrap();
    assert_eq!(pcm, vec![0.25, -0.5, 0.0, 0.0, 1.0, -1.0]);

    // 静音块允许空缓冲指针
    let silent = decode_pcm(None, 960, SampleFormat::F32, true).unwrap();
    assert_eq!(silent.len(), 960);
    assert!(silent.iter().all(|&v| v == 0.0));

    // 不支持的位深与截断缓冲必须报错
    assert!(SampleFormat::from_bits(64, true).is_err());
    assert!(SampleFormat::from_bits(12, false).is_err());
    assert!(decode_pcm(None, 4, SampleFormat::I16, false).is_err());
    assert!(decode_pcm(Some(&[0u8; 3]), 2, SampleFormat::I16, false).is_err());
}

#[test]
fn system_clock_shares_origin_with_video_hub() {
    let before_us = video_hub::monotonic_us();
    let audio_ns = SystemClock.now_ns();
    let after_us = video_hub::monotonic_us();
    let audio_us = audio_ns / 1_000;
    assert!(
        audio_us >= before_us && audio_us <= after_us + 1_000,
        "音频时钟必须与视频共享同一单调原点: before={before_us}us, audio={audio_us}us, after={after_us}us"
    );

    #[cfg(windows)]
    {
        let anchor = audio_hub::wasapi::QpcAnchor::from_pair(10_000_000, 5_000_000_000);
        // +25 ms（250,000 个 100 ns tick）
        assert_eq!(anchor.qpc_100ns_to_ns(10_250_000), 5_025_000_000);
        // -10 ms
        assert_eq!(anchor.qpc_100ns_to_ns(9_900_000), 4_990_000_000);
        // 极端回退（早于进程时钟原点）时饱和为 0 不溢出
        let underflow_anchor = audio_hub::wasapi::QpcAnchor::from_pair(100_000_000, 5_000_000_000);
        assert_eq!(underflow_anchor.qpc_100ns_to_ns(0), 0);
    }
}

#[test]
fn buffer_retains_at_least_30_seconds_evicts_oldest_and_preserves_flags() {
    let buffer = AudioBuffer::new();
    let rate = 48_000_u32;
    let channels = 2_u32;
    let frames_per_packet = 4_800usize; // 每块 100 ms，共推 400 块 = 40 秒
    let start_ns = 10_000_000_000_u64;

    for i in 0..400u64 {
        let ts = start_ns + i * 100_000_000;
        let raw = RawAudioPacket {
            timestamp_ns: ts,
            sample_rate: rate,
            channels,
            silent: i == 350,
            discontinuity: i == 351,
            timestamp_error: i == 352,
            samples: if i == 350 {
                vec![0.0; frames_per_packet * channels as usize]
            } else {
                vec![0.25; frames_per_packet * channels as usize]
            },
        };
        buffer.publish(1, raw, ts).unwrap();
    }

    // 最近 30 秒（10s..40s 之后的 [20s, 50s)，即后 300 块）必须完整保留。
    let latest_end = start_ns + 40_000_000_000;
    let window_start = latest_end - MIN_RETENTION_NS;
    let snap = buffer.snapshot_window(window_start, latest_end);
    assert_eq!(
        snap.blocks.len(),
        300,
        "至少应完整保留最近 30 秒的全部音频块"
    );
    assert_eq!(snap.blocks.first().unwrap().timestamp_ns, window_start);
    assert_eq!(snap.blocks.last().unwrap().end_ns(), latest_end);

    // 校验 40 秒时已按 35 秒上限淘汰最旧块，且慢游标能读出准确的 skipped 丢块计数。
    let (count, _) = buffer.stats();
    assert!(count < 400 && count >= 350, "超出 35 秒应淘汰最旧块: count={count}");
    let slow_reads = buffer.read_after(1, 1, 4);
    assert_eq!(slow_reads.len(), 4);
    assert!(slow_reads[0].skipped > 0, "慢游标必须观测到淘汰跳过的块数");
    assert_eq!(slow_reads[1].skipped, 0);

    // 核对静音、数据中断与时间戳错误标记逐块保留。
    let flagged = buffer.snapshot_window(start_ns + 35_000_000_000, start_ns + 35_300_000_000);
    assert_eq!(flagged.blocks.len(), 3);
    assert!(flagged.blocks[0].silent);
    assert!(flagged.blocks[1].discontinuity);
    assert!(flagged.blocks[2].timestamp_error);
}

#[test]
fn mock_disconnect_triggers_backoff_reconnect_and_next_window_recovers() {
    let clock = Arc::new(ManualClock::new(1_000_000_000));
    let buffer = Arc::new(AudioBuffer::new());
    let format = AudioFormat {
        sample_rate: 48_000,
        channels: 2,
    };

    // 第 1 次连接：吐出 5 块正常包后模拟设备拔出（DeviceRemoved）。
    let mut first_steps = make_continuous_steps(1_000_000_000, 5, 48_000, 2, 0.2);
    first_steps.push_back(ScriptStep::Error(AudioError::DeviceRemoved(
        "音频设备已拔出".into(),
    )));

    // 第 2 次重连失败（设备尚未插回）；第 3 次重连成功，从 2.0s 起连续输出 100 块（1 秒完整窗口）。
    let recovered_steps = make_continuous_steps(2_000_000_000, 100, 48_000, 2, 0.3);

    let backend = Arc::new(MockBackend::new(vec![
        OpenPlan::Stream {
            format,
            device_name: "模拟采集卡".into(),
            steps: first_steps,
        },
        OpenPlan::Fail(AudioError::DeviceRemoved("设备尚未重新连接".into())),
        OpenPlan::Stream {
            format,
            device_name: "模拟采集卡".into(),
            steps: recovered_steps,
        },
    ]));

    let mut session = AudioSession::new(
        Arc::clone(&backend) as Arc<dyn AudioBackend>,
        Arc::clone(&clock) as Arc<dyn AudioClock>,
        Arc::clone(&buffer),
        CaptureConfig::new("mock-mic"),
    )
    .unwrap();

    // 第 1 步：建立会话 1、读取 5 块后遇到拔出错误，立即释放流并进入 Reconnecting（attempt=1, 200ms 退避）。
    let hint = session.step();
    assert_eq!(session.session_id(), 1);
    assert_eq!(hint.wait_ns, 200_000_000);
    assert!(matches!(
        buffer.status(),
        AudioStatus::Reconnecting { attempt: 1, .. }
    ));

    // 退避未到期前再调用 step 不应提前重连。
    clock.advance_ms(100);
    let hint = session.step();
    assert_eq!(backend.open_calls(), 1);
    assert_eq!(hint.wait_ns, 100_000_000);

    // 到达首次重试点（+200ms），重连仍失败 -> 指数退避扩大到 400ms（attempt=2）。
    clock.advance_ms(100);
    let hint = session.step();
    assert_eq!(backend.open_calls(), 2);
    assert_eq!(hint.wait_ns, 400_000_000);
    assert!(matches!(
        buffer.status(),
        AudioStatus::Reconnecting { attempt: 2, .. }
    ));

    // 推进到 2.0 秒（超过 400ms 退避），模拟设备重新插回 -> 自动重连成功（session_id=2）并连续吐出 100 块！
    clock.advance_ms(800);
    let _ = session.step();
    let _ = session.step();
    assert_eq!(backend.open_calls(), 3);
    assert_eq!(session.session_id(), 2);
    assert_eq!(
        buffer.status(),
        AudioStatus::Connected {
            device_id: "mock-mic".into(),
            device_name: "模拟采集卡".into(),
            session_id: 2,
            format,
        }
    );

    // 核对第一轮（跨越拔出期）的窗口快照包含故障且数据残缺；
    let broken_window = buffer.snapshot_window(1_000_000_000, 1_500_000_000);
    assert!(broken_window.first_fault_reason().is_some());
    assert_eq!(broken_window.blocks.len(), 5);

    // 核对恢复后的下一个窗口（2.0s..3.0s）：100 块完整连续、零故障、全部来自新会话 2。
    let next_window = buffer.snapshot_window(2_000_000_000, 3_000_000_000);
    assert!(next_window.faults.is_empty(), "恢复后的新窗口不应携带旧故障");
    assert_eq!(next_window.blocks.len(), 100);
    assert!(next_window.blocks.iter().all(|b| b.session_id == 2));
    assert_eq!(next_window.blocks.first().unwrap().timestamp_ns, 2_000_000_000);
    assert_eq!(next_window.blocks.last().unwrap().end_ns(), 3_000_000_000);
}

#[test]
fn stall_timeout_and_format_change_recover_on_next_window() {
    let clock = Arc::new(ManualClock::new(10_000_000_000));
    let buffer = Arc::new(AudioBuffer::new());
    let old_fmt = AudioFormat {
        sample_rate: 48_000,
        channels: 2,
    };
    let new_fmt = AudioFormat {
        sample_rate: 44_100,
        channels: 1,
    };

    // 旧会话产出 2 块 48kHz 双声道后卡死（一直返回 Empty）。
    let first_steps = make_continuous_steps(10_000_000_000, 2, 48_000, 2, 0.2);
    // 重连后设备变为 44.1kHz 单声道，从 15.0s 起连续产出 50 块（500 ms）。
    let mut second_steps = VecDeque::new();
    for i in 0..50u64 {
        second_steps.push_back(ScriptStep::Packet {
            timestamp_ns: Some(15_000_000_000 + i * 10_000_000),
            sample_rate: 44_100,
            channels: 1,
            frames: 441,
            amplitude: 0.4,
            silent: false,
            discontinuity: false,
            timestamp_error: false,
        });
    }

    let backend = Arc::new(MockBackend::new(vec![
        OpenPlan::Stream {
            format: old_fmt,
            device_name: "采集卡".into(),
            steps: first_steps,
        },
        OpenPlan::Stream {
            format: new_fmt,
            device_name: "采集卡".into(),
            steps: second_steps,
        },
    ]));

    let mut session = AudioSession::new(
        Arc::clone(&backend) as Arc<dyn AudioBackend>,
        Arc::clone(&clock) as Arc<dyn AudioClock>,
        Arc::clone(&buffer),
        CaptureConfig::new("mock-mic"),
    )
    .unwrap();

    // 读完前 2 块后空读，尚未到 3 秒超时保持 Connected。
    let _ = session.step();
    clock.advance_ms(2_999);
    let _ = session.step();
    assert!(matches!(
        buffer.status(),
        AudioStatus::Connected {
            session_id: 1,
            format,
            ..
        } if format == old_fmt
    ));

    // 再过 1 ms 达到 3 秒断流阈值 -> 主动断开重连。
    clock.advance_ms(1);
    let _ = session.step();
    assert!(matches!(buffer.status(), AudioStatus::Reconnecting { .. }));

    // 推进到 15.0s 触发重连，新流返回 44.1kHz 单声道格式。
    clock.advance_ms(2_000);
    let _ = session.step();
    assert_eq!(
        buffer.status(),
        AudioStatus::Connected {
            device_id: "mock-mic".into(),
            device_name: "采集卡".into(),
            session_id: 2,
            format: new_fmt,
        }
    );

    // 跨期窗口观测到旧格式 + 故障 + 新格式；下一轮窗口完全是新格式且无故障。
    let spanning = buffer.snapshot_window(10_000_000_000, 15_500_000_000);
    assert!(spanning.first_fault_reason().is_some());
    assert_eq!(spanning.blocks.first().unwrap().sample_rate, 48_000);
    assert_eq!(spanning.blocks.last().unwrap().sample_rate, 44_100);

    let clean_next = buffer.snapshot_window(15_000_000_000, 15_500_000_000);
    assert!(clean_next.faults.is_empty());
    assert_eq!(clean_next.blocks.len(), 50);
    assert!(
        clean_next
            .blocks
            .iter()
            .all(|b| b.sample_rate == 44_100 && b.channels == 1 && b.session_id == 2)
    );
}

#[test]
fn property_repeated_disconnects_and_format_switches_always_recover() {
    let formats = [
        AudioFormat { sample_rate: 8_000, channels: 1 },
        AudioFormat { sample_rate: 44_100, channels: 2 },
        AudioFormat { sample_rate: 48_000, channels: 2 },
        AudioFormat { sample_rate: 96_000, channels: 4 },
        AudioFormat { sample_rate: 192_000, channels: 2 },
    ];

    let clock = Arc::new(ManualClock::new(1_000_000_000));
    let buffer = Arc::new(AudioBuffer::with_limits(BufferLimits::default()));
    let mut plans = Vec::new();
    let mut window_starts = Vec::new();

    for (round, &fmt) in formats.iter().enumerate() {
        let win_start = 1_000_000_000 + (round as u64) * 5_000_000_000;
        window_starts.push((win_start, fmt));
        let mut steps = make_continuous_steps(win_start, 20, fmt.sample_rate, fmt.channels, 0.25);
        // 每轮窗口结束后注入不同类型的故障（拔出 / I/O 错），验证各种错误都能恢复。
        if round + 1 < formats.len() {
            let err = if round % 2 == 0 {
                AudioError::DeviceRemoved("设备热拔插".into())
            } else {
                AudioError::Device("读取缓冲区失败".into())
            };
            steps.push_back(ScriptStep::Error(err));
        }
        plans.push(OpenPlan::Stream {
            format: fmt,
            device_name: format!("模拟设备-{round}"),
            steps,
        });
    }

    let backend = Arc::new(MockBackend::new(plans));
    let mut session = AudioSession::new(
        Arc::clone(&backend) as Arc<dyn AudioBackend>,
        Arc::clone(&clock) as Arc<dyn AudioClock>,
        Arc::clone(&buffer),
        CaptureConfig::new("mock-mic"),
    )
    .unwrap();

    for (round, &(win_start, fmt)) in window_starts.iter().enumerate() {
        let now = clock.now_ns();
        if win_start > now {
            clock.advance_ns(win_start - now);
        }
        let _ = session.step();
        let snap = buffer.snapshot_window(win_start, win_start + 200_000_000);
        assert_eq!(
            snap.blocks.len(),
            20,
            "第 {round} 轮恢复后的窗口应完整收到 20 块"
        );
        assert!(
            snap.blocks
                .iter()
                .all(|b| b.sample_rate == fmt.sample_rate && b.channels == fmt.channels),
            "第 {round} 轮窗口格式应与重连后格式一致"
        );
        // 若存在下一轮，推进足够时间触发下一次重连。
        if round + 1 < window_starts.len() {
            clock.advance_ms(300);
        }
    }
    assert_eq!(session.session_id(), formats.len() as u64);
}

#[test]
fn background_capture_isolates_panic_and_stops_cleanly_without_sleep() {
    // 1. 正常启动并通过 Condvar 等待进入 Connected，随即干净停止。
    let clock = Arc::new(ManualClock::new(1_000_000_000));
    let buffer = Arc::new(AudioBuffer::new());
    let v0 = buffer.status_version();
    let backend = Arc::new(MockBackend::new(vec![OpenPlan::Stream {
        format: AudioFormat {
            sample_rate: 48_000,
            channels: 2,
        },
        device_name: "后台模拟设备".into(),
        steps: make_continuous_steps(1_000_000_000, 3, 48_000, 2, 0.5),
    }]));

    let mut capture = AudioCapture::start_with(
        backend,
        clock,
        Arc::clone(&buffer),
        CaptureConfig::new("mock-mic"),
    )
    .unwrap();

    let mut status = buffer.status();
    let mut ver = v0;
    while !matches!(status, AudioStatus::Connected { .. }) {
        status = buffer.wait_status_change(ver, Duration::from_secs(2));
        ver = buffer.status_version();
    }
    assert!(capture.latest_level().is_some());
    capture.stop();
    assert_eq!(capture.status(), AudioStatus::Stopped);

    // 2. 后端内部 panic 必须被后台线程隔离，调用线程照常运行且状态安全落入 Stopped 并记录故障。
    let panic_clock = Arc::new(ManualClock::new(2_000_000_000));
    let panic_buffer = Arc::new(AudioBuffer::new());
    let mut steps = VecDeque::new();
    steps.push_back(ScriptStep::Panic("模拟底层驱动崩溃"));
    let panic_backend = Arc::new(MockBackend::new(vec![OpenPlan::Stream {
        format: AudioFormat {
            sample_rate: 48_000,
            channels: 2,
        },
        device_name: "崩溃模拟设备".into(),
        steps,
    }]));

    let mut isolated = AudioCapture::start_with(
        panic_backend,
        panic_clock,
        Arc::clone(&panic_buffer),
        CaptureConfig::new("mock-mic"),
    )
    .unwrap();

    let mut status = panic_buffer.status();
    let mut ver = 0;
    while status != AudioStatus::Stopped {
        status = panic_buffer.wait_status_change(ver, Duration::from_secs(2));
        ver = panic_buffer.status_version();
    }
    let snap = panic_buffer.snapshot_window(1_900_000_000, 2_100_000_000);
    assert!(snap.first_fault_reason().is_some());
    isolated.stop();
}

#[cfg(feature = "specta")]
#[test]
fn specta_feature_exports_public_audio_types() {
    fn assert_specta_type<T: specta::Type>() {}
    assert_specta_type::<AudioDeviceInfo>();
    assert_specta_type::<AudioFormat>();
    assert_specta_type::<audio_hub::AudioLevel>();
    assert_specta_type::<AudioStatus>();
}
