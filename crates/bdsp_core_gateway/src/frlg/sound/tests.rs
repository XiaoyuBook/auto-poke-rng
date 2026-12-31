//! 用合成的录音核对后台判闪：时刻由用例给出，不读真实时钟（R.4）。
use super::*;
use audio_hub::RawAudioPacket;
use frlg_automation::sound::{
    ENHANCED_REFERENCE_WAV, SHINY_ENHANCED_THRESHOLD, load_reference_wav_bytes,
};
use std::{f32::consts::TAU, time::Instant};

const MS: u64 = 1_000_000;
const RATE: usize = 48_000;
const BLOCK_MS: u64 = 20;
/// 与附录 B.2 相同的一段：从触发键听 11.6 秒，音效在 9.82 秒处。
const FROM: u64 = 50_000 * MS;
const UNTIL: u64 = FROM + 11_600 * MS;
const CHIME: u64 = FROM + 9_820 * MS;

/// 一段录音：固定的背景噪声，`chimes` 处叠上闪光音效。
struct Tape {
    chimes: Vec<u64>,
    chime: Vec<f32>,
}

impl Tape {
    fn new(chimes: &[u64]) -> Self {
        Self {
            chimes: chimes.to_vec(),
            chime: load_reference_wav_bytes(ENHANCED_REFERENCE_WAV)
                .unwrap()
                .samples,
        }
    }

    /// 从 `at` 起 20 毫秒的双声道声音。
    fn block(&self, at: u64) -> RawAudioPacket {
        let first = (at / MS) as usize * RATE / 1000;
        let frames = BLOCK_MS as usize * RATE / 1000;
        let mut samples = Vec::with_capacity(frames * 2);
        for frame in first..first + frames {
            let mut mixed = (frame as u64 ^ 0x5DEE_CE66).wrapping_mul(0x9E37_79B9_7F4A_7C15);
            mixed = (mixed ^ (mixed >> 29)).wrapping_mul(0xBF58_476D_1CE4_E5B9);
            let noise = ((mixed >> 40) as f32 / (1 << 23) as f32 - 1.0) * 0.02;
            for channel in 0..2 {
                let chime = self.chimes.iter().filter_map(|start| {
                    let offset = frame.checked_sub((start / MS) as usize * RATE / 1000)?;
                    self.chime.get(offset * 2 + channel)
                });
                samples.push(noise + chime.sum::<f32>());
            }
        }
        RawAudioPacket {
            timestamp_ns: at,
            sample_rate: RATE as u32,
            channels: 2,
            silent: false,
            discontinuity: false,
            timestamp_error: false,
            samples,
        }
    }

    /// 录下 `from` 到 `until`，跳过 `lost` 里的几段。每段缺失都留下一条故障，之后换新的连接代。
    fn record(&self, buffer: &AudioBuffer, from: u64, until: u64, lost: &[(u64, u64)]) {
        for at in (from..until).step_by((BLOCK_MS * MS) as usize) {
            let session = 1 + lost.iter().filter(|part| part.0 <= at).count() as u64;
            if let Some(part) = lost.iter().find(|part| (part.0..part.1).contains(&at)) {
                if at - part.0 < BLOCK_MS * MS {
                    buffer.record_fault(at, session, "录音设备已断开");
                }
                continue;
            }
            let arrived = at + BLOCK_MS * MS;
            buffer.publish(session, self.block(at), arrived).unwrap();
        }
    }
}

fn result(progress: Listening) -> WindowEvaluation {
    match progress {
        Listening::Done(result) => result,
        other => panic!("还没有结论：{other:?}"),
    }
}

// SPEC-FRLG / AUT.1：边录边判，音效放完后很快就知道，远早于监听结束，出场键因此来得及不按。
#[test]
fn a_chime_is_known_well_before_the_window_ends() {
    let (tape, buffer) = (Tape::new(&[CHIME]), AudioBuffer::new());
    let mut judge = Judge::new(FROM, UNTIL);
    let mut first = None;
    // 名字认出来时才开始判断，之前的声音已经在缓存里。
    tape.record(&buffer, FROM - 200 * MS, FROM + 9_400 * MS, &[]);
    for now in (FROM + 9_400 * MS..UNTIL).step_by(100 * MS as usize) {
        match judge.step(&buffer, now) {
            Listening::Pending => assert_eq!(first, None, "听到之后不能变回没有结论"),
            Listening::Lost => panic!("录音是完整的"),
            Listening::Shiny => {
                first.get_or_insert(now);
            }
            Listening::Done(result) => panic!("还没听完就下了结论：{result:?}"),
        }
        tape.record(&buffer, now, now + 100 * MS, &[]);
    }
    let first = first.expect("应当提前听到");
    assert!(first <= CHIME + 1_000 * MS && first + 700 * MS < UNTIL);
    // 最后一块到达之前不下最终结论。
    assert_eq!(judge.step(&buffer, UNTIL), Listening::Shiny);
    tape.record(&buffer, UNTIL, UNTIL + 100 * MS, &[]);
    let heard = result(judge.step(&buffer, UNTIL + 100 * MS));
    assert_eq!(heard.outcome, SoundOutcome::Heard);
    let fields = heard.log_fields();
    assert!((fields.enhanced_offset_seconds.unwrap() - 9.82).abs() < 0.02);
    assert!(fields.original_score.is_some());
    assert!((fields.seconds.unwrap() - 11.6).abs() < 0.01);
}

// SPEC-FRLG：普通遭遇听完才说“没听到”，两套分数都要有，供复核阈值。
#[test]
fn an_ordinary_battle_is_only_settled_at_the_end() {
    let (tape, buffer) = (Tape::new(&[]), AudioBuffer::new());
    let mut judge = Judge::new(FROM, UNTIL);
    tape.record(&buffer, FROM, UNTIL, &[]);
    for now in [UNTIL - 2_000 * MS, UNTIL - 1, UNTIL, UNTIL + TAIL_NS - 1] {
        assert_eq!(judge.step(&buffer, now), Listening::Pending);
    }
    tape.record(&buffer, UNTIL, UNTIL + 20 * MS, &[]);
    let quiet = result(judge.step(&buffer, UNTIL + 20 * MS));
    assert_eq!(quiet.outcome, SoundOutcome::NotHeard);
    assert!(quiet.enhanced.unwrap().score < SHINY_ENHANCED_THRESHOLD);
    assert!(quiet.original.is_some());
}

// SPEC-FRLG：中途断开就不能断定没有出闪。断开前后完整听到的音效仍然算数。重连后的下一段恢复正常。
#[test]
fn a_lost_connection_is_unclear_until_the_next_round() {
    let next = (UNTIL + 5_000 * MS, UNTIL + 16_600 * MS);
    for (lost, chime, expected) in [
        (FROM + 3_000 * MS, None, "unclear"),
        (UNTIL - 300 * MS, None, "unclear"),
        (FROM + 3_000 * MS, Some(CHIME), "heard"),
        (UNTIL - 800 * MS, Some(CHIME), "heard"),
        (CHIME + 100 * MS, Some(CHIME), "unclear"),
    ] {
        let tape = Tape::new(chime.as_slice());
        let buffer = AudioBuffer::new();
        let mut judge = Judge::new(FROM, UNTIL);
        let lost = [(lost, lost + 600 * MS)];
        for now in (FROM..UNTIL + 1).step_by(200 * MS as usize) {
            judge.step(&buffer, now);
            tape.record(&buffer, now, now + 200 * MS, &lost);
        }
        // 结束时还断着的，等到期限为止。
        let first = result(judge.step(&buffer, UNTIL + TAIL_NS)).to_json();
        assert_eq!(first["result"], expected, "{lost:?} {chime:?}");
        if expected == "unclear" {
            assert_eq!(first["reason"], "录音设备已断开");
        }
        tape.record(&buffer, next.0, next.1 + 20 * MS, &[(0, 0)]);
        let mut judge = Judge::new(next.0, next.1);
        let second = result(judge.step(&buffer, next.1 + 20 * MS));
        assert_eq!(second.outcome, SoundOutcome::NotHeard, "{lost:?}");
    }
}

// SPEC-FRLG：设备不给数据、一直连不上、只给静音，到期都要有结论，并写明原因。
#[test]
fn a_silent_or_missing_device_always_ends_unclear() {
    let device_id = || "mic".to_owned();
    let retrying = AudioStatus::Reconnecting {
        device_id: device_id(),
        attempt: 3,
        last_error: "找不到录音设备".into(),
        next_retry_at_ns: 0,
    };
    let connecting = AudioStatus::Connecting {
        device_id: device_id(),
    };
    // 此刻没有连着设备时，听到终点就结束，不用再等期限。
    for (status, end, reason) in [
        (AudioStatus::Idle, UNTIL + TAIL_NS, "窗口内没有音频数据"),
        (connecting, UNTIL, "录音设备还没有接通"),
        (retrying, UNTIL, "找不到录音设备"),
    ] {
        let buffer = AudioBuffer::new();
        buffer.set_status(status);
        let mut judge = Judge::new(FROM, UNTIL);
        assert_eq!(judge.step(&buffer, end - 1), Listening::Pending);
        let ended = result(judge.step(&buffer, end)).to_json();
        assert_eq!(
            (&ended["result"], &ended["reason"]),
            (&"unclear".into(), &reason.into())
        );
    }
    let buffer = AudioBuffer::new();
    for at in (FROM..UNTIL + 20 * MS).step_by(20 * MS as usize) {
        let mut block = Tape::new(&[]).block(at);
        block.samples.fill(0.0);
        buffer.publish(1, block, at + 20 * MS).unwrap();
    }
    let ended = result(Judge::new(FROM, UNTIL).step(&buffer, UNTIL + 20 * MS)).to_json();
    assert_eq!(ended["reason"], "音频静音或音量过低");
}

// SPEC-FRLG：判断线程异常退出时也要给出结论，流程才不会一直等在投球之前。已经听到的仍然算听到。
#[test]
fn a_broken_worker_still_gives_a_verdict() {
    for (before, expected) in [(Listening::Pending, "unclear"), (Listening::Shiny, "heard")] {
        let shared = Arc::new(Shared::default());
        shared.set(before);
        let finish = Finish(shared.clone());
        let broken = thread::spawn(move || {
            let _finish = finish;
            panic!("模拟判断线程异常");
        });
        assert!(broken.join().is_err());
        let ended = result(shared.state.lock().unwrap().0.clone());
        assert_eq!(ended.to_json()["result"], expected);
    }
}

// SPEC-FRLG：打不开录音功能时每一轮都立即得到“没听清”和原因，不影响运行。
#[test]
fn a_system_without_recording_reports_every_round() {
    let sound = Sound::open(None, "mic");
    for _ in 0..2 {
        sound.listen(Duration::ZERO, Duration::from_secs(12));
        let ended = result(sound.heard()).to_json();
        assert_eq!(ended["reason"], "此系统不支持录音");
    }
}

// SPEC-FRLG：原定的出场时刻要当场知道录音是否已经坏了。逐条核对算作坏了的情形，正常录音不算。
#[test]
fn a_spoiled_recording_is_known_at_once() {
    let now = FROM + 10_000 * MS;
    let spoiled_by = |edit: &dyn Fn(&AudioBuffer)| {
        let buffer = AudioBuffer::new();
        edit(&buffer);
        spoiled(&buffer.snapshot_window(FROM, UNTIL), FROM, now)
    };
    let tape = Tape::new(&[]);
    let marked = |at: u64, mark: &dyn Fn(&mut RawAudioPacket)| {
        spoiled_by(&|buffer| {
            for start in (FROM..now).step_by((BLOCK_MS * MS) as usize) {
                let mut block = tape.block(start);
                if start == FROM + at * MS {
                    mark(&mut block);
                }
                buffer.publish(1, block, start + BLOCK_MS * MS).unwrap();
            }
        })
    };
    let lost = |from: u64, until: u64| {
        spoiled_by(&|buffer| {
            let lost = [(FROM + from * MS, FROM + until * MS)];
            tape.record(buffer, FROM, now, &lost);
        })
    };
    // 正常录音、最后一小块还没到，都还可能得出“没听到”。
    assert_eq!(marked(0, &|_| {}), None);
    // 从监听开始到这一刻一直静音，说法与听完整段时一致。
    let silence = spoiled_by(&|buffer| {
        for start in (FROM..now).step_by((BLOCK_MS * MS) as usize) {
            let mut block = tape.block(start);
            block.samples.fill(0.0);
            buffer.publish(1, block, start + BLOCK_MS * MS).unwrap();
        }
    });
    assert_eq!(silence.unwrap(), "音频静音或音量过低");
    let recorded = |from: u64, until: u64| {
        spoiled_by(&|buffer| tape.record(buffer, FROM + from * MS, FROM + until * MS, &[]))
    };
    assert_eq!(recorded(0, 9_500), None);
    assert_eq!(recorded(100, 10_000), None);
    // 断开过，不论是否已经重连。
    for (from, until) in [(20, 600), (5_000, 5_600), (9_900, 12_000)] {
        assert_eq!(lost(from, until).unwrap(), "录音设备已断开");
    }
    // 没接通、开头缺一截、迟迟没有新的声音。
    let connecting = spoiled_by(&|buffer| {
        buffer.set_status(AudioStatus::Connecting {
            device_id: "mic".into(),
        })
    });
    assert_eq!(connecting.unwrap(), "录音设备还没有接通");
    assert_eq!(recorded(400, 10_000).unwrap(), "音频未覆盖完整遭遇窗口");
    assert_eq!(recorded(0, 8_900).unwrap(), "录音设备没有给出声音");
    assert_eq!(spoiled_by(&|_| {}).unwrap(), "录音设备没有给出声音");
    // 采集端自己报告的丢数据，以及没有留下故障记录的缺口。
    assert_eq!(
        marked(3_000, &|block| block.discontinuity = true).unwrap(),
        "音频采集端报告数据不连续"
    );
    assert_eq!(
        marked(3_000, &|block| block.timestamp_error = true).unwrap(),
        "音频采集端报告时间戳不可靠"
    );
    assert_eq!(
        marked(3_000, &|block| block.sample_rate = 44_100).unwrap(),
        "音频格式变化"
    );
    let gap = spoiled_by(&|buffer| {
        tape.record(buffer, FROM, FROM + 3_000 * MS, &[]);
        tape.record(buffer, FROM + 3_200 * MS, now, &[]);
    });
    assert_eq!(gap.unwrap(), "音频时间不连续");
}

// SPEC-FRLG：报告过录音不完整，出场键就可能已经切断音效，之后补齐了数据也只能算没听清。听到仍然算听到。
#[test]
fn a_spoiled_recording_never_ends_as_not_heard() {
    for (outcome, expected) in [
        (SoundOutcome::NotHeard, "unclear"),
        (SoundOutcome::Heard, "heard"),
    ] {
        let shared = Shared::default();
        assert_eq!(shared.spoil("录音设备已断开".into()), Listening::Lost);
        shared.set(Listening::Pending);
        assert_eq!(shared.progress(), Listening::Lost);
        let ended = WindowEvaluation {
            outcome,
            ..WindowEvaluation::unclear("")
        };
        shared.set(Listening::Done(ended));
        assert_eq!(result(shared.progress()).to_json()["result"], expected);
    }
    // 先有了结论的以结论为准。
    let shared = Shared::default();
    shared.set(Listening::Shiny);
    assert_eq!(shared.spoil("录音设备已断开".into()), Listening::Shiny);
}

/// 声音落在哪里：由声道序号、声道数和各声道相同时的样本值给出实际的样本值。
type Voice = fn(u32, u32, f32) -> f32;

const VOICES: [(&str, Voice); 4] = [
    ("各声道相同", |_, _, value| value),
    ("只有第一个声道", |channel, _, value| {
        if channel == 0 { value } else { 0.0 }
    }),
    ("只有最后一个声道", |channel, channels, value| {
        if channel + 1 == channels { value } else { 0.0 }
    }),
    ("只有负半周", |_, _, value| -value.abs()),
];

/// 一段单一音高的录音：`FROM` 起先静音 `quiet` 毫秒，再以 `level` 的峰值响到 `until` 毫秒。
fn hum(quiet: u64, level: f32, until: u64, rate: u32, channels: u32, block_ms: u64) -> AudioBuffer {
    hum_by(VOICES[0].1, quiet, level, until, (rate, channels, block_ms))
}

/// 同 [`hum`]，另外指定声音落在哪里。`format` 是采样率、声道数和每块的毫秒数。
fn hum_by(
    voice: Voice,
    quiet: u64,
    level: f32,
    until: u64,
    format: (u32, u32, u64),
) -> AudioBuffer {
    let (rate, channels, block_ms) = format;
    let buffer = AudioBuffer::new();
    for at in (0..until).step_by(block_ms as usize) {
        let frames = block_ms * u64::from(rate) / 1000;
        let mut samples = Vec::with_capacity((frames * u64::from(channels)) as usize);
        for frame in at * u64::from(rate) / 1000..at * u64::from(rate) / 1000 + frames {
            // 每秒约 125 圈，每圈的第一个点正好在峰值上。
            let turn = (frame % (u64::from(rate) / 125)) as f32 / (rate / 125) as f32;
            let loud = frame >= quiet * u64::from(rate) / 1000;
            let value = if loud {
                level * (turn * TAU).cos()
            } else {
                0.0
            };
            samples.extend((0..channels).map(|channel| voice(channel, channels, value)));
        }
        let block = RawAudioPacket {
            timestamp_ns: FROM + at * MS,
            sample_rate: rate,
            channels,
            silent: false,
            discontinuity: false,
            timestamp_error: false,
            samples,
        };
        let arrived = FROM + (at + block_ms) * MS;
        buffer.publish(1, block, arrived).unwrap();
    }
    buffer
}

// SPEC-FRLG：正常录音在原定的出场时刻不能当成静音，否则听得清的一轮也会切断音效。
// 各类目标的监听长度、常见格式、开头静音的长短和到达的延迟逐一组合，音量低到刚过下限。
// 只有一个声道有声音、只有负半周的录音同样算有声音。
#[test]
fn an_ordinary_recording_is_never_taken_for_silence() {
    let mut checked = 0;
    // 原定的出场时刻从监听开始算起：游走最短，其余是各类目标的固定等待。
    for usual in [1_050, 1_600, 5_552, 7_052, 10_052, 14_052] {
        for format in [(8_000, 1, 20), (44_100, 2, 10), (48_000, 2, 40)] {
            for late in [0, 100, 400] {
                let until = usual - late;
                // 开头一小段静音，或大半段都很安静，临近这一刻才有声音。
                for quiet in [0, 300, 600, until - 100] {
                    for level in [0.00096, 0.001, 0.02, 1.0] {
                        // 声音落在哪里与晚到多久无关，其余几种只在最轻的音量下各查一遍。
                        let all = late == 100 && level == 0.00096;
                        for (name, voice) in &VOICES[..if all { VOICES.len() } else { 1 }] {
                            let buffer = hum_by(*voice, quiet, level, until, format);
                            let window = buffer.snapshot_window(FROM, UNTIL + 5_000 * MS);
                            let verdict = spoiled(&window, FROM, FROM + usual * MS);
                            let context = format!("{usual} {format:?} {late} {quiet} {level}");
                            assert_eq!(verdict, None, "{context} {name}");
                            checked += 1;
                        }
                    }
                }
            }
        }
    }
    assert_eq!(checked, 6 * 3 * 3 * 4 * 4 + 6 * 3 * 4 * 3);
}

// SPEC-FRLG：音量下限与听完整段时相同，正好卡在两侧的音量要得到同样的说法。
// 录音比参考音效还短时不判，听完也不会有“没听到”。
#[test]
fn silence_is_judged_like_the_whole_window() {
    for (level, quiet) in [(0.0, true), (0.00094, true), (0.00096, false)] {
        let buffer = hum(0, level, 11_640, 48_000, 2, 20);
        let window = buffer.snapshot_window(FROM, UNTIL);
        let early = spoiled(&window, FROM, FROM + 10_000 * MS);
        let whole = evaluate(&window, FROM, UNTIL, None).to_json();
        assert_eq!(early.as_deref(), quiet.then_some("音频静音或音量过低"));
        assert_eq!(early.is_some(), whole["reason"] == "音频静音或音量过低");
        for (name, voice) in VOICES {
            let buffer = hum_by(voice, 0, level, 11_640, (48_000, 2, 20));
            let window = buffer.snapshot_window(FROM, UNTIL);
            let whole = evaluate(&window, FROM, UNTIL, None).to_json();
            assert_eq!(whole["reason"] == "音频静音或音量过低", quiet, "{name}");
        }
    }
    for (length, long) in [(100, false), (760, false), (780, true), (1_000, true)] {
        let buffer = hum(0, 0.0, length, 48_000, 2, 20);
        let window = buffer.snapshot_window(FROM, UNTIL);
        let verdict = spoiled(&window, FROM, FROM + 1_050 * MS);
        assert_eq!(verdict.is_some(), long, "{length}");
    }
}

// SPEC-FRLG：等出场时刻的途中查看不把静音算作已坏，只有到了那一刻才认定。认定之后不能再得出“没听到”，
// 听到的仍然算听到。
#[test]
fn silence_is_settled_only_when_asked() {
    let sound = |level| {
        let buffer = hum(0, level, 10_000, 48_000, 2, 20);
        let now = FROM + 10_000 * MS;
        let sound = Sound::frozen(Arc::new(NoDevice), Arc::new(buffer), now);
        sound.listen(Duration::from_nanos(FROM), Duration::from_nanos(UNTIL));
        assert_eq!(sound.heard(), Listening::Pending);
        sound
    };
    let ordinary = sound(0.02);
    assert!(!ordinary.lost());
    assert_eq!(ordinary.heard(), Listening::Pending);
    for (outcome, expected) in [
        (SoundOutcome::NotHeard, "unclear"),
        (SoundOutcome::Heard, "heard"),
    ] {
        let muted = sound(0.0);
        assert!(muted.lost());
        assert_eq!(muted.heard(), Listening::Lost);
        let shared = muted.task.borrow().as_ref().unwrap().shared.clone();
        shared.set(Listening::Done(WindowEvaluation {
            outcome,
            ..WindowEvaluation::unclear("")
        }));
        let ended = result(muted.heard()).to_json();
        assert_eq!(ended["result"], expected);
        if expected == "unclear" {
            assert_eq!(ended["reason"], "音频静音或音量过低");
        }
        assert_eq!(muted.lost(), expected == "unclear");
    }
}

// AUT.1：监听立即返回，换到下一段时上一段的线程自行结束，结论只属于当前这一段。
#[test]
fn listening_never_blocks_the_caller() {
    let sound = Sound::open(Some(Arc::new(NoDevice)), "mic");
    let far = Duration::from_nanos(video_hub::monotonic_ns()) + Duration::from_secs(3600);
    sound.listen(Duration::ZERO, far);
    assert_eq!(sound.heard(), Listening::Lost, "设备没接通当时就知道");
    let first = sound.task.borrow().as_ref().unwrap().shared.clone();
    // 终点已过，等一块声音到达的期限之后得到结论。
    sound.listen(Duration::ZERO, Duration::from_millis(1));
    assert!(first.cancelled());
    let deadline = Instant::now() + Duration::from_secs(20);
    while !matches!(sound.heard(), Listening::Done(_)) {
        assert!(Instant::now() < deadline, "后台线程没有给出结论");
        thread::sleep(Duration::from_millis(5));
    }
}
