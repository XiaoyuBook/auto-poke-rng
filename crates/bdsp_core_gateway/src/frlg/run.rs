//! 火红叶绿原生流程的运行：受理、设备复核、交接和收尾。
//!
//! 准备、运行、停止和停机回执由自动运行槽管理（见 [`crate::runs`]），这里只补上本流程特有的
//! 视频订阅、1080p 画面复核，以及在工作线程上执行校准。

use std::{
    panic::{AssertUnwindSafe, catch_unwind},
    sync::mpsc,
    time::Instant,
};

use arbiter::{AdmissionError, ReadinessChecker, ReadinessRejection, RunPermit, RunSlotState};
use controller_port::{ControllerLease, ControllerPort, NeutralReceipt, SERIAL_TIMEOUT};
use ecs_runtime::{AdapterError, GamepadSink, ScriptRunState, ScriptStatus};
use notifier::{TerminalEvent, TerminalStatus};
use run_kit::script_bridge::LeaseGamepadSink;

use super::{FrlgRunHooks, RunGate, VideoWatch, check_video, native::Calibration};
use crate::{
    CoreGateway, GatewayError,
    runs::{ReleaseReceipt, RunKind, RunTerminal},
};

/// 用户停止时流程返回的错误码，不算失败。
const STOPPED: &str = "SCRIPT_STOPPED";

fn stopped() -> GatewayError {
    GatewayError::coded("STOPPED", "已停止，本次运行未启动。")
}

fn run_busy() -> GatewayError {
    GatewayError::coded("RUN_BUSY", "已有自动任务正在准备、运行或收尾，请先停止。")
}

/// 准备中的火红叶绿运行（FR-16、FR-27、AUT.2）：运行令牌、受理时的视频代与控制器连接代，以及手柄预留。
///
/// 从受理起就占住自动运行槽：编辑器脚本、录制、测种与 OCR 被槽位挡住，手动串口被预留封住，
/// `scripts.stop`、`task.stop`、断开或更换伊机控、关窗排空都经运行令牌取消。
/// 交接前被丢弃时撤销预留、交回停机回执并等运行槽空出。
pub(super) struct PreparingRun<'a> {
    gateway: &'a CoreGateway,
    permit: RunPermit,
    receipt: ReleaseReceipt,
    video: VideoWatch,
    subscription: Option<video_hub::PublishGuard<'a>>,
    pub(super) video_generation: u64,
    pub(super) controller_generation: u64,
    controller: Option<ControllerPort>,
    armed: bool,
}

/// 交给工作线程的全部运行资源。手柄预留随它持有到收尾完成。
struct LiveRun {
    permit: RunPermit,
    receipt: ReleaseReceipt,
    video: VideoWatch,
    video_generation: u64,
}

impl PreparingRun<'_> {
    pub(super) fn run_number(&self) -> u64 {
        self.permit.run_number()
    }

    /// 准备期间的轻量复核（FR-46）：未被停止、视频与伊机控的代数均未变化。
    /// 尚未连接视频时不会提前报缺少画面，由 [`Self::check`] 在交接前统一核对。
    pub(super) fn check_alive(&self) -> Result<(), GatewayError> {
        // 先检查具体设备换代，再检查运行令牌（重连会同时取消令牌），
        // 确保断线重连透出准确的设备原因（FR-46）。
        if self.gateway.controller.output().connection_generation != self.controller_generation {
            return Err(GatewayError::coded(
                "CONTROLLER_LOST",
                "伊机控在准备期间断开或重连，本次运行未启动。",
            ));
        }
        if self.gateway.frames.generation() != self.video_generation {
            return Err(GatewayError::coded(
                "VIDEO_UNAVAILABLE",
                "视频在准备期间断开或换源，本次运行未启动。",
            ));
        }
        self.video
            .check()
            .map_err(|reason| GatewayError::coded("VIDEO_UNAVAILABLE", reason))?;
        #[cfg(test)]
        self.gateway.frlg.on_check(self.run_number());
        // SPEC-LOCK：停止请求立即取消运行令牌，交接和首键之前的每次复核都要读到它。
        if self.permit.cancel_token().is_cancelled() {
            return Err(stopped());
        }
        Ok(())
    }

    /// 同一次请求仍然有效：未被停止，视频仍是请求时那一代并有 1920×1080 画面，
    /// 伊机控仍是请求时那一次连接。
    pub(super) fn check(&self) -> Result<(), GatewayError> {
        self.check_alive()?;
        if self.gateway.controller.output().baud_rate.is_none() {
            return Err(GatewayError::coded(
                "CONTROLLER_LOST",
                "伊机控在准备期间断开或重连，本次运行未启动。",
            ));
        }
        check_video(self.gateway.frames.as_ref(), self.video_generation)
            .map_err(|reason| GatewayError::coded("VIDEO_UNAVAILABLE", reason))
    }

    /// 受理时接管手动输入并预留控制器（FR-27、AUT.2）。登记之后、预留之前收到的停止、
    /// 伊机控换代或关窗排空都在这里拒绝，预留前后均不写游戏键。
    fn reserve_controller(&mut self) -> Result<(), GatewayError> {
        #[cfg(test)]
        if let Some(hook) = self.gateway.frlg.takeover_hook.lock().unwrap().take() {
            hook(self.gateway);
        }
        self.check_alive()?;
        self.gateway.takeover()?;
        self.check_alive()?;
        // 与其他自动任务相同：按录制会话、控制器的顺序预留，换代即 ControllerLost。
        let controller = self
            .gateway
            .reserve_automation_controller(self.controller_generation)
            .inspect_err(|error| self.withdraw(Err(error.message.clone())))?;
        self.controller = Some(controller);
        self.gateway.sync_activity();
        self.check_alive()
    }

    /// 撤销未交接的运行，`released` 是动作租约的归中结果。重复调用无效果。
    fn withdraw(&mut self, released: Result<(), String>) {
        if !std::mem::take(&mut self.armed) {
            return;
        }
        // SPEC-LOCK：先交回归中结果再等回执，否则运行槽要等满停止期限；槽位空出后才放开手柄和登记。
        self.receipt.settle(released);
        self.gateway.drain_run(&self.permit);
        self.controller = None;
        self.gateway.runs.unregister(self.permit.run_id());
        self.gateway.sync_activity();
    }

    /// 取得动作租约并交给工作线程执行 `job`。失败时已归中、释放预留且没有发过游戏键。
    pub(super) fn start(
        mut self,
        job: Calibration,
        hooks: FrlgRunHooks,
    ) -> Result<(), GatewayError> {
        // FR-27 / AUT.1：归中与订阅期间仍处于准备态，停止请求随时可取消。
        self.check()?;
        let controller = self.controller.clone().expect("准备期间持有控制器预留");
        let lease = controller.acquire().map_err(|error| {
            // 取得租约时的归中没有写成功，回执不能写成已归中。
            self.withdraw(Err(error.to_string()));
            GatewayError::from_error(error)
        })?;
        // FR-63 / AUT.1：acquire() 阻塞归中期间可能收到本次运行的停止请求或设备换代，
        // 取消时同步释放租约和预留，再返回 STOPPED。
        if let Err(error) = self.check() {
            let released = match lease.release_neutral() {
                Ok(()) => Ok(()),
                Err(_) => release(&lease),
            };
            drop(lease);
            drop(controller);
            self.withdraw(released);
            return Err(error);
        }
        // FRLG-01：工作线程订阅成功后才释放准备期订阅，两者共享首次尺寸故障。
        let (ready, subscribed) = mpsc::channel();
        let (start, accepted) = mpsc::channel::<(ControllerLease, ControllerPort)>();
        let gateway = self.gateway.clone();
        let live = LiveRun {
            permit: self.permit.clone(),
            receipt: self.receipt.clone(),
            video: self.video.clone(),
            video_generation: self.video_generation,
        };
        let unverified = job.unverified();
        let subscription = self
            .gateway
            .spawn("frlg-run", move || {
                #[cfg(test)]
                if let Some(hook) = gateway.frlg.resubscribe_hook.lock().unwrap().take() {
                    hook(&gateway);
                }
                let subscribed = live
                    .video
                    .subscribe(gateway.frames.as_ref(), live.video_generation);
                let _subscription = match subscribed {
                    Ok(subscription) => {
                        let _ = ready.send(Ok(()));
                        subscription
                    }
                    Err(error) => {
                        let _ = ready.send(Err(error));
                        return;
                    }
                };
                // 交接前不持有租约。准备失败由入口在返回前同步归中，关闭通道即撤销工作线程。
                if let Ok((lease, controller)) = accepted.recv() {
                    gateway.run_frlg(live, lease, controller, &job, &hooks);
                }
            })
            .and_then(|()| {
                subscribed
                    .recv()
                    .map_err(GatewayError::from_error)
                    .and_then(|result| result)
            });
        // SPEC-LOCK：运行槽只允许未取消的准备态进入 Running，这是唯一一次交接。
        // 停止请求在此之前到达则交接失败，之后到达则由工作线程的令牌接管。
        let checked = subscription.and_then(|()| self.check()).and_then(|()| {
            let gateway = self.gateway;
            gateway
                .begin_flow(self.run_number(), unverified, || {
                    gateway.arbiter.mark_running(&self.permit)
                })
                .then_some(())
                .ok_or_else(stopped)
        });
        if let Err(error) = checked {
            let released = release(&lease);
            drop(lease);
            drop(controller);
            self.withdraw(released.clone());
            #[cfg(test)]
            if let Some(hook) = self
                .gateway
                .frlg
                .subscription_error_hook
                .lock()
                .unwrap()
                .take()
            {
                hook(self.gateway);
            }
            return Err(match released {
                Ok(()) => error,
                Err(reason) => {
                    GatewayError::coded("CONTROLLER_LOST", format!("{error}，归中失败：{reason}"))
                }
            });
        }
        self.armed = false;
        // SPEC-LOCK：放行前交出最后一份预留，瞬时结束也不能让入口的副本挡住下一次启动。
        self.controller = None;
        start
            .send((lease, controller))
            .expect("工作线程订阅后一直等待交接");
        self.gateway.sync_activity();
        Ok(())
    }
}

impl Drop for PreparingRun<'_> {
    fn drop(&mut self) {
        // 归中失败都已先交回原因。走到这里的运行没有取得过动作租约，手柄保持中立。
        self.withdraw(Ok(()));
    }
}

/// 在串口期限内归中并释放动作租约，失败返回原因。
fn release(lease: &ControllerLease) -> Result<(), String> {
    match lease.release_with_deadline(Instant::now() + SERIAL_TIMEOUT) {
        NeutralReceipt::Failed { error, .. } => Err(error.to_string()),
        _ => Ok(()),
    }
}

impl CoreGateway {
    /// 受理一次火红叶绿运行：首次阻塞操作前取得运行令牌并记下此刻的设备代，
    /// 随即接管手动输入并按当前连接代预留控制器（FR-46、AUT.1、AUT.2、SPEC-LOCK）。
    ///
    /// 受理即视为流程开始：核对方案与载入内置图库期间手柄已被本次运行独占，虚拟手柄、
    /// 编辑器脚本与录制都不能插入按键，虚拟手柄浮窗只能查看。
    /// 伊机控未连接时直接拒绝，不做准备；视频画面在交接前由 [`PreparingRun::check`] 复核。
    pub(super) fn admit_frlg(&self) -> Result<PreparingRun<'_>, GatewayError> {
        if self.editor_script_running() {
            return Err(GatewayError::coded(
                "SCRIPT_BUSY",
                "已有脚本正在运行，请先停止。",
            ));
        }
        let receipt = ReleaseReceipt::default();
        let mut run = {
            // 占槽与登记之间不放停止请求进来，停止因此总能认出这是火红叶绿运行。
            let _boundary = self.runs.boundary();
            if self.run_active() {
                return Err(run_busy());
            }
            // AUT.2：预留需要当前连接；未连接时在受理前拒绝，不登记、不做准备。
            if self.controller.output().baud_rate.is_none() {
                return Err(GatewayError::new("请先连接伊机控。"));
            }
            let permit = ReadinessChecker::default()
                .check_and_prepare(&(), &self.arbiter, receipt.stop_plan())
                .admission
                .map_err(|rejection| match rejection {
                    // 珍钻任务占槽之后、登记之前也算另有自动任务，与上面的登记检查同一结论（R.3）。
                    ReadinessRejection::Admission(AdmissionError::AutomationBusy) => run_busy(),
                    ReadinessRejection::Admission(error) => {
                        crate::capture::interactive_admission_error(error)
                    }
                    ReadinessRejection::MissingRequired => unreachable!("没有登记预检规则"),
                })?;
            self.runs.register(permit.clone(), RunKind::Frlg);
            PreparingRun {
                gateway: self,
                permit,
                receipt,
                video: VideoWatch::default(),
                subscription: None,
                video_generation: self.frames.generation(),
                controller_generation: self.controller.output().connection_generation,
                controller: None,
                armed: true,
            }
        };
        self.sync_activity();
        // AUT.1：注册首帧会触发 MJPG 解码。停止必须能在解码期间定位到同一请求。
        #[cfg(test)]
        if let Some(hook) = self.frlg.subscribe_hook.lock().unwrap().take() {
            hook(self);
        }
        run.subscription = run
            .video
            .subscribe(self.frames.as_ref(), run.video_generation)?;
        run.check_alive()?;
        run.reserve_controller()?;
        Ok(run)
    }

    /// 火红叶绿是否在准备或运行（占用控制器预留的是它，而不是珍钻任务）。
    pub(crate) fn frlg_busy(&self) -> Option<&'static str> {
        let (run, RunKind::Frlg) = self.active_run()? else {
            return None;
        };
        // 准备期被停止后仍要等请求退出，槽位状态已是 Stopping，此时不再算准备中。
        Some(match self.arbiter.current_run() {
            Some((current, RunSlotState::Preparing)) if current == run => "preparing",
            _ => "running",
        })
    }

    /// 在工作线程上执行原生校准：复核停止、手柄连接代与视频有效性，结束后统一收尾。
    fn run_frlg(
        &self,
        run: LiveRun,
        lease: ControllerLease,
        controller: ControllerPort,
        job: &Calibration,
        hooks: &FrlgRunHooks,
    ) {
        let cancel = run.permit.cancel_token();
        let controller_generation = lease.token().connection_generation;
        let frames = self.frames.as_ref();
        // SPEC-LOCK：每次发键和识别前复核手柄连接代与当前 1080p 视频状态。
        let guard = || -> Result<(), AdapterError> {
            if self.controller.output().connection_generation != controller_generation {
                let _ = cancel.cancel();
                return Err(AdapterError {
                    code: "CONTROLLER_LOST".into(),
                    message: "伊机控连接已变化".into(),
                });
            }
            if let Err(reason) = run
                .video
                .check()
                .and_then(|()| check_video(frames, run.video_generation))
            {
                return Err(AdapterError {
                    code: "VIDEO_UNAVAILABLE".into(),
                    message: reason,
                });
            }
            Ok(())
        };
        #[cfg(test)]
        let on_check = || self.frlg.on_check(run.permit.run_number());
        let mut pad = LeaseGamepadSink::new(lease);
        let mut gate = RunGate::new(&cancel, &guard);
        gate.rounds = Some(job.rounds(self, run.permit.run_id()));
        #[cfg(test)]
        {
            gate.on_check = Some(&on_check);
        }
        // 线程异常也必须归中并清除登记，否则之后的任务全部被挡住。
        let result = catch_unwind(AssertUnwindSafe(|| {
            job.run(
                self,
                run.video_generation,
                &mut gate,
                &run.video,
                &hooks.initialization,
                &mut pad,
            )
        }))
        .unwrap_or_else(|_| {
            Err(AdapterError {
                code: "FRLG_PANIC".into(),
                message: "运行线程异常终止".into(),
            })
        });
        self.finish_frlg(&run, pad, controller, &gate, result);
    }

    // SPEC-LOCK / FR-40：手柄归中、停机回执完成并释放预留之后，才向界面发布终态。
    // 存图时到达的停止与已经发生的故障分开处理，归中失败始终上报。
    // SPEC-FRLG：已经判出闪光时终态固定为遇闪。归中失败、线程异常追加在结论后面并发警告，不改成异常结束，
    // 否则通知里看不出画面上有闪光。停机回执照实写归中的结果。
    fn finish_frlg(
        &self,
        run: &LiveRun,
        mut pad: LeaseGamepadSink,
        controller: ControllerPort,
        gate: &RunGate<'_>,
        result: Result<(), AdapterError>,
    ) {
        let shiny = gate.outcome.shiny.get();
        let completed = result.is_ok() || shiny;
        let mut error = result
            .err()
            .filter(|e| e.code != STOPPED)
            .map(|e| e.message);
        let release = pad.release_after_run(true, true);
        drop(pad);
        let released = release.as_ref().map(|_| ()).map_err(|e| e.message.clone());
        run.receipt.settle(released.clone());
        if let Err(fault) = release {
            let reason = error.map_or_else(String::new, |reason| format!("{reason}，"));
            error = Some(format!("{reason}归中失败：{}", fault.message));
        }
        let fault = if shiny { error.take() } else { None };
        if let Some(fault) = &fault {
            gate.outcome.append(fault);
            self.publish_frlg_warning(format!("已检测到闪光，收尾没有完成，{fault}"));
        }
        gate.close_round(self, error.as_deref(), completed, released);
        // FR-85：故障照常归档，原因里先写结论。
        if fault.is_some() {
            let ended = gate.outcome.text.borrow().clone().unwrap_or_default();
            gate.archive_failure(self, &ended);
        }
        let mut state = ScriptRunState::default();
        let (status, code, title, detail) = if let Some(message) = error {
            gate.archive_failure(self, &message);
            self.publish_frlg_warning(format!("原生校准停止：{message}"));
            state.status = ScriptStatus::Error;
            state.error = Some(message.clone());
            (
                TerminalStatus::Failed,
                "failed",
                "火红叶绿运行异常结束",
                message,
            )
        } else if completed {
            // 流程自己写下的最后一句说明了为什么停：出闪、已对齐或无需调整。
            let detail = gate
                .outcome
                .text
                .take()
                .unwrap_or_else(|| "本次运行已完成".into());
            (
                TerminalStatus::Completed,
                "completed",
                "火红叶绿运行结束",
                detail,
            )
        } else {
            (
                TerminalStatus::Stopped,
                "userStopped",
                "火红叶绿运行已停止",
                "已按请求停止，手柄已归中。".into(),
            )
        };
        self.drain_run(&run.permit);
        // 测试固定运行槽排空与通知终态之间的一次活动扫描。
        #[cfg(test)]
        self.sync_activity();
        // SPEC-16：成功、失败与停止都发布终态，是否弹窗或发 QQ 由通知设置决定。
        self.publish_run_terminal(RunTerminal {
            event: TerminalEvent {
                run_id: run.permit.run_id().to_owned(),
                status,
                code: code.into(),
                title: title.into(),
                detail,
            },
            image: None,
        });
        // SPEC-LOCK：交还登记与发布终态在同一把锁内完成。分开做时，两步之间启动的下一次运行
        // 会被本线程的终态改成空闲，界面随之失去停止按钮。
        self.runs.unregister_after(run.permit.run_id(), || {
            self.finish_flow(state, || drop(controller))
        });
        self.sync_activity();
    }
}
