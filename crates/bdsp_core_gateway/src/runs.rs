//! 自动运行的登记、停止与终态。各游戏的自动任务共用 `AutomationRunSlot` 的准备、运行和停机回执，
//! 对外只认运行编号；终态经同一事件交给通知。

use std::{
    sync::{Arc, Condvar, Mutex, MutexGuard, PoisonError, mpsc},
    time::{Duration, Instant},
};

use arbiter::{DrainFailure, FlushHook, RunPermit, StopPlan};
use bdsp_automation::ports::{AutomationSink, WorkflowEvent};
use bdsp_ledger::TaskKind;
use notifier::{NotificationImage, TerminalEvent};

use crate::CoreGateway;

/// 一次停止等待归中与收尾的真实时间预算。
pub(crate) const STOP_TIMEOUT: Duration = Duration::from_secs(5);

/// 占用自动运行槽的任务种类，只决定占用文案和停止时发布哪一种状态事件。
#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub(crate) enum RunKind {
    /// 珍钻的定点、御三家与 TID 任务，状态经 `run.*` 事件发布。
    Task(TaskKind),
    /// 火红叶绿原生流程，状态经 `script.state` 发布。
    Frlg,
}

/// 已登记的运行，以及运行终态的订阅者。
#[derive(Default)]
pub(crate) struct RunState {
    /// 停止与启动提交的共同边界，见 [`Self::boundary`]。
    boundary: Mutex<()>,
    /// 从登记到运行发布终态。停止只取消令牌，登记由运行自己交还。
    active: Mutex<Option<(RunPermit, RunKind)>>,
    terminals: Mutex<Vec<mpsc::Sender<RunTerminal>>>,
}

impl RunState {
    /// SPEC-LOCK：停止请求与“复核取消、写盘并登记”互斥，停止要么赶在提交前生效，
    /// 要么作用于已登记的运行。持有期间可以读取登记，不能再请求停止。
    pub(crate) fn boundary(&self) -> MutexGuard<'_, ()> {
        self.boundary.lock().unwrap_or_else(PoisonError::into_inner)
    }

    fn active(&self) -> MutexGuard<'_, Option<(RunPermit, RunKind)>> {
        self.active.lock().unwrap_or_else(PoisonError::into_inner)
    }

    pub(crate) fn register(&self, permit: RunPermit, kind: RunKind) {
        *self.active() = Some((permit, kind));
    }

    /// 测试用：已登记运行的令牌，用来在结束后核对停机回执。
    #[cfg(test)]
    pub(crate) fn permit(&self) -> Option<RunPermit> {
        self.active().as_ref().map(|(permit, _)| permit.clone())
    }

    /// 测试用：登记此刻是否已对外交还。正被持有时返回假，可在持锁线程上调用。
    #[cfg(test)]
    pub(crate) fn released(&self) -> bool {
        self.active.try_lock().is_ok_and(|active| active.is_none())
    }

    /// 收尾完毕后交还编号为 `run_id` 的登记。调用前须已排空运行槽并释放手柄预留。
    /// 登记已空或属于另一次运行时不作改动，旧线程因此不会清掉期间启动的下一次运行。
    pub(crate) fn unregister(&self, run_id: &str) {
        self.unregister_after(run_id, || {});
    }

    /// 同 [`Self::unregister`]，在同一把锁内先执行 `publish`，使终态事件与空闲对外同时生效。
    pub(crate) fn unregister_after(&self, run_id: &str, publish: impl FnOnce()) {
        let mut active = self.active();
        publish();
        if active
            .as_ref()
            .is_some_and(|(permit, _)| permit.run_id() == run_id)
        {
            *active = None;
        }
    }
}

/// 与游戏无关的运行终态，每次运行至多发布一次。`event.run_id` 是运行编号。
#[derive(Clone)]
pub(crate) struct RunTerminal {
    pub(crate) event: TerminalEvent,
    /// 随 QQ 通知发送的停机画面，没有可保留的画面时为空。
    pub(crate) image: Option<NotificationImage>,
}

/// 运行线程交回的手柄归中结果。停机回执等到这份结果才完成，首个结果有效。
#[derive(Clone, Default)]
pub(crate) struct ReleaseReceipt(Arc<(Mutex<Option<Result<(), String>>>, Condvar)>);

impl ReleaseReceipt {
    /// 手柄已归中，或本次运行从未取得动作租约时交 `Ok`；归中失败交原因。
    pub(crate) fn settle(&self, result: Result<(), String>) {
        let mut slot = self.0.0.lock().unwrap_or_else(PoisonError::into_inner);
        slot.get_or_insert(result);
        self.0.1.notify_all();
    }

    /// SPEC-LOCK：把归中结果绑定为停机回执的 `controller` 项。取消后运行槽一直停在 `Stopping`，
    /// 直到结果交回或停止期限用尽，因此回执不会早于归中，也不会在归中前准入其他任务。
    /// 这里只等待结果，不写串口，避免和运行线程自己的归中争抢。
    pub(crate) fn stop_plan(&self) -> StopPlan {
        let receipt = self.clone();
        StopPlan::new(
            None,
            vec![FlushHook::new("controller", move |context| {
                let (slot, changed) = &*receipt.0;
                let result = changed
                    .wait_timeout_while(
                        slot.lock().unwrap_or_else(PoisonError::into_inner),
                        context.remaining(),
                        |result| result.is_none(),
                    )
                    .unwrap_or_else(PoisonError::into_inner)
                    .0;
                match &*result {
                    Some(Ok(())) => Ok(()),
                    Some(Err(reason)) => Err(DrainFailure::new(
                        "controller",
                        "neutral_failed",
                        reason.clone(),
                    )),
                    None => Err(DrainFailure::new(
                        "controller",
                        "timed_out",
                        "运行线程未在停止期限内归中",
                    )),
                }
            })],
        )
    }
}

impl CoreGateway {
    /// 当前自动运行的编号，准备期与运行期相同，空闲时为 `None`。宿主用它把 Esc 绑定到这一次运行。
    pub fn stoppable_run(&self) -> Option<u64> {
        self.arbiter.current_run().map(|(run, _)| run)
    }

    /// 停止编号为 `run` 的自动运行，准备期与运行期均可，不等待收尾。编号不是当前运行时不做任何事，
    /// 上一轮迟到的 Esc 因此不会误停新一轮。
    pub fn stop_run(&self, run: u64) {
        self.stop_where(Some(run));
    }

    /// 停止此刻的自动运行，供断开、更换伊机控等作用于当前设备占用者的路径使用。
    pub(crate) fn stop_current_run(&self) {
        self.stop_where(None);
    }

    /// 前端按 `runId` 停止。只作用于已登记的运行。
    pub(crate) fn stop_run_id(&self, id: &str) {
        let run = self
            .runs
            .active()
            .as_ref()
            .filter(|(permit, _)| permit.run_id() == id)
            .map(|(permit, _)| permit.run_number());
        if let Some(run) = run {
            self.stop_run(run);
        }
    }

    fn stop_where(&self, run: Option<u64>) {
        let boundary = self.runs.boundary();
        let deadline = Instant::now() + STOP_TIMEOUT;
        let active = self.runs.active().clone();
        let Some((permit, kind)) = active else {
            // SPEC-LOCK：珍钻任务在接管期间已占运行槽但尚未登记，也要能停止。
            // 持有提交边界时取消，启动线程随后复核即会放弃写盘。
            match run {
                Some(run) => self.arbiter.request_stop_run(run, deadline),
                None => self.arbiter.request_stop_current(deadline),
            };
            return;
        };
        drop(boundary);
        if run.is_some_and(|run| run != permit.run_number()) {
            return;
        }
        if let RunKind::Task(_) = kind {
            self.on_event(WorkflowEvent::RunStopping {
                run_id: permit.run_id().to_owned(),
                by_user: true,
            });
        }
        self.arbiter.request_stop(&permit, deadline);
        if kind == RunKind::Frlg {
            self.publish_flow_stopping(permit.run_number());
        }
        self.sync_activity();
    }

    /// 结束运行槽中的会话并等待回执。运行器自行归中，这里不追加串口报文，避免覆盖停机现场。
    pub(crate) fn drain_run(&self, permit: &RunPermit) {
        let deadline = Instant::now() + STOP_TIMEOUT;
        if let Some(ticket) = self.arbiter.request_stop(permit, deadline) {
            ticket.wait_until(deadline);
        }
    }

    /// 是否有已登记的运行，收尾完毕前一直为真。
    pub(crate) fn run_active(&self) -> bool {
        self.runs.active().is_some()
    }

    /// 已登记运行的编号与种类。
    pub(crate) fn active_run(&self) -> Option<(u64, RunKind)> {
        self.runs
            .active()
            .as_ref()
            .map(|(permit, kind)| (permit.run_number(), *kind))
    }

    /// 已登记的珍钻任务种类。
    pub(crate) fn automation_kind(&self) -> Option<TaskKind> {
        match self.active_run()?.1 {
            RunKind::Task(kind) => Some(kind),
            RunKind::Frlg => None,
        }
    }

    /// 订阅此后发布的运行终态。
    pub(crate) fn subscribe_run_terminal(&self) -> mpsc::Receiver<RunTerminal> {
        let (sender, receiver) = mpsc::channel();
        self.runs
            .terminals
            .lock()
            .unwrap_or_else(PoisonError::into_inner)
            .push(sender);
        receiver
    }

    /// 发布一次运行终态。须在交还登记之前调用，关窗时通知线程据此等到最后一条。
    pub(crate) fn publish_run_terminal(&self, terminal: RunTerminal) {
        self.runs
            .terminals
            .lock()
            .unwrap_or_else(PoisonError::into_inner)
            .retain(|subscriber| subscriber.send(terminal.clone()).is_ok());
    }
}
