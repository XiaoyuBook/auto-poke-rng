//! 手柄录制、浮窗边沿与控制器预留交接。

use super::*;

impl CoreGateway {
    /// 外部手动通道关闭时完成录制。串口归中由该转换的发起方负责。
    pub(crate) fn stop_recording(&self) {
        let _ = self.update_recording(&mut self.script.0.lock().unwrap(), "stop", false);
    }

    /// SPEC-LOCK/29：按录制会话、控制器的顺序预留当前连接代数，失败返回串口错误。
    /// 预留会等在途按键写完再归中。此时若允许暂停或停止先结算，最后一笔按键会丢失。
    /// 只在交接期间持有会话锁，后续运行槽准入、宿主回调和工作线程均不带锁。
    pub(crate) fn reserve_automation_controller(
        &self,
        generation: u64,
    ) -> Result<ControllerPort, GatewayError> {
        let _session = self.script.0.lock().unwrap();
        self.controller
            .reserve_for_automation(generation)
            .map_err(GatewayError::from_error)
    }

    /// 在启用原生输入前登记单调递增的窗口代数与首帧水位。重复或过时代数不改变状态。
    pub fn gamepad_opening(&self, generation: u64) {
        let mut session = self.script.0.lock().unwrap();
        if generation <= session.pad_generation {
            return;
        }
        self.drain_manual_taps(&mut session, usize::MAX, None);
        if session.pad_open {
            let _ = self.update_recording(&mut session, "stop", false);
        }
        session.pad_generation = generation;
        session.pad_open = true;
        session.pad_first_edge = Some(self.host.next_manual_edge());
        session.pad_open_reported = false;
        session.pad_dom = [0; 4];
    }

    /// 采样启用后的手动状态。未提前登记的调用兼容原有的单步开窗接口。
    pub fn gamepad_opened(&self, generation: u64) {
        self.gamepad_opening(generation);
        let mut session = self.script.0.lock().unwrap();
        if !session.pad_open || session.pad_generation != generation || session.pad_open_reported {
            return;
        }
        session.pad_open_reported = true;
        let output = self.controller.output();
        let mut entry = pad_log(
            generation,
            output.connection_generation,
            "pad.open",
            LogLevel::Debug,
            "虚拟手柄已打开",
        );
        entry.context.extend([
            ("manualState".into(), json!(output.manual_state)),
            ("baudRate".into(), json!(output.baud_rate)),
            ("leaseActive".into(), json!(output.lease_active)),
        ]);
        self.logs.publish(entry);
    }

    /// 将分发线程汇总的映射键处理结果写入所属浮窗的日志。阶段只含处理结果，不含键值。
    pub fn gamepad_input(&self, generation: u64, stage: &'static str) {
        let (summary, level) = match stage {
            "hookAccepted" => ("虚拟手柄已收到映射键", LogLevel::Debug),
            "hookBlockedUi" => ("虚拟手柄映射键被当前菜单或对话框暂停", LogLevel::Info),
            "hookStandby" => ("虚拟手柄收到映射键时键盘控制未启用", LogLevel::Info),
            "hookInjected" => ("虚拟手柄已透传软件注入的映射键", LogLevel::Debug),
            "hookHeld" => ("虚拟手柄正在等先前按住的映射键松开", LogLevel::Debug),
            "shortcutAccepted" => ("虚拟手柄已接收关闭快捷键", LogLevel::Debug),
            "shortcutPassed" => ("虚拟手柄已透传关闭快捷键", LogLevel::Debug),
            "hookQueueReset" => ("虚拟手柄输入队列正在归中", LogLevel::Debug),
            "dispatchStale" => ("虚拟手柄映射键在分发前已超时，已请求归中", LogLevel::Warn),
            "dispatchFenced" => ("虚拟手柄映射键因输入状态切换而取消", LogLevel::Debug),
            "submitAccepted" => ("虚拟手柄映射输入已进入串口队列", LogLevel::Debug),
            "submitRejected" => ("虚拟手柄映射输入未获串口队列接收", LogLevel::Warn),
            _ => return,
        };
        let session = self.script.0.lock().unwrap();
        if session.pad_open && session.pad_generation == generation {
            let mut entry = pad_log(
                generation,
                self.controller.output().connection_generation,
                "pad.input",
                level,
                summary,
            );
            entry.context.insert("stage".into(), json!(stage));
            self.logs.publish(entry);
        }
    }

    /// 记录原生回调首见的分类。参数只含前台类型和输入类别，没有键值。
    pub fn gamepad_hook_probe(
        &self,
        generation: u64,
        foreground: &'static str,
        category: &'static str,
    ) {
        let session = self.script.0.lock().unwrap();
        if session.pad_open && session.pad_generation == generation {
            let mut entry = pad_log(
                generation,
                self.controller.output().connection_generation,
                "pad.hook",
                LogLevel::Debug,
                "虚拟手柄原生键盘回调观察",
            );
            entry.context.extend([
                ("foreground".into(), json!(foreground)),
                ("category".into(), json!(category)),
            ]);
            self.logs.publish(entry);
        }
    }

    /// 累计前台 WebView 的两个验收按键，其中 `shortcut` 表示关闭快捷键类别。
    pub fn gamepad_dom_probe(&self, generation: u64, overlay: bool, shortcut: bool) {
        let mut session = self.script.0.lock().unwrap();
        if !session.pad_open || session.pad_generation != generation {
            return;
        }
        let index = usize::from(overlay) * 2 + usize::from(shortcut);
        let count = session.pad_dom[index].saturating_add(1);
        session.pad_dom[index] = count;
        if count == 1 {
            self.log_pad_dom(generation, index, count);
        }
    }

    fn log_pad_dom(&self, generation: u64, index: usize, count: u32) {
        let mut entry = pad_log(
            generation,
            self.controller.output().connection_generation,
            "pad.dom",
            LogLevel::Debug,
            "虚拟手柄 WebView 键盘消息计数",
        );
        entry.context.extend([
            (
                "window".into(),
                json!(if index < 2 { "main" } else { "pad" }),
            ),
            // 每个窗口占两个计数槽，奇数槽记录关闭快捷键。
            ("shortcut".into(), json!(!index.is_multiple_of(2))),
            ("count".into(), json!(count)),
        ]);
        self.logs.publish(entry);
    }

    pub(crate) fn close_recording_pad(&self, generation: u64) {
        let mut session = self.script.0.lock().unwrap();
        if session.pad_open && session.pad_generation == generation {
            self.drain_manual_taps(&mut session, usize::MAX, None);
            session.pad_first_edge = None;
            for (index, &count) in session.pad_dom.iter().enumerate() {
                if count > 1 {
                    self.log_pad_dom(generation, index, count);
                }
            }
            session.pad_open = false;
            let _ = self.update_recording(&mut session, "stop", false);
        }
    }

    pub(super) fn set_recording(&self, action: &str) -> Result<(), GatewayError> {
        self.update_recording(&mut self.script.0.lock().unwrap(), action, true)
    }

    fn update_recording(
        &self,
        session: &mut ScriptSession,
        action: &str,
        neutralize: bool,
    ) -> Result<(), GatewayError> {
        let mut neutral = None;
        match action {
            "start" | "resume" => {
                let required = if action == "start" {
                    matches!(session.recording, Recording::Off)
                } else {
                    matches!(session.recording, Recording::Paused)
                };
                if !required {
                    return Ok(());
                }
                let output = self.controller.output();
                // SPEC-LOCK/29：自动流程在倒计时和两段脚本之间没有动作租约，任务预留仍然生效。
                if output.baud_rate.is_none() || session.active.is_some() || output.input_locked() {
                    return Err(GatewayError::new(
                        "请先连接伊机控，并待自动脚本结束后再行录制。",
                    ));
                }
                // SPEC-29: 同毫秒恢复时，暂停期间产生的迟到边沿也不能进入新录制段。
                let started_edge = self.host.next_manual_edge();
                let now = self.clock.now_ms();
                session.recording = Recording::On(Tape {
                    recorder: ScriptRecorder::new(now),
                    started_ms: now,
                    started_edge,
                    last_ms: now,
                    hat: HatDir::Center,
                    generation: output.connection_generation,
                });
            }
            "pause" | "stop" => {
                if matches!(session.recording, Recording::Off)
                    || (action == "pause" && matches!(session.recording, Recording::Paused))
                {
                    return Ok(());
                }
                let next = if action == "pause" {
                    Recording::Paused
                } else {
                    Recording::Off
                };
                let end = RecordingCutoff {
                    edge_seq: self.host.next_manual_edge(),
                    at_ms: self.clock.now_ms(),
                };
                if matches!(session.recording, Recording::On(_)) {
                    // SPEC-29: 先结算已写出的边沿，避免快速输入后立刻点击结束时丢失按键。
                    self.drain_manual_taps(session, usize::MAX, Some(end));
                    // SPEC-LOCK/29：自动任务预留已等待在途按键、完成归中。若玩家在宿主
                    // 接管结束前点暂停或停止，只结算文本，不再用手动通道抢发第二次归中。
                    if neutralize && !self.controller.output().automation_reserved {
                        // SPEC-29: 点击结束即松键。归中回执之后再补收先前在驱动里写入的报告。
                        // 外部断开、浮窗关闭和接管由各自路径归中，避免重复发送和阻塞关机预算。
                        neutral = Some(self.controller.send_neutral());
                        self.drain_manual_taps(session, usize::MAX, Some(end));
                    }
                }
                if let Recording::On(tape) = std::mem::replace(&mut session.recording, next) {
                    // SPEC-29: 物理按键可能仍按住，脚本文本也要补齐对应的抬起或摇杆复位。
                    let written = tape.recorder.lines().len();
                    let text = tape
                        .recorder
                        .finish(end.at_ms.max(tape.last_ms))
                        .map_err(GatewayError::new)?;
                    self.emit_recorded(text.lines().skip(written).map(str::to_owned).collect());
                }
            }
            _ => return Err(GatewayError::new("未知的录制操作。")),
        }
        self.emit(session.event());
        // SPEC-29: 即使掉线导致归中失败，仍须保留已录内容和补写的释放，并把串口错误返回页面。
        if let Some(NeutralReceipt::Failed { error, .. }) = neutral {
            return Err(GatewayError::from_error(error));
        }
        Ok(())
    }

    pub(crate) fn sync_manual_taps(&self) {
        self.drain_manual_taps(&mut self.script.0.lock().unwrap(), 256, None);
    }

    fn drain_manual_taps(
        &self,
        session: &mut ScriptSession,
        limit: usize,
        end: Option<RecordingCutoff>,
    ) {
        // 窗口切换和观察线程共用接收者。关闭时先结算已写成功的边沿，避免 16 ms 观察周期吞掉首报。
        for _ in 0..limit {
            let Ok(tap) = session.taps.try_recv() else {
                break;
            };
            if session
                .pad_first_edge
                .is_some_and(|start| tap.edge.edge_seq > start)
                && tap.report != SwitchReport::NEUTRAL
            {
                session.pad_first_edge = None;
                self.logs.publish(pad_log(
                    session.pad_generation,
                    tap.edge.connection_generation,
                    "pad.firstWrite",
                    LogLevel::Debug,
                    "虚拟手柄首个非中立手动报告已写入串口",
                ));
            }
            self.record_manual_tap(session, tap, end);
        }
    }

    /// 只消费串口已成功写出的手动边沿。过期连接或录制开始前的排队输入不属于本段。
    fn record_manual_tap(
        &self,
        session: &mut ScriptSession,
        tap: ManualTap,
        end: Option<RecordingCutoff>,
    ) {
        let Recording::On(tape) = &mut session.recording else {
            return;
        };
        let edge = tap.edge;
        if edge.connection_generation != tape.generation
            || edge.observed_at_ms < tape.started_ms
            || edge.edge_seq <= tape.started_edge
            || end.is_some_and(|end| edge.edge_seq >= end.edge_seq)
        {
            return;
        }
        // 同一键盘帧共用保留赋值的最新观察时刻，显式边沿仍用各自源时间。
        // 两条路径交错时按写入顺序钳到上一时刻，避免产生负等待。
        // SPEC-29: 共享边沿号排除点击结束后的同毫秒输入；合并帧的时刻也不能越过结束边界。
        let at_ms = end.map_or(tap.effective_at_ms, |end| {
            tap.effective_at_ms.min(end.at_ms)
        });
        tape.last_ms = tape.last_ms.max(at_ms);
        let inputs = match edge.change {
            ManualInputChange::Button { button, pressed } => {
                vec![button_input(button_key(button), pressed)]
            }
            ManualInputChange::LeftStick(pos) => vec![ScriptInput::Stick {
                side: StickSide::Left,
                x: pos.x,
                y: pos.y,
            }],
            ManualInputChange::RightStick(pos) => vec![ScriptInput::Stick {
                side: StickSide::Right,
                x: pos.x,
                y: pos.y,
            }],
            ManualInputChange::Hat(hat) => {
                let old = std::mem::replace(&mut tape.hat, hat);
                if old == hat {
                    return;
                }
                hat_key(old)
                    .map(|key| button_input(key, false))
                    .into_iter()
                    .chain(hat_key(hat).map(|key| button_input(key, true)))
                    .collect()
            }
        };
        let mut lines = Vec::new();
        for input in inputs {
            if let Ok(written) = tape.recorder.record(tape.last_ms, &input) {
                lines.extend_from_slice(written);
            }
        }
        self.emit_recorded(lines);
    }

    fn emit_recorded(&self, lines: Vec<String>) {
        if !lines.is_empty() {
            self.emit(json!({"type":"script.recorded","lines":lines}));
        }
    }
}

fn pad_log(
    generation: u64,
    connection: u64,
    event: &str,
    level: LogLevel,
    summary: &str,
) -> LogMessage {
    let mut entry = LogMessage::new(crate::wall_ms(), level, "easycon", summary);
    entry.context.extend([
        ("event".into(), json!(event)),
        ("padGeneration".into(), json!(generation.to_string())),
        ("connectionGeneration".into(), json!(connection.to_string())),
    ]);
    entry
}

pub(super) fn button_input(key: &str, pressed: bool) -> ScriptInput {
    ScriptInput::Button {
        key: key.to_owned(),
        pressed,
    }
}

fn button_key(button: SwitchButton) -> &'static str {
    match button {
        SwitchButton::A => "A",
        SwitchButton::B => "B",
        SwitchButton::X => "X",
        SwitchButton::Y => "Y",
        SwitchButton::L => "L",
        SwitchButton::R => "R",
        SwitchButton::Zl => "ZL",
        SwitchButton::Zr => "ZR",
        SwitchButton::Minus => "MINUS",
        SwitchButton::Plus => "PLUS",
        SwitchButton::LStick => "LCLICK",
        SwitchButton::RStick => "RCLICK",
        SwitchButton::Home => "HOME",
        SwitchButton::Capture => "CAPTURE",
    }
}

pub(super) fn hat_key(hat: HatDir) -> Option<&'static str> {
    Some(match hat {
        HatDir::Up => "UP",
        HatDir::UpRight => "UPRIGHT",
        HatDir::Right => "RIGHT",
        HatDir::DownRight => "DOWNRIGHT",
        HatDir::Down => "DOWN",
        HatDir::DownLeft => "DOWNLEFT",
        HatDir::Left => "LEFT",
        HatDir::UpLeft => "UPLEFT",
        HatDir::Center => return None,
    })
}
