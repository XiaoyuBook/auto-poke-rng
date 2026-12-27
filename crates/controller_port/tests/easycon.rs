use std::{
    io,
    sync::{
        Arc, Condvar, Mutex,
        atomic::{AtomicUsize, Ordering},
    },
    thread,
    time::{Duration, Instant},
};

use controller_port::{
    ControllerError, ControllerOutput, ControllerOutputSubscription, ControllerPort, HatDir,
    ManualChannelState, ManualInputChange, ManualInputEdge, MockEasyConTransport, NeutralReceipt,
    SerialTransport, StickPos, SwitchButton, SwitchReport,
};

struct FailNeutralTransport {
    inner: MockEasyConTransport,
    error_kind: io::ErrorKind,
    close_count: Arc<AtomicUsize>,
}

impl FailNeutralTransport {
    fn new(
        inner: MockEasyConTransport,
        error_kind: io::ErrorKind,
        close_count: Arc<AtomicUsize>,
    ) -> Self {
        Self {
            inner,
            error_kind,
            close_count,
        }
    }
}

impl SerialTransport for FailNeutralTransport {
    fn open(&mut self, port: &str, baud_rate: u32, deadline: Instant) -> io::Result<()> {
        self.inner.open(port, baud_rate, deadline)
    }

    fn write_all(&mut self, bytes: &[u8], deadline: Instant) -> io::Result<()> {
        if bytes == SwitchReport::NEUTRAL.to_easycon_bytes() {
            return Err(io::Error::new(self.error_kind, "归中失败"));
        }
        self.inner.write_all(bytes, deadline)
    }

    fn read(&mut self, bytes: &mut [u8], deadline: Instant) -> io::Result<usize> {
        self.inner.read(bytes, deadline)
    }

    fn clear_input(&mut self, deadline: Instant) -> io::Result<()> {
        self.inner.clear_input(deadline)
    }

    fn close(&mut self) {
        self.close_count.fetch_add(1, Ordering::SeqCst);
        self.inner.close();
    }

    fn is_connected(&self) -> bool {
        self.inner.is_connected()
    }
}

#[derive(Default)]
struct NeutralGate {
    state: Mutex<(bool, bool)>,
    changed: Condvar,
}

impl NeutralGate {
    fn wait_until_entered(&self, deadline: Instant) -> bool {
        let state = self.state.lock().unwrap();
        let (state, _) = self
            .changed
            .wait_timeout_while(
                state,
                deadline.saturating_duration_since(Instant::now()),
                |state| !state.0,
            )
            .unwrap();
        state.0
    }

    fn release(&self) {
        let mut state = self.state.lock().unwrap();
        state.1 = true;
        self.changed.notify_all();
    }
}

struct BlockNeutralTransport {
    inner: MockEasyConTransport,
    gate: Arc<NeutralGate>,
    close_count: Arc<AtomicUsize>,
}

impl SerialTransport for BlockNeutralTransport {
    fn open(&mut self, port: &str, baud_rate: u32, deadline: Instant) -> io::Result<()> {
        self.inner.open(port, baud_rate, deadline)
    }

    fn write_all(&mut self, bytes: &[u8], deadline: Instant) -> io::Result<()> {
        if bytes == SwitchReport::NEUTRAL.to_easycon_bytes() {
            let mut state = self.gate.state.lock().unwrap();
            state.0 = true;
            self.gate.changed.notify_all();
            (state, _) = self
                .gate
                .changed
                .wait_timeout_while(
                    state,
                    deadline.saturating_duration_since(Instant::now()),
                    |state| !state.1,
                )
                .unwrap();
            if !state.1 {
                return Err(io::ErrorKind::TimedOut.into());
            }
        }
        self.inner.write_all(bytes, deadline)
    }

    fn read(&mut self, bytes: &mut [u8], deadline: Instant) -> io::Result<usize> {
        self.inner.read(bytes, deadline)
    }

    fn clear_input(&mut self, deadline: Instant) -> io::Result<()> {
        self.inner.clear_input(deadline)
    }

    fn close(&mut self) {
        self.close_count.fetch_add(1, Ordering::SeqCst);
        self.inner.close();
    }

    fn is_connected(&self) -> bool {
        self.inner.is_connected()
    }
}

fn limit() -> Instant {
    Instant::now() + Duration::from_secs(2)
}

fn connected() -> (ControllerPort, MockEasyConTransport, u64) {
    let port = ControllerPort::new();
    let mock = MockEasyConTransport::new();
    let generation = port.connect_with("COM17", Box::new(mock.clone())).unwrap();
    (port, mock, generation)
}

fn report(buttons: &[SwitchButton]) -> SwitchReport {
    SwitchReport {
        buttons: buttons.to_vec(),
        ..SwitchReport::NEUTRAL
    }
}

fn edge(generation: u64, seq: u64, change: ManualInputChange) -> ManualInputEdge {
    ManualInputEdge {
        connection_generation: generation,
        edge_seq: seq,
        observed_at_ms: 10 * seq,
        change,
    }
}

fn button(generation: u64, seq: u64, button: SwitchButton, pressed: bool) -> ManualInputEdge {
    edge(
        generation,
        seq,
        ManualInputChange::Button { button, pressed },
    )
}

fn until_output(
    sub: &mut ControllerOutputSubscription,
    predicate: impl Fn(&ControllerOutput) -> bool,
) -> ControllerOutput {
    let deadline = limit();
    loop {
        let output = sub.next_until(deadline).expect("等待控制器状态超时");
        if predicate(&output) {
            return output;
        }
    }
}

#[test]
fn report_matches_archived_wire_bytes() {
    use SwitchButton::*;
    // 归档设备序列化 00 00 08 80 80 80 80，再按七位分组并置结束标记。
    let neutral = [0x00, 0x00, 0x01, 0x08, 0x04, 0x02, 0x01, 0x80];
    assert_eq!(SwitchReport::NEUTRAL.to_easycon_bytes(), neutral);
    assert_eq!(
        SwitchReport::from_easycon_bytes(neutral),
        Some(SwitchReport::NEUTRAL)
    );
    assert_eq!(
        report(&[Home]).to_easycon_bytes(),
        [0x08, 0, 1, 8, 4, 2, 1, 0x80]
    );
    assert_eq!(
        report(&[Capture]).to_easycon_bytes(),
        [0x10, 0, 1, 8, 4, 2, 1, 0x80]
    );

    let buttons = [
        Y, B, A, X, L, R, Zl, Zr, Minus, Plus, LStick, RStick, Home, Capture,
    ];
    for (bit, key) in buttons.into_iter().enumerate() {
        let mut expected = neutral;
        // 按键字段的起点在整个帧的 56 位有效载荷的最高位。
        let group = (55 - 40 - bit) / 7;
        expected[group] |= 1 << ((40 + bit) % 7);
        assert_eq!(report(&[key]).to_easycon_bytes(), expected);
    }
    let all_buttons = SwitchReport {
        buttons: buttons.to_vec(),
        hat: HatDir::UpLeft,
        left_stick: StickPos { x: 0, y: 255 },
        right_stick: StickPos { x: 1, y: 254 },
    };
    let golden = [0x1F, 0x7F, 0x60, 0x70, 0x07, 0x7C, 0x03, 0xFE];
    assert_eq!(all_buttons.to_easycon_bytes(), golden);
    assert_eq!(SwitchReport::from_easycon_bytes(golden), Some(all_buttons));

    let hats = [
        HatDir::Up,
        HatDir::UpRight,
        HatDir::Right,
        HatDir::DownRight,
        HatDir::Down,
        HatDir::DownLeft,
        HatDir::Left,
        HatDir::UpLeft,
        HatDir::Center,
    ];
    for (value, hat) in hats.into_iter().enumerate() {
        let actual = SwitchReport {
            hat,
            ..SwitchReport::NEUTRAL
        };
        let mut expected = neutral;
        expected[2] = (value >> 3) as u8;
        expected[3] = (((value & 7) << 4) | 8) as u8;
        assert_eq!(actual.to_easycon_bytes(), expected);
        assert_eq!(SwitchReport::from_easycon_bytes(expected), Some(actual));
    }
    assert_eq!(SwitchReport::from_easycon_bytes([0x80; 8]), None);
    assert_eq!(SwitchReport::from_easycon_bytes([0; 8]), None);
}

#[test]
fn polar_coordinates_use_full_square_range() {
    assert_eq!(StickPos::from_polar(0.0, 1.0), StickPos { x: 255, y: 128 });
    assert_eq!(StickPos::from_polar(45.0, 1.0), StickPos { x: 255, y: 0 });
    assert_eq!(StickPos::from_polar(90.0, 1.0), StickPos { x: 128, y: 0 });
    assert_eq!(StickPos::from_polar(180.0, 1.0), StickPos { x: 0, y: 128 });
    assert_eq!(
        StickPos::from_polar(-90.0, 1.0),
        StickPos { x: 128, y: 255 }
    );
    assert_eq!(StickPos::from_polar(450.0, 0.5), StickPos { x: 128, y: 64 });
    assert_eq!(StickPos::from_polar(30.0, 1.0), StickPos { x: 255, y: 54 });
    assert_eq!(StickPos::from_polar(45.0, 0.0), StickPos::CENTER);
    assert_eq!(StickPos::from_polar(f64::NAN, 1.0), StickPos::CENTER);
}

#[test]
fn handshake_falls_back_after_wrong_reply() {
    let port = ControllerPort::new();
    let mock = MockEasyConTransport::new();
    mock.set_handshake_reply(115_200, [0xFF]);
    mock.set_handshake_reply(9_600, [0x02, 0x80]);
    port.connect_with(" COM17 ", Box::new(mock.clone()))
        .unwrap();
    assert_eq!(port.output().baud_rate, Some(9_600));
    assert_eq!(
        mock.opens(),
        [("COM17".into(), 115_200), ("COM17".into(), 9_600)]
    );
    assert_eq!(
        mock.writes(),
        [
            vec![0xA5, 0xA5, 0x81],
            vec![0xA5, 0xA5, 0x81],
            SwitchReport::NEUTRAL.to_easycon_bytes().to_vec(),
        ]
    );
}

#[test]
fn issue7_reconnect_neutralizes_after_failed_release_before_automation_reuses_state() {
    use SwitchButton::A;

    let (port, mock, generation) = connected();
    let lease = port.acquire().unwrap();
    lease.send_report(report(&[A])).unwrap();
    mock.fail_next_write(io::Error::other("模拟断线"));
    assert!(matches!(
        lease.release_with_deadline(limit()),
        NeutralReceipt::Failed { .. }
    ));

    let replacement = MockEasyConTransport::new();
    let replacement_generation = port
        .connect_with("COM18", Box::new(replacement.clone()))
        .unwrap();
    assert!(replacement_generation > generation);
    let run = port.reserve_for_automation(replacement_generation).unwrap();
    let action = run.acquire_neutral().unwrap();
    action.release_neutral().unwrap();

    // SPEC-LOCK: 重连成功后设备端必须已收到归中，不能因主机快照也是中立而省略实机报文。
    assert_eq!(replacement.reports().last(), Some(&SwitchReport::NEUTRAL));
}

#[test]
fn reconnect_neutral_is_a_success_gate_and_failure_is_not_published() {
    for (error_kind, expected) in [
        (
            io::ErrorKind::Other,
            ControllerError::WriteFailed(String::new()),
        ),
        (io::ErrorKind::TimedOut, ControllerError::ControllerLost),
    ] {
        let port = ControllerPort::new();
        let replacement = MockEasyConTransport::new();
        let close_count = Arc::new(AtomicUsize::new(0));
        let mut output = port.subscribe_output();
        let result = port.connect_with(
            "COM18",
            Box::new(FailNeutralTransport::new(
                replacement.clone(),
                error_kind,
                Arc::clone(&close_count),
            )),
        );
        match expected {
            ControllerError::WriteFailed(_) => {
                assert!(matches!(result, Err(ControllerError::WriteFailed(_))));
            }
            ControllerError::ControllerLost => {
                assert_eq!(result, Err(ControllerError::ControllerLost));
            }
            _ => unreachable!(),
        }
        assert_eq!(replacement.opens().len(), 1);
        assert!(close_count.load(Ordering::SeqCst) >= 1);
        assert_eq!(port.output().baud_rate, None);
        assert_eq!(replacement.reports(), []);
        while let Some(snapshot) = output.next_until(limit()) {
            assert!(snapshot.baud_rate.is_none());
            if snapshot.connection_generation > 0 {
                break;
            }
        }
    }
}

#[test]
fn reconnect_does_not_publish_stale_generation_after_neutral_write_is_interrupted() {
    let port = ControllerPort::new();
    let replacement = MockEasyConTransport::new();
    let gate = Arc::new(NeutralGate::default());
    let close_count = Arc::new(AtomicUsize::new(0));

    thread::scope(|scope| {
        let connecting = scope.spawn(|| {
            port.connect_with(
                "COM19",
                Box::new(BlockNeutralTransport {
                    inner: replacement.clone(),
                    gate: Arc::clone(&gate),
                    close_count: Arc::clone(&close_count),
                }),
            )
        });
        assert!(gate.wait_until_entered(limit()));
        port.disconnect();
        gate.release();
        assert_eq!(
            connecting.join().unwrap(),
            Err(ControllerError::ControllerLost)
        );
    });
    // R.4: 排入同线程清理屏障，等待旧代连接彻底结束并关闭传输端点后再断言。
    port.disconnect_neutral().unwrap();
    assert_eq!(port.output().baud_rate, None);
    assert!(close_count.load(Ordering::SeqCst) >= 1);
    assert_eq!(replacement.reports().last(), Some(&SwitchReport::NEUTRAL));
}

#[test]
fn reconnect_last_report_is_neutral_for_input_and_write_failure_combinations() {
    use SwitchButton::*;

    let mut reports = Vec::new();
    for button in [
        Y, B, A, X, L, R, Zl, Zr, Minus, Plus, LStick, RStick, Home, Capture,
    ] {
        reports.push(report(&[button]));
    }
    for hat in [
        HatDir::Up,
        HatDir::UpRight,
        HatDir::Right,
        HatDir::DownRight,
        HatDir::Down,
        HatDir::DownLeft,
        HatDir::Left,
        HatDir::UpLeft,
        HatDir::Center,
    ] {
        reports.push(SwitchReport {
            hat,
            ..SwitchReport::NEUTRAL
        });
    }
    for (left_stick, right_stick) in [
        (StickPos { x: 0, y: 0 }, StickPos { x: 255, y: 255 }),
        (StickPos { x: 0, y: 255 }, StickPos { x: 255, y: 0 }),
        (StickPos::CENTER, StickPos { x: 1, y: 254 }),
    ] {
        reports.push(SwitchReport {
            left_stick,
            right_stick,
            hat: HatDir::DownRight,
            ..SwitchReport::NEUTRAL
        });
    }
    let mut seed = 0x7f4a_7c15_u32;
    for _ in 0..32 {
        seed = seed.wrapping_mul(1_664_525).wrapping_add(1_013_904_223);
        let buttons = [
            Y, B, A, X, L, R, Zl, Zr, Minus, Plus, LStick, RStick, Home, Capture,
        ]
        .into_iter()
        .enumerate()
        .filter_map(|(bit, button)| ((seed >> (bit % 31)) & 1 != 0).then_some(button))
        .collect();
        let hat = [
            HatDir::Up,
            HatDir::UpRight,
            HatDir::Right,
            HatDir::DownRight,
            HatDir::Down,
            HatDir::DownLeft,
            HatDir::Left,
            HatDir::UpLeft,
            HatDir::Center,
        ][(seed as usize) % 9];
        reports.push(SwitchReport {
            buttons,
            hat,
            left_stick: StickPos {
                x: seed as u8,
                y: (seed >> 8) as u8,
            },
            right_stick: StickPos {
                x: (seed >> 16) as u8,
                y: (seed >> 24) as u8,
            },
        });
    }

    for (index, held) in reports.into_iter().enumerate() {
        for fault in [
            "release-write",
            "active-write",
            "disconnect-release",
            "blocked-disconnect",
            "idle-unplug",
        ] {
            // 空闲探测周期 500 ms；对其抽样覆盖单键、方向帽、摇杆与随机组合边界，其余故障全量覆盖。
            if fault == "idle-unplug" && !matches!(index, 0 | 13 | 14 | 23 | 26 | 57) {
                continue;
            }
            let (port, mock, generation) = connected();
            let lease = port.acquire().unwrap();
            match fault {
                "release-write" => {
                    lease.send_report(held.clone()).unwrap();
                    mock.fail_next_write(io::Error::other("写入失败"));
                    assert!(matches!(
                        lease.release_with_deadline(limit()),
                        NeutralReceipt::Failed { .. }
                    ));
                }
                "active-write" => {
                    mock.fail_next_write(io::Error::other("活动写失败"));
                    assert!(matches!(
                        lease.send_report(held.clone()),
                        Err(ControllerError::WriteFailed(_))
                    ));
                }
                "disconnect-release" => {
                    lease.send_report(held.clone()).unwrap();
                    mock.set_disconnected(true);
                    assert!(matches!(
                        lease.release_with_deadline(limit()),
                        NeutralReceipt::Failed { .. }
                    ));
                    mock.set_disconnected(false);
                }
                "blocked-disconnect" => {
                    let gate = mock.block_next_write();
                    let pending = thread::scope(|scope| {
                        let pending = scope.spawn(|| lease.send_report(held.clone()));
                        assert!(gate.wait_until_entered(limit()));
                        mock.set_disconnected(true);
                        let result = pending.join().unwrap();
                        mock.set_disconnected(false);
                        result
                    });
                    assert_eq!(pending, Err(ControllerError::ControllerLost));
                }
                "idle-unplug" => {
                    lease.send_report(held.clone()).unwrap();
                    mock.set_disconnected(true);
                    let mut output = port.subscribe_output();
                    while output
                        .next_until(limit())
                        .is_some_and(|snapshot| snapshot.baud_rate.is_some())
                    {}
                    mock.set_disconnected(false);
                }
                _ => unreachable!(),
            }
            drop(lease);

            let replacement = MockEasyConTransport::new();
            let next_generation = port
                .connect_with(
                    &format!("COM{index}-{fault}"),
                    Box::new(replacement.clone()),
                )
                .unwrap();
            assert!(next_generation > generation);
            let run = port.reserve_for_automation(next_generation).unwrap();
            let action = run.acquire_neutral().unwrap();
            action.release_neutral().unwrap();
            // SPEC-30: 组合输入和不同 I/O 故障都必须在新端点留下同一份完整中立帧。
            assert_eq!(
                replacement.reports().last(),
                Some(&SwitchReport::NEUTRAL),
                "seed={index}, fault={fault}, held={held:?}"
            );
        }
    }
}

#[test]
fn keyboard_window_after_slow_write_merges_fields_and_records_only_wire_changes() {
    use SwitchButton::{A, B, Home};
    let (port, mock, generation) = connected();
    let channel = port.manual_channel();
    let taps = port.subscribe_manual_tap();
    let timeout = Duration::from_secs(2);
    channel.set_state(ManualChannelState::Enabled).unwrap();
    let gate = mock.block_next_write_completion();
    let submit = |edge| {
        channel
            .submit_keyboard_with_age(edge, Duration::ZERO)
            .unwrap()
    };
    let first = button(generation, 1, Home, true);
    assert!(submit(first));
    assert!(gate.wait_until_entered(limit()));
    let left = StickPos { x: 0, y: 255 };
    let right = StickPos { x: 255, y: 0 };
    let mut pending = [
        button(generation, 2, Home, false),
        button(generation, 3, A, true),
        button(generation, 4, Home, true),
        edge(generation, 5, ManualInputChange::LeftStick(right)),
        button(generation, 6, Home, false),
        button(generation, 7, B, true),
        edge(generation, 8, ManualInputChange::Hat(HatDir::Up)),
        edge(generation, 9, ManualInputChange::RightStick(right)),
        edge(generation, 10, ManualInputChange::Hat(HatDir::Right)),
        button(generation, 11, A, false),
        edge(generation, 12, ManualInputChange::LeftStick(left)),
    ];
    // 来源可能异步提交，最后一个序号未必是最晚的观察时间。
    pending[7].observed_at_ms = 140;
    for event in pending {
        assert!(submit(event));
    }
    assert!(!submit(pending[10])); // 序号重试不能再次触发发送
    let combined = SwitchReport {
        buttons: vec![B],
        left_stick: left,
        right_stick: right,
        hat: HatDir::Right,
    };
    let second_gate = mock.block_next_write();
    let released = Instant::now();
    gate.release();
    assert!(second_gate.wait_until_entered(limit()));
    assert!(released.elapsed() >= Duration::from_millis(30));
    second_gate.release();
    let first_tap = taps.recv_timeout(timeout).unwrap();
    assert_eq!(first_tap.edge, first);
    assert_eq!(first_tap.effective_at_ms, first.observed_at_ms);
    // A 在本窗口内按下又释放，线上从未出现 A。其它控件各保留最后一次赋值。
    for index in [4, 5, 7, 8, 10] {
        let tap = taps.recv_timeout(timeout).unwrap();
        assert_eq!(tap.edge, pending[index]);
        assert_eq!(tap.report, combined);
        assert_eq!(tap.effective_at_ms, 140);
    }
    assert!(taps.try_recv().is_err());
    assert_eq!(mock.reports()[1..], [report(&[Home]), combined]);
}

#[test]
fn first_keyboard_tap_survives_opening_neutral_and_reopen() {
    use ManualInputChange::{Button, Hat, LeftStick, RightStick};
    let pos = StickPos { x: 0, y: 255 };
    let mut cases = vec![
        (
            Hat(HatDir::Up),
            Hat(HatDir::Center),
            SwitchReport {
                hat: HatDir::Up,
                ..SwitchReport::NEUTRAL
            },
        ),
        (
            LeftStick(pos),
            LeftStick(StickPos::CENTER),
            SwitchReport {
                left_stick: pos,
                ..SwitchReport::NEUTRAL
            },
        ),
        (
            RightStick(pos),
            RightStick(StickPos::CENTER),
            SwitchReport {
                right_stick: pos,
                ..SwitchReport::NEUTRAL
            },
        ),
    ];
    for key in [SwitchButton::A, SwitchButton::Home] {
        cases.push((
            Button {
                button: key,
                pressed: true,
            },
            Button {
                button: key,
                pressed: false,
            },
            report(&[key]),
        ));
    }
    for (down, up, pressed) in cases {
        let (port, mock, generation) = connected();
        let channel = port.manual_channel();
        let mut seq = 0;
        let mut submit = |change| {
            seq += 1;
            assert!(
                channel
                    .submit_keyboard_with_age(edge(generation, seq, change), Duration::ZERO)
                    .unwrap()
            );
        };
        for release_immediately in [true, false, true] {
            let start = mock.reports().len();
            let opening = mock.block_next_write_completion();
            channel.set_state(ManualChannelState::Standby).unwrap();
            assert!(opening.wait_until_entered(limit()));
            channel.set_state(ManualChannelState::Enabled).unwrap();
            submit(down);
            if release_immediately {
                submit(up);
            }
            let first = mock.block_next_write_completion();
            opening.release();
            assert!(first.wait_until_entered(limit()));
            assert_eq!(
                &mock.reports()[start..],
                &[SwitchReport::NEUTRAL, pressed.clone()],
                "{down:?}, release_immediately={release_immediately}"
            );
            if !release_immediately {
                submit(up);
            }
            let release = mock.block_next_write();
            let before_completion = Instant::now();
            first.release();
            assert!(release.wait_until_entered(limit()));
            assert!(before_completion.elapsed() >= controller_port::KEYBOARD_REPORT_INTERVAL);
            release.release();
            assert!(mock.wait_for_reports(start + 3, limit()));
            assert_eq!(mock.reports()[start + 2], SwitchReport::NEUTRAL);
        }
    }
}

#[test]
fn first_keyboard_tap_is_cancellable_before_serial_write() {
    use ManualChannelState::{Closed, Enabled, Standby};
    use SwitchButton::A;
    for fence in ["close", "standby", "lease", "expire"] {
        let (port, mock, generation) = connected();
        let channel = port.manual_channel();
        let gate = mock.block_next_write_completion();
        channel.set_state(Standby).unwrap();
        assert!(gate.wait_until_entered(limit()));
        channel.set_state(Enabled).unwrap();
        let expires = if fence == "expire" {
            controller_port::MANUAL_INPUT_MAX_AGE
        } else {
            Duration::ZERO
        };
        channel
            .submit_keyboard_with_age(button(generation, 1, A, true), expires)
            .unwrap();
        channel
            .submit_keyboard_with_age(button(generation, 2, A, false), Duration::ZERO)
            .unwrap();
        match fence {
            "lease" => thread::scope(|scope| {
                let mut sub = port.subscribe_output();
                let lease = scope.spawn(|| port.acquire().unwrap());
                until_output(&mut sub, |out| out.lease_active);
                gate.release();
                lease.join().unwrap().release_neutral().unwrap();
            }),
            "expire" => gate.release(),
            _ => {
                channel
                    .set_state(if fence == "close" { Closed } else { Standby })
                    .unwrap();
                gate.release();
            }
        }
        assert!(mock.wait_for_reports(3, limit()));
        if fence == "expire" {
            assert_eq!(port.output().manual_state, Enabled);
        }
        assert!(
            mock.reports().iter().all(|r| r == &SwitchReport::NEUTRAL),
            "{fence}"
        );
    }
}

#[test]
fn keyboard_separated_home_double_tap_writes_each_press_and_release() {
    use SwitchButton::Home;
    let (port, mock, generation) = connected();
    let channel = port.manual_channel();
    let taps = port.subscribe_manual_tap();
    channel.set_state(ManualChannelState::Enabled).unwrap();
    for (i, pressed) in [true, false, true, false].into_iter().enumerate() {
        let event = button(generation, i as u64 + 1, Home, pressed);
        assert!(
            channel
                .submit_keyboard_with_age(event, Duration::ZERO)
                .unwrap()
        );
        assert_eq!(
            taps.recv_timeout(Duration::from_secs(2)).unwrap().edge,
            event
        );
    }
    assert_eq!(
        mock.reports()[1..],
        [
            report(&[Home]),
            SwitchReport::NEUTRAL,
            report(&[Home]),
            SwitchReport::NEUTRAL
        ]
    );
}

#[test]
fn superseded_keyboard_age_cannot_poison_or_rejuvenate_another_control() {
    use SwitchButton::{A, Home};
    for replace_expired in [true, false] {
        let (port, mock, generation) = connected();
        let channel = port.manual_channel();
        let taps = port.subscribe_manual_tap();
        channel.set_state(ManualChannelState::Enabled).unwrap();
        let gate = mock.block_next_write_completion();
        let submit = |edge, age| channel.submit_keyboard_with_age(edge, age).unwrap();
        let first = button(generation, 1, Home, true);
        assert!(submit(first, Duration::ZERO));
        assert!(gate.wait_until_entered(limit()));
        let stale = button(generation, 2, A, true);
        assert!(submit(stale, controller_port::MANUAL_INPUT_MAX_AGE));
        if replace_expired {
            assert!(submit(button(generation, 3, A, false), Duration::ZERO));
        }
        let fresh = button(generation, 4, Home, false);
        assert!(submit(fresh, Duration::ZERO));
        gate.release();
        assert_eq!(
            taps.recv_timeout(Duration::from_secs(2)).unwrap().edge,
            first
        );
        if replace_expired {
            // 同一键过期的旧按下已被新松开覆盖，只写实际发生的 HOME 释放。
            assert_eq!(
                taps.recv_timeout(Duration::from_secs(2)).unwrap().edge,
                fresh
            );
            assert_eq!(port.output().manual_state, ManualChannelState::Enabled);
        } else {
            // 新 HOME 不能给另一个键的过期按下续期，必须通过归中释放此前在途的 HOME。
            assert!(mock.wait_for_reports(3, limit()));
            assert_eq!(port.output().manual_state, ManualChannelState::Enabled);
        }
        assert_eq!(
            mock.reports()[1..],
            [report(&[Home]), SwitchReport::NEUTRAL]
        );
        assert!(taps.try_recv().is_err());
        let next = button(generation, 5, A, true);
        assert!(submit(next, Duration::ZERO));
        assert_eq!(
            taps.recv_timeout(Duration::from_secs(2)).unwrap().edge,
            next
        );
    }
}

#[test]
fn keyboard_batch_respects_explicit_page_edges_and_neutral_barriers() {
    use SwitchButton::{A, B, Home};
    for takeover in [true, false] {
        let (port, mock, generation) = connected();
        let channel = port.manual_channel();
        let taps = port.subscribe_manual_tap();
        let submit = |seq, key, pressed| {
            channel
                .submit_keyboard_with_age(button(generation, seq, key, pressed), Duration::ZERO)
                .unwrap()
        };
        channel.set_state(ManualChannelState::Enabled).unwrap();
        let gate = mock.block_next_write_completion();
        assert!(submit(1, Home, true));
        assert!(gate.wait_until_entered(limit()));
        assert!(submit(2, A, true));
        assert!(channel.submit(button(generation, 3, B, true)).unwrap());
        assert!(submit(4, A, false));
        if takeover {
            let previous_epoch = port.output().manual_epoch;
            let mut sub = port.subscribe_output();
            let lease = thread::scope(|scope| {
                let acquiring = scope.spawn(|| port.acquire().unwrap());
                until_output(&mut sub, |output| output.manual_epoch > previous_epoch);
                gate.release();
                acquiring.join().unwrap()
            });
            assert_eq!(
                mock.reports()[1..],
                [report(&[Home]), SwitchReport::NEUTRAL]
            );
            assert_eq!(taps.try_iter().count(), 1);
            lease.release_neutral().unwrap();
        } else {
            gate.release();
            assert!(mock.wait_for_reports(5, limit()));
            // B 的显式逐边沿调用封住前一批，不得将其前后的 A 按下/松开跨过去抵消。
            assert_eq!(
                mock.reports()[1..],
                [
                    report(&[Home]),
                    report(&[A, Home]),
                    report(&[B, A, Home]),
                    report(&[B, Home])
                ]
            );
        }
    }
}

#[test]
fn explicit_home_double_tap_is_not_coalesced_during_a_slow_write() {
    use SwitchButton::Home;
    let (port, mock, generation) = connected();
    let manual = port.manual_channel();
    let tap = port.subscribe_manual_tap();
    manual.set_state(ManualChannelState::Enabled).unwrap();
    let gate = mock.block_next_write();
    let events = [
        button(generation, 1, Home, true),
        button(generation, 2, Home, false),
        button(generation, 3, Home, true),
        button(generation, 4, Home, false),
    ];
    assert!(manual.submit(events[0]).unwrap());
    assert!(gate.wait_until_entered(limit()));
    assert_eq!(mock.reports().len(), 1);
    for event in events[1..].iter().copied() {
        assert!(manual.submit(event).unwrap());
    }
    assert!(!manual.submit(events[3]).unwrap());
    gate.release();
    let expected = [
        report(&[Home]),
        SwitchReport::NEUTRAL,
        report(&[Home]),
        SwitchReport::NEUTRAL,
    ];
    for (event, expected) in events.into_iter().zip(&expected) {
        let actual = tap.recv_timeout(Duration::from_secs(2)).unwrap();
        assert_eq!(actual.edge, event);
        assert_eq!(&actual.report, expected);
    }
    assert_eq!(mock.reports()[1..], expected);
}

#[test]
fn expired_manual_backlog_neutralizes_without_replaying_or_recording_old_actions() {
    use SwitchButton::{A, Home};
    let (port, mock, generation) = connected();
    let channel = port.manual_channel();
    let taps = port.subscribe_manual_tap();
    channel.set_state(ManualChannelState::Enabled).unwrap();
    let gate = mock.block_next_write_completion();
    let first = button(generation, 1, A, true);
    assert!(channel.submit(first).unwrap());
    assert!(gate.wait_until_entered(limit()));
    // 模拟队首的源端延迟已经耗尽时限，无须依赖线程休眠恰好落在 100–200 ms 之间。
    assert!(
        channel
            .submit_with_age(
                button(generation, 2, A, false),
                controller_port::MANUAL_INPUT_MAX_AGE
            )
            .unwrap()
    );
    assert!(channel.submit(button(generation, 3, Home, true)).unwrap());
    assert!(channel.submit(button(generation, 4, Home, false)).unwrap());
    gate.release();
    assert!(mock.wait_for_reports(3, limit()));
    assert_eq!(port.output().manual_state, ManualChannelState::Standby);
    assert_eq!(
        taps.recv_timeout(Duration::from_secs(2)).unwrap().edge,
        first
    );
    assert!(!channel.submit(button(generation, 5, Home, true)).unwrap());
    channel.set_state(ManualChannelState::Enabled).unwrap();
    let fresh = button(generation, 6, Home, true);
    assert!(channel.submit(fresh).unwrap());
    assert_eq!(
        taps.recv_timeout(Duration::from_secs(2)).unwrap().edge,
        fresh
    );
    assert_eq!(
        mock.reports()[1..],
        [report(&[A]), SwitchReport::NEUTRAL, report(&[Home])]
    );
}

#[test]
fn takeover_discards_queued_edges_and_manual_stays_in_standby() {
    use SwitchButton::{Capture, Home};
    let (port, mock, generation) = connected();
    let manual = port.manual_channel();
    manual.set_state(ManualChannelState::Enabled).unwrap();
    let epoch = port.output().manual_epoch;
    let mut sub = port.subscribe_output();
    let gate = mock.block_next_write();
    assert!(manual.submit(button(generation, 1, Home, true)).unwrap());
    assert!(gate.wait_until_entered(limit()));
    for (seq, pressed) in [(2, false), (3, true), (4, false)] {
        assert!(
            manual
                .submit(button(generation, seq, Home, pressed))
                .unwrap()
        );
    }
    let lease = thread::scope(|scope| {
        let worker = scope.spawn(|| port.acquire().unwrap());
        let output = until_output(&mut sub, |output| output.lease_active);
        assert_eq!(output.manual_epoch, epoch + 1);
        assert_eq!(output.manual_state, ManualChannelState::Standby);
        assert!(!manual.submit(button(generation, 5, Capture, true)).unwrap());
        gate.release();
        worker.join().unwrap()
    });
    assert_eq!(
        mock.reports()[1..],
        [report(&[Home]), SwitchReport::NEUTRAL]
    );
    assert_eq!(
        lease.release_with_deadline(limit()),
        NeutralReceipt::SerialWrite {
            connection_generation: generation
        }
    );
    assert_eq!(port.output().manual_state, ManualChannelState::Standby);
    assert!(!manual.submit(button(generation, 6, Capture, true)).unwrap());
    manual.set_state(ManualChannelState::Enabled).unwrap();
    assert!(manual.submit(button(generation, 7, Capture, true)).unwrap());
    assert!(
        manual
            .submit(button(generation, 8, Capture, false))
            .unwrap()
    );
    assert!(mock.wait_for_reports(6, limit()));
    assert_eq!(
        mock.reports()[1..],
        [
            report(&[Home]),
            SwitchReport::NEUTRAL,
            SwitchReport::NEUTRAL,
            report(&[Capture]),
            SwitchReport::NEUTRAL
        ]
    );
}

#[test]
fn automation_reservation_spans_action_gaps_and_connection_changes() {
    use SwitchButton::{A, Home, L};
    for initial in [ManualChannelState::Closed, ManualChannelState::Enabled] {
        for reconnect in [false, true] {
            let (port, mock, mut generation) = connected();
            let manual = port.manual_channel();
            manual.set_state(initial).unwrap();
            let run = port.reserve_for_automation(generation).unwrap();
            let block_manual = |generation, seq| {
                // SPEC-LOCK: 手动开窗和恢复都走同一启用门禁，活动控制器代数也不能绕过它。
                assert_eq!(
                    manual.set_state(ManualChannelState::Enabled),
                    Err(ControllerError::Busy)
                );
                assert!(!manual.submit(button(generation, seq, A, true)).unwrap());
                assert!(matches!(port.acquire_neutral(), Err(ControllerError::Busy)));
            };
            block_manual(generation, 1);
            let before_actions = mock.reports().len();
            for (index, key) in [L, Home].into_iter().enumerate() {
                let action = run.acquire_neutral().unwrap();
                action.send_report(report(&[key])).unwrap();
                action.send_report(SwitchReport::NEUTRAL).unwrap();
                action.release_neutral().unwrap();
                assert!(!port.output().lease_active);
                assert!(port.output().automation_reserved);
                block_manual(generation, index as u64 + 2);
            }
            assert_eq!(
                mock.reports()[before_actions..],
                [
                    report(&[L]),
                    SwitchReport::NEUTRAL,
                    report(&[Home]),
                    SwitchReport::NEUTRAL
                ]
            );
            let serial = if reconnect {
                let replacement = MockEasyConTransport::new();
                generation = port
                    .connect_with("COM18", Box::new(replacement.clone()))
                    .unwrap();
                assert!(matches!(
                    run.acquire(),
                    Err(ControllerError::ControllerLost)
                ));
                block_manual(generation, 4);
                replacement
            } else {
                mock
            };
            let held_through_cleanup = run.clone();
            drop(run);
            block_manual(generation, 5);
            drop(held_through_cleanup);
            assert!(!port.output().automation_reserved);
            assert!(!manual.submit(button(generation, 6, A, true)).unwrap());
            let before_manual = serial.reports().len();
            manual.set_state(ManualChannelState::Enabled).unwrap();
            assert!(manual.submit(button(generation, 7, A, true)).unwrap());
            assert!(serial.wait_for_reports(before_manual + 1, limit()));
            assert_eq!(serial.reports()[before_manual..], [report(&[A])]);
        }
    }
}

#[test]
fn interleaved_buttons_hat_and_sticks_are_released_on_standby() {
    use SwitchButton::{A, B};
    let (port, mock, generation) = connected();
    let manual = port.manual_channel();
    let mut sub = port.subscribe_output();
    manual.set_state(ManualChannelState::Enabled).unwrap();
    let stick = StickPos { x: 0, y: 255 };
    for event in [
        button(generation, 1, A, true),
        button(generation, 2, B, true),
        button(generation, 3, A, false),
        edge(generation, 4, ManualInputChange::Hat(HatDir::DownRight)),
        edge(generation, 5, ManualInputChange::RightStick(stick)),
    ] {
        assert!(manual.submit(event).unwrap());
    }
    until_output(&mut sub, |out| out.report.right_stick == stick);
    manual.set_state(ManualChannelState::Standby).unwrap();
    until_output(&mut sub, |out| out.report == SwitchReport::NEUTRAL);
    assert!(!manual.submit(button(generation, 6, B, false)).unwrap());
    let reports = mock.reports();
    let reports = &reports[1..];
    assert_eq!(reports[0..3], [report(&[A]), report(&[B, A]), report(&[B])]);
    assert_eq!(reports[3].hat, HatDir::DownRight);
    assert_eq!(reports[4].right_stick, stick);
    assert_eq!(reports[5], SwitchReport::NEUTRAL);
}

#[test]
fn explicit_neutral_fences_manual_frames_queued_during_a_slow_write() {
    use SwitchButton::{A, B};
    let (port, mock, generation) = connected();
    let manual = port.manual_channel();
    manual.set_state(ManualChannelState::Enabled).unwrap();
    let epoch = port.output().manual_epoch;
    let mut sub = port.subscribe_output();
    let taps = port.subscribe_manual_tap();
    let gate = mock.block_next_write();
    assert!(manual.submit(button(generation, 1, A, true)).unwrap());
    assert!(gate.wait_until_entered(limit()));
    assert!(manual.submit(button(generation, 2, B, true)).unwrap());
    assert!(taps.try_recv().is_err());
    thread::scope(|scope| {
        let neutral = scope.spawn(|| port.send_neutral());
        until_output(&mut sub, |out| out.manual_epoch > epoch);
        assert!(manual.submit(button(generation, 3, B, true)).unwrap());
        gate.release();
        assert_eq!(
            neutral.join().unwrap(),
            NeutralReceipt::SerialWrite {
                connection_generation: generation
            }
        );
    });
    // SPEC-29: 归中回执意味着此前已经在写的边沿可取，封存的边沿不会被录入。
    assert_eq!(taps.try_recv().unwrap().edge.edge_seq, 1);
    assert_eq!(
        taps.recv_timeout(Duration::from_secs(2))
            .unwrap()
            .edge
            .edge_seq,
        3
    );
    assert!(mock.wait_for_reports(4, limit()));
    assert_eq!(
        mock.reports()[1..],
        [report(&[A]), SwitchReport::NEUTRAL, report(&[B])]
    );
}

#[test]
fn pause_keeps_lease_and_resume_accepts_reports() {
    use SwitchButton::A;
    let (port, mock, generation) = connected();
    let lease = port.acquire().unwrap();
    let token = lease.token();
    lease.send_report(report(&[A])).unwrap();
    assert_eq!(
        lease.neutral_keep_lease(),
        NeutralReceipt::SerialWrite {
            connection_generation: generation
        }
    );
    assert_eq!(lease.token(), token);
    assert!(port.output().lease_active);
    assert_eq!(port.acquire().err().unwrap(), ControllerError::Busy);
    assert!(
        !port
            .manual_channel()
            .submit(button(generation, 1, A, true))
            .unwrap()
    );
    lease.send_report(report(&[A])).unwrap();
    assert_eq!(
        mock.reports()[1..],
        [
            SwitchReport::NEUTRAL,
            report(&[A]),
            SwitchReport::NEUTRAL,
            report(&[A])
        ]
    );
    assert_eq!(
        lease.release_with_deadline(limit()),
        NeutralReceipt::SerialWrite {
            connection_generation: generation
        }
    );
}

#[test]
fn concurrent_stop_calls_share_one_successful_receipt() {
    let (port, mock, generation) = connected();
    let lease = port.acquire().unwrap();
    lease.send_report(report(&[SwitchButton::A])).unwrap();
    let gate = mock.block_next_write();
    let (first, second) = thread::scope(|scope| {
        let first = scope.spawn(|| lease.release_with_deadline(limit()));
        assert!(gate.wait_until_entered(limit()));
        let second = scope.spawn(|| lease.release_with_deadline(limit()));
        assert_eq!(
            lease.send_report(report(&[SwitchButton::B])),
            Err(ControllerError::LeaseExpired)
        );
        gate.release();
        (first.join().unwrap(), second.join().unwrap())
    });
    assert_eq!(
        first,
        NeutralReceipt::SerialWrite {
            connection_generation: generation
        }
    );
    assert_eq!(second, first);
    assert_eq!(lease.release_with_deadline(Instant::now()), first);
    assert!(!port.output().lease_active);
    drop(lease);
    assert_eq!(
        mock.reports()[1..],
        [
            SwitchReport::NEUTRAL,
            report(&[SwitchButton::A]),
            SwitchReport::NEUTRAL
        ]
    );
}

#[test]
fn stop_deadline_expires_even_while_an_earlier_write_is_blocked() {
    let (port, mock, generation) = connected();
    let lease = port.acquire().unwrap();
    let gate = mock.block_next_write();
    thread::scope(|scope| {
        let pending = scope.spawn(|| lease.send_report(report(&[SwitchButton::A])));
        assert!(gate.wait_until_entered(limit()));
        let first = scope.spawn(|| lease.release_with_deadline(limit()));
        let failure = lease.release_with_deadline(Instant::now() + Duration::from_millis(20));
        assert_eq!(
            failure,
            NeutralReceipt::Failed {
                connection_generation: generation,
                error: ControllerError::TimedOut
            }
        );
        assert_eq!(first.join().unwrap(), failure);
        assert_eq!(
            pending.join().unwrap(),
            Err(ControllerError::ControllerLost)
        );
        assert_eq!(mock.reports()[1..], [SwitchReport::NEUTRAL]);
        assert!(port.output().connection_generation > generation);
        gate.release();
    });
}

#[test]
fn old_in_flight_and_queued_requests_never_reach_the_replacement_transport() {
    let (port, old, generation) = connected();
    let lease = port.acquire().unwrap();
    let mut sub = port.subscribe_output();
    let gate = old.block_next_write();
    let replacement = MockEasyConTransport::new();
    thread::scope(|scope| {
        let pending = scope.spawn(|| lease.send_report(report(&[SwitchButton::A])));
        assert!(gate.wait_until_entered(limit()));
        let queued = scope.spawn(|| lease.send_report(report(&[SwitchButton::B])));
        let connecting = scope.spawn(|| port.connect_with("COM18", Box::new(replacement.clone())));
        let observed = until_output(&mut sub, |out| out.connection_generation > generation);
        assert_eq!(
            pending.join().unwrap(),
            Err(ControllerError::ControllerLost)
        );
        assert_eq!(queued.join().unwrap(), Err(ControllerError::ControllerLost));
        assert_eq!(
            lease.release_with_deadline(limit()),
            NeutralReceipt::Failed {
                connection_generation: generation,
                error: ControllerError::ControllerLost,
            }
        );
        gate.release();
        let new_generation = connecting.join().unwrap().unwrap();
        // 若旧写先超时，故障和重连各自推进代数。快照订阅也允许合并中间版本。
        assert!(new_generation >= observed.connection_generation);
    });
    assert!(
        old.reports()
            .iter()
            .all(|frame| !frame.buttons.contains(&SwitchButton::B))
    );
    assert_eq!(
        replacement.writes(),
        [
            vec![0xA5, 0xA5, 0x81],
            SwitchReport::NEUTRAL.to_easycon_bytes().to_vec()
        ]
    );
    assert_eq!(
        lease.send_report(report(&[SwitchButton::A])),
        Err(ControllerError::ControllerLost)
    );
    assert_eq!(
        port.manual_channel()
            .submit(button(generation, 1, SwitchButton::A, true)),
        Err(ControllerError::ControllerLost)
    );
    assert_eq!(
        replacement.writes(),
        [
            vec![0xA5, 0xA5, 0x81],
            SwitchReport::NEUTRAL.to_easycon_bytes().to_vec()
        ]
    );
}

#[test]
fn physical_disconnect_while_writing_fails_the_pending_lease() {
    let (port, mock, generation) = connected();
    let lease = port.acquire().unwrap();
    let gate = mock.block_next_write();
    thread::scope(|scope| {
        let pending = scope.spawn(|| lease.send_report(report(&[SwitchButton::Home])));
        assert!(gate.wait_until_entered(limit()));
        mock.set_disconnected(true);
        assert_eq!(
            pending.join().unwrap(),
            Err(ControllerError::ControllerLost)
        );
    });
    assert_eq!(port.output().connection_generation, generation + 1);
    assert_eq!(port.output().baud_rate, None);
    assert_eq!(mock.reports()[1..], [SwitchReport::NEUTRAL]);
}

#[test]
fn driver_timeout_and_windows_disconnect_codes_advance_generation() {
    let mut errors = vec![
        io::ErrorKind::TimedOut.into(),
        io::ErrorKind::PermissionDenied.into(),
    ];
    errors.extend([22, 31, 995, 1167].map(io::Error::from_raw_os_error));
    for error in errors {
        let (port, mock, generation) = connected();
        let lease = port.acquire().unwrap();
        mock.fail_next_write(error);
        assert_eq!(
            lease.send_report(report(&[SwitchButton::A])),
            Err(ControllerError::ControllerLost)
        );
        assert_eq!(port.output().connection_generation, generation + 1);
        assert_eq!(mock.reports()[1..], [SwitchReport::NEUTRAL]);
    }
}

#[test]
fn release_write_failure_is_reported_once_and_connection_is_discarded() {
    let (port, mock, generation) = connected();
    let lease = port.acquire().unwrap();
    mock.fail_next_write(io::Error::other("写入失败"));
    let failure = lease.release_with_deadline(limit());
    assert_eq!(
        failure,
        NeutralReceipt::Failed {
            connection_generation: generation,
            error: ControllerError::WriteFailed("写入失败".into())
        }
    );
    assert_eq!(lease.release_with_deadline(limit()), failure);
    assert_eq!(port.output().connection_generation, generation + 1);
    assert_eq!(mock.reports()[1..], [SwitchReport::NEUTRAL]);
}

#[test]
fn drop_requests_one_fallback_neutral() {
    let (port, mock, _) = connected();
    let lease = port.acquire().unwrap();
    lease.send_report(report(&[SwitchButton::A])).unwrap();
    let mut sub = port.subscribe_output();
    drop(lease);
    let output = until_output(&mut sub, |out| !out.lease_active);
    assert_eq!(output.report, SwitchReport::NEUTRAL);
    assert_eq!(
        mock.reports()[1..],
        [
            SwitchReport::NEUTRAL,
            report(&[SwitchButton::A]),
            SwitchReport::NEUTRAL
        ]
    );
}

#[test]
fn release_neutral_releases_without_extra_packet_when_already_neutral_and_rejects_active_press() {
    let (port, mock, _) = connected();
    let lease = port.acquire().unwrap();
    let writes_after_acquire = mock.writes().len();
    lease.release_neutral().unwrap();
    // 重复调用幂等，Drop 也不会补发额外归中报文
    lease.release_neutral().unwrap();
    drop(lease);
    assert!(!port.output().lease_active);
    assert_eq!(port.output().manual_state, ManualChannelState::Standby);
    assert_eq!(mock.writes().len(), writes_after_acquire);

    // 非中立时拒绝静默释放，需先归中再释放
    let lease2 = port.acquire().unwrap();
    lease2.send_report(report(&[SwitchButton::A])).unwrap();
    assert_eq!(lease2.release_neutral(), Err(ControllerError::Busy));
    assert!(port.output().lease_active);
    let _ = lease2.neutral_keep_lease();
    let writes_after_neutral = mock.writes().len();
    lease2.release_neutral().unwrap();
    drop(lease2);
    assert!(!port.output().lease_active);
    assert_eq!(mock.writes().len(), writes_after_neutral);
}

// COM7 空闲拔线必须主动公告失联，不能靠下一次按键触发。
#[test]
fn idle_unplug_invalidates_only_the_current_connection() {
    for leased in [false, true] {
        let port = ControllerPort::new();
        let mock = MockEasyConTransport::new();
        let generation = port.connect_with("COM7", Box::new(mock.clone())).unwrap();
        let lease = leased.then(|| port.acquire().unwrap());
        let mut events = port.subscribe_output();
        assert!(events.next_until(limit()).unwrap().baud_rate.is_some());
        let writes = mock.writes();
        mock.set_disconnected(true);
        let lost = events.next_until(limit()).expect("空闲拔线未公告");
        assert_eq!(lost.baud_rate, None);
        assert_eq!(lost.connection_generation, generation + 1);
        assert!(!lost.lease_active);
        assert_eq!(mock.writes(), writes);
        mock.set_disconnected(false);
        port.connect_with("COM7", Box::new(mock.clone())).unwrap();
        drop(lease);
        assert!(port.output().baud_rate.is_some());
    }
}

#[test]
fn withheld_report_writes_nothing_and_keeps_the_lease_usable() {
    // SPEC-07/LOCK：写出前复核在串口线程执行。未通过时零字节，连接、租约和代数不变，
    // 可以静默释放，也可以继续发送；通过时与普通报告一致。
    let (port, mock, generation) = connected();
    let lease = port.acquire().unwrap();
    let before = mock.writes().len();
    let (seen, checked_on) = std::sync::mpsc::channel();
    let check = |pass: bool| {
        let seen = seen.clone();
        Box::new(move || {
            seen.send(thread::current().name().map(str::to_owned))
                .unwrap();
            pass
        })
    };
    assert_eq!(
        lease.send_report_checked(report(&[SwitchButton::A]), check(false)),
        Err(ControllerError::Withheld)
    );
    assert_eq!(mock.writes().len(), before);
    let output = port.output();
    assert_eq!(output.connection_generation, generation);
    assert!(output.lease_active && output.baud_rate.is_some());
    assert_eq!(output.report, SwitchReport::NEUTRAL);

    lease
        .send_report_checked(report(&[SwitchButton::B]), check(true))
        .unwrap();
    lease.send_report(SwitchReport::NEUTRAL).unwrap();
    assert_eq!(
        mock.reports()[mock.reports().len() - 2..],
        [report(&[SwitchButton::B]), SwitchReport::NEUTRAL]
    );
    let written = mock.writes().len();
    assert_eq!(
        lease.send_report_checked(report(&[SwitchButton::A]), check(false)),
        Err(ControllerError::Withheld)
    );
    lease.release_neutral().unwrap();
    drop(lease);
    assert_eq!(mock.writes().len(), written);
    assert!(!port.output().lease_active);
    assert_eq!(
        checked_on.try_iter().collect::<Vec<_>>(),
        vec![Some("easycon-serial".to_owned()); 3]
    );
}
