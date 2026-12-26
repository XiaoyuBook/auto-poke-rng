//! `audio_hub` 模拟设备与可控时钟行为测试（零 `sleep` 等待）。
//!
//! 覆盖：PCM 解码与边界校验、与 `video_hub` 共用时钟、>=30 秒缓存与淘汰、
//! 系统标记透传、设备拔出/读取失败/无数据超时后的自动重连与下一轮恢复、
//! 格式变化以及后台线程异常隔离。

use audio_hub::{
    AudioBackend, AudioBuffer, AudioCapture, AudioClock, AudioDeviceInfo, AudioError, AudioFormat,
    AudioSession, AudioStatus, AudioStream, BufferLimits, CaptureConfig, MIN_RETENTION_NS,
    RawAudioPacket, ReadPoll, SampleFormat, SystemClock, decode_pcm, decode_pcm_checked,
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
        open_delay_ns: u64,
    },
    Fail {
        error: AudioError,
        open_delay_ns: u64,
    },
}

struct MockBackend {
    plans: Mutex<VecDeque<OpenPlan>>,
    open_calls: AtomicU64,
    clock: Option<Arc<ManualClock>>,
}

impl MockBackend {
    fn new(plans: Vec<OpenPlan>) -> Self {
        Self {
            plans: Mutex::new(plans.into()),
            open_calls: AtomicU64::new(0),
            clock: None,
        }
    }

    fn with_clock(plans: Vec<OpenPlan>, clock: Arc<ManualClock>) -> Self {
        Self {
            plans: Mutex::new(plans.into()),
            open_calls: AtomicU64::new(0),
            clock: Some(clock),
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
                open_delay_ns,
            }) => {
                if open_delay_ns > 0
                    && let Some(clock) = &self.clock
                {
                    clock.advance_ns(open_delay_ns);
                }
                Ok(Box::new(MockStream {
                    format,
                    device_name,
                    steps,
                }))
            }
            Some(OpenPlan::Fail {
                error,
                open_delay_ns,
            }) => {
                if open_delay_ns > 0
                    && let Some(clock) = &self.clock
                {
                    clock.advance_ns(open_delay_ns);
                }
                Err(error)
            }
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
            open_delay_ns: 0,
        },
        OpenPlan::Fail {
            error: AudioError::DeviceRemoved("设备尚未重新连接".into()),
            open_delay_ns: 0,
        },
        OpenPlan::Stream {
            format,
            device_name: "模拟采集卡".into(),
            steps: recovered_steps,
            open_delay_ns: 0,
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
            open_delay_ns: 0,
        },
        OpenPlan::Stream {
            format: new_fmt,
            device_name: "采集卡".into(),
            steps: second_steps,
            open_delay_ns: 0,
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
            open_delay_ns: 0,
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
    // 1. 正常启动并通过 Condvar 显式等待进入 Connected 且发布首块音量表，随即干净停止（R.4）。
    let clock = Arc::new(ManualClock::new(1_000_000_000));
    let buffer = Arc::new(AudioBuffer::new());
    let backend = Arc::new(MockBackend::new(vec![OpenPlan::Stream {
        format: AudioFormat {
            sample_rate: 48_000,
            channels: 2,
        },
        device_name: "后台模拟设备".into(),
        steps: make_continuous_steps(1_000_000_000, 3, 48_000, 2, 0.5),
        open_delay_ns: 0,
    }]));

    let mut capture = AudioCapture::start_with(
        backend,
        clock,
        Arc::clone(&buffer),
        CaptureConfig::new("mock-mic"),
    )
    .unwrap();

    let status = buffer.wait_status(
        |s| matches!(s, AudioStatus::Connected { .. }),
        Duration::from_secs(2),
    );
    assert!(matches!(status, AudioStatus::Connected { .. }));
    let level = buffer.wait_level(Duration::from_secs(2));
    assert!(level.is_some(), "首块发布后应可读取实时音量表");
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
        open_delay_ns: 0,
    }]));

    let mut isolated = AudioCapture::start_with(
        panic_backend,
        panic_clock,
        Arc::clone(&panic_buffer),
        CaptureConfig::new("mock-mic"),
    )
    .unwrap();

    let stopped = panic_buffer.wait_status(|s| *s == AudioStatus::Stopped, Duration::from_secs(2));
    assert_eq!(stopped, AudioStatus::Stopped);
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

/// P2-1 反例与属性测试：
/// 无论 `open_stream` 自身耗时多久（含 >= 3 秒断流超时），成功返回后首读 `Empty` 仍必须保持 `Connected`，
/// 断流计时与失败退避起点均须从 `open_stream` 返回时刻起算。
#[test]
fn property_slow_open_stream_does_not_immediately_stall_or_eat_backoff() {
    let format = AudioFormat {
        sample_rate: 48_000,
        channels: 2,
    };

    // 枚举不同打开耗时（含 0ms、临界 3000ms、超过断流阈值的 3500ms 与 8000ms）。
    for open_delay_ms in [0u64, 500, 2_999, 3_000, 3_500, 8_000] {
        // 1) 成功路径：open_stream 返回后首次读取 Empty，必须保持 Connected 且后续能收到数据。
        let start_ns = 1_000_000_000_u64;
        let clock = Arc::new(ManualClock::new(start_ns));
        let buffer = Arc::new(AudioBuffer::new());

        let mut steps = VecDeque::new();
        steps.push_back(ScriptStep::Packet {
            timestamp_ns: Some(start_ns + (open_delay_ms + 100) * 1_000_000),
            sample_rate: 48_000,
            channels: 2,
            frames: 480,
            amplitude: 0.3,
            silent: false,
            discontinuity: false,
            timestamp_error: false,
        });
        // 构造一个先返回 Empty、下一次返回数据包的流。
        struct DelayedFirstPacketStream {
            format: AudioFormat,
            yielded_empty: bool,
            next_steps: VecDeque<ScriptStep>,
        }
        impl AudioStream for DelayedFirstPacketStream {
            fn format(&self) -> AudioFormat {
                self.format
            }
            fn device_name(&self) -> &str {
                "慢启动设备"
            }
            fn read_packet(&mut self, clock: &dyn AudioClock) -> Result<ReadPoll, AudioError> {
                if !self.yielded_empty {
                    self.yielded_empty = true;
                    return Ok(ReadPoll::Empty);
                }
                match self.next_steps.pop_front() {
                    None => Ok(ReadPoll::Empty),
                    Some(ScriptStep::Packet {
                        timestamp_ns,
                        sample_rate,
                        channels,
                        frames,
                        amplitude,
                        silent,
                        discontinuity,
                        timestamp_error,
                    }) => Ok(ReadPoll::Packet(RawAudioPacket {
                        timestamp_ns: timestamp_ns.unwrap_or_else(|| clock.now_ns()),
                        sample_rate,
                        channels,
                        silent,
                        discontinuity,
                        timestamp_error,
                        samples: vec![amplitude; frames * channels as usize],
                    })),
                    _ => unreachable!(),
                }
            }
        }
        struct SlowOpenSuccessBackend {
            clock: Arc<ManualClock>,
            delay_ns: u64,
            format: AudioFormat,
            steps: Mutex<Option<VecDeque<ScriptStep>>>,
        }
        impl AudioBackend for SlowOpenSuccessBackend {
            fn list_devices(&self) -> Result<Vec<AudioDeviceInfo>, AudioError> {
                Ok(vec![])
            }
            fn open_stream(
                &self,
                _device_id: &str,
                _clock: &dyn AudioClock,
            ) -> Result<Box<dyn AudioStream>, AudioError> {
                self.clock.advance_ns(self.delay_ns);
                Ok(Box::new(DelayedFirstPacketStream {
                    format: self.format,
                    yielded_empty: false,
                    next_steps: self.steps.lock().unwrap().take().unwrap_or_default(),
                }))
            }
        }

        let backend = Arc::new(SlowOpenSuccessBackend {
            clock: Arc::clone(&clock),
            delay_ns: open_delay_ms * 1_000_000,
            format,
            steps: Mutex::new(Some(steps)),
        });
        let mut session = AudioSession::new(
            backend,
            Arc::clone(&clock) as Arc<dyn AudioClock>,
            Arc::clone(&buffer),
            CaptureConfig::new("slow-mic"),
        )
        .unwrap();

        let _ = session.step();
        assert_eq!(
            buffer.status(),
            AudioStatus::Connected {
                device_id: "slow-mic".into(),
                device_name: "慢启动设备".into(),
                session_id: 1,
                format,
            },
            "open_delay_ms={open_delay_ms}: 打开后首读 Empty 不应误判断流"
        );

        // 推进 100ms 后应能正常收到该流的音频块，会话代数不变。
        clock.advance_ms(100);
        let _ = session.step();
        assert_eq!(session.session_id(), 1);
        let reads = buffer.read_after(1, 0, 10);
        assert_eq!(reads.len(), 1, "open_delay_ms={open_delay_ms}: 应正常收到音频块");

        // 2) 失败路径：open_stream 慢失败时，退避必须从返回时刻起算（完整 200ms，不被打开耗时吃掉）。
        let fail_clock = Arc::new(ManualClock::new(start_ns));
        let fail_buffer = Arc::new(AudioBuffer::new());
        let fail_backend = Arc::new(MockBackend::with_clock(
            vec![OpenPlan::Fail {
                error: AudioError::DeviceRemoved("打开超时失败".into()),
                open_delay_ns: open_delay_ms * 1_000_000,
            }],
            Arc::clone(&fail_clock),
        ));
        let mut fail_session = AudioSession::new(
            fail_backend,
            Arc::clone(&fail_clock) as Arc<dyn AudioClock>,
            Arc::clone(&fail_buffer),
            CaptureConfig::new("slow-mic"),
        )
        .unwrap();

        let hint = fail_session.step();
        let returned_at = start_ns + open_delay_ms * 1_000_000;
        assert_eq!(
            hint.wait_ns, 200_000_000,
            "open_delay_ms={open_delay_ms}: 退避等待不应被 open_stream 耗时消耗"
        );
        assert_eq!(
            fail_buffer.status(),
            AudioStatus::Reconnecting {
                device_id: "slow-mic".into(),
                attempt: 1,
                last_error: "打开超时失败".into(),
                next_retry_at_ns: returned_at + 200_000_000,
            }
        );
    }
}

/// P2-2 反例与属性测试：
/// 所有受支持的高采样率、多声道、短块流以及显式小于 30 秒的 limits 配置都必须至少保留最近 30 秒。
#[test]
fn property_buffer_retains_30s_across_high_rate_multichannel_short_packets_and_floor() {
    // 1. with_limits 即使传入小于 30 秒的 retention_ns，也必须强制执行 MIN_RETENTION_NS 保底。
    let tiny_limits_buf = AudioBuffer::with_limits(BufferLimits {
        retention_ns: 5_000_000_000,
        max_bytes: 1024,
        max_blocks: 10,
    });
    let base_start = 10_000_000_000_u64;
    for i in 0..320u64 {
        let ts = base_start + i * 100_000_000;
        tiny_limits_buf
            .publish(
                1,
                RawAudioPacket {
                    timestamp_ns: ts,
                    sample_rate: 48_000,
                    channels: 2,
                    silent: false,
                    discontinuity: false,
                    timestamp_error: false,
                    samples: vec![0.1; 4_800 * 2],
                },
                ts,
            )
            .unwrap();
    }
    let latest_end = base_start + 32_000_000_000;
    let snap = tiny_limits_buf.snapshot_window(latest_end - MIN_RETENTION_NS, latest_end);
    assert_eq!(
        snap.blocks.len(),
        300,
        "with_limits 传入小于 30 秒参数时仍须执行 30 秒强制保底"
    );

    // 2. 高采样率与多声道格式（原 64 MiB 固定上限会导致仅剩 11~22 秒）必须完整保留最近 30 秒。
    let heavy_formats: &[(u32, u32, u64)] = &[
        (96_000, 8, 100),  // 3.072 MB/s -> 原 64 MiB 仅留 ~22s
        (384_000, 2, 100), // 3.072 MB/s -> 原 64 MiB 仅留 ~22s
        (48_000, 32, 100), // 6.144 MB/s -> 原 64 MiB 仅留 ~11s
    ];
    for &(rate, channels, packet_ms) in heavy_formats {
        let buf = AudioBuffer::new();
        let frames = (rate as u64 * packet_ms / 1000) as usize;
        let packets_for_31s = (31_000 / packet_ms) as u64;
        for i in 0..packets_for_31s {
            let ts = base_start + i * packet_ms * 1_000_000;
            buf.publish(
                1,
                RawAudioPacket {
                    timestamp_ns: ts,
                    sample_rate: rate,
                    channels,
                    silent: false,
                    discontinuity: false,
                    timestamp_error: false,
                    samples: vec![0.05; frames * channels as usize],
                },
                ts,
            )
            .unwrap();
        }
        let end = base_start + packets_for_31s * packet_ms * 1_000_000;
        let snap = buf.snapshot_window(end - MIN_RETENTION_NS, end);
        let expected_packets = (30_000 / packet_ms) as usize;
        assert_eq!(
            snap.blocks.len(),
            expected_packets,
            "格式 {rate}Hz/{channels}ch 必须完整保留最近 30 秒（期望 {expected_packets} 块，实际 {} 块）",
            snap.blocks.len()
        );
    }

    // 3. 短块（2 ms / 块，30 秒需 15,000 块，远超原 8,192 块上限）必须完整保留最近 30 秒。
    let short_buf = AudioBuffer::new();
    let packet_ms = 2u64;
    let frames = (48_000 * packet_ms / 1000) as usize; // 96 帧
    let total_packets = 15_500u64; // 31 秒
    for i in 0..total_packets {
        let ts = base_start + i * packet_ms * 1_000_000;
        short_buf
            .publish(
                1,
                RawAudioPacket {
                    timestamp_ns: ts,
                    sample_rate: 48_000,
                    channels: 2,
                    silent: false,
                    discontinuity: false,
                    timestamp_error: false,
                    samples: vec![0.1; frames * 2],
                },
                ts,
            )
            .unwrap();
    }
    let end = base_start + total_packets * packet_ms * 1_000_000;
    let snap = short_buf.snapshot_window(end - MIN_RETENTION_NS, end);
    assert_eq!(
        snap.blocks.len(),
        15_000,
        "2 ms 短块必须完整保留最近 30 秒（15,000 块）"
    );
    // 4. 全受支持格式网格（含极端 384 kHz × 32 ch 与 0.5 ms 极短块）动态预算属性检查。
    let limits = BufferLimits::default();
    for rate in [8_000_u32, 44_100, 48_000, 96_000, 192_000, 384_000] {
        for channels in [1_u32, 2, 8, 16, 32] {
            let bytes_for_30s = (rate as u128) * (channels as u128) * 4 * 30;
            let one_10ms_block_bytes = ((rate / 100) * channels * 4) as usize;
            let budget = limits.effective_max_bytes(rate, channels, one_10ms_block_bytes) as u128;
            assert!(
                budget >= bytes_for_30s,
                "{rate}Hz/{channels}ch 字节预算 {budget} 不足 30 秒需求 {bytes_for_30s}"
            );
        }
    }
    for packet_us in [500_u64, 1_000, 2_000, 5_000, 10_000, 100_000] {
        let block_dur_ns = packet_us * 1_000;
        let blocks_for_30s = (MIN_RETENTION_NS as u128).div_ceil(block_dur_ns as u128) as usize;
        let budget = limits.effective_max_blocks(block_dur_ns);
        assert!(
            budget >= blocks_for_30s,
            "块长 {packet_us}us 的块数预算 {budget} 不足 30 秒需求 {blocks_for_30s}"
        );
    }
}

/// P3 反例与属性测试：
/// 采集流中出现 NaN / +Inf / -Inf 样本时，归零清洗的同时必须将该块标记为 `discontinuity = true`，
/// 防止损坏数据被下游误当作正常静音或未出闪。
#[test]
fn property_non_finite_samples_are_zeroed_and_marked_discontinuity() {
    // 1. decode_pcm_checked 对非有限浮点样本报告 had_non_finite=true，对正常样本报告 false。
    let mut clean_raw = Vec::new();
    for v in [0.25_f32, -0.5, 1.5, -2.0] {
        clean_raw.extend_from_slice(&v.to_le_bytes());
    }
    let clean = decode_pcm_checked(Some(&clean_raw), 4, SampleFormat::F32, false).unwrap();
    assert!(!clean.had_non_finite);
    assert_eq!(clean.samples, vec![0.25, -0.5, 1.0, -1.0]);

    for bad in [f32::NAN, f32::INFINITY, f32::NEG_INFINITY] {
        let mut raw = Vec::new();
        for v in [0.25_f32, bad] {
            raw.extend_from_slice(&v.to_le_bytes());
        }
        let decoded = decode_pcm_checked(Some(&raw), 2, SampleFormat::F32, false).unwrap();
        assert!(decoded.had_non_finite, "{bad:?} 必须触发 had_non_finite=true");
        assert_eq!(decoded.samples, vec![0.25, 0.0]);
    }

    // 2. AudioBuffer::publish 同样对直接送入的非有限样本归零清洗并置 discontinuity=true。
    let buffer = AudioBuffer::new();
    for (idx, bad) in [f32::NAN, f32::INFINITY, f32::NEG_INFINITY]
        .into_iter()
        .enumerate()
    {
        let ts = 5_000_000_000 + (idx as u64) * 10_000_000;
        let block = buffer
            .publish(
                1,
                RawAudioPacket {
                    timestamp_ns: ts,
                    sample_rate: 48_000,
                    channels: 2,
                    silent: false,
                    discontinuity: false,
                    timestamp_error: false,
                    samples: vec![0.25, bad, -0.5, 0.1],
                },
                ts,
            )
            .unwrap();
        assert!(
            block.discontinuity,
            "含非有限样本 {bad:?} 的音频块必须标记 discontinuity=true"
        );
        assert!(
            block.samples.iter().all(|v| v.is_finite()),
            "发布后的样本必须全部归零清洗为有限数"
        );
        assert_eq!(block.samples[1], 0.0);
    }
}
