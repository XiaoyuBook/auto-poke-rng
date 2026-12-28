//! 跨生产模块的无头回放测试入口。

#![forbid(unsafe_code)]

use std::{
    sync::{
        Arc,
        atomic::{AtomicBool, AtomicUsize, Ordering},
    },
    thread::{self, JoinHandle},
    time::Duration,
};

use bdsp_core_gateway::{CoreGateway, next_manual_edge};
use controller_port::{
    ControllerError, ManualChannel, ManualChannelState, ManualInputChange, ManualInputEdge,
    SwitchButton,
};
use serde_json::json;

/// 点界面上的停止按钮：按此刻的运行编号提交 `task.stop`。没有运行时不做任何事。
pub fn press_stop(core: &CoreGateway) {
    if let Some(run) = core.stoppable_run() {
        core.request("task.stop", json!({"runId": run.to_string()}))
            .expect("停止命令应被受理");
    }
}

/// SPEC-LOCK：自动流程运行期间的只看浮窗。按桌面宿主开关浮窗时的次序调用网关与手动通道，
/// 不含窗口和键盘钩子，因此各平台都能核对它对串口的影响。
pub struct ViewPad {
    core: CoreGateway,
    manual: ManualChannel,
    generation: u64,
}

impl ViewPad {
    pub fn new(core: &CoreGateway) -> Self {
        Self {
            core: core.clone(),
            manual: core.controller_port().manual_channel(),
            generation: 0,
        }
    }

    /// 装上钩子、登记窗口，再以待机显示。
    pub fn open(&mut self) {
        self.generation += 1;
        self.manual.set_state(ManualChannelState::Standby).unwrap();
        self.core.gamepad_opening(self.generation);
        self.core.gamepad_opened(self.generation);
    }

    /// 玩家点浮窗恢复控制、按映射键、点页面上的手柄，均须被拦截。
    pub fn assert_locked(&self) {
        for state in [ManualChannelState::Enabled; 2] {
            assert_eq!(self.manual.set_state(state), Err(ControllerError::Busy));
        }
        for pressed in [true, false] {
            assert!(!self.submit(pressed), "只看浮窗的映射键进入了串口队列");
        }
        let page = json!({"key": "A", "pressed": true});
        assert!(self.core.request("controller.key", page).is_err());
        assert!(self.core.request("controller.release", json!({})).is_ok());
    }

    fn submit(&self, pressed: bool) -> bool {
        let generation = self.core.controller_port().output().connection_generation;
        self.manual
            .submit_keyboard_with_age(
                ManualInputEdge {
                    connection_generation: generation,
                    edge_seq: next_manual_edge(),
                    observed_at_ms: 0,
                    change: ManualInputChange::Button {
                        button: SwitchButton::Y,
                        pressed,
                    },
                },
                Duration::ZERO,
            )
            .is_ok_and(|queued| queued)
    }

    /// `Esc`、中键和菜单共用的关窗。
    pub fn close(&mut self) {
        self.manual.set_state(ManualChannelState::Closed).unwrap();
        self.core.gamepad_closed(self.generation);
    }

    /// 在另一条线程上不停地开关浮窗，直到返回值被丢弃。用于核对任意交错都不影响流程的按键。
    pub fn churn(mut self) -> PadChurn {
        let stop = Arc::new(AtomicBool::new(false));
        let cycles = Arc::new(AtomicUsize::new(0));
        let (ended, count) = (stop.clone(), cycles.clone());
        let port = self.core.controller_port();
        let thread = thread::spawn(move || {
            // 占用结束后的关窗按待机处理，会照常归中，不属于这里要核对的范围。
            while !ended.load(Ordering::Acquire) {
                if !port.output().automation_reserved {
                    thread::yield_now();
                    continue;
                }
                self.open();
                assert!(!self.submit(true) && !self.submit(false));
                self.close();
                count.fetch_add(1, Ordering::AcqRel);
                thread::park_timeout(Duration::from_micros(200));
            }
        });
        PadChurn {
            stop,
            cycles,
            thread: Some(thread),
        }
    }
}

/// 持续开关中的只看浮窗，见 [`ViewPad::churn`]。
pub struct PadChurn {
    stop: Arc<AtomicBool>,
    cycles: Arc<AtomicUsize>,
    thread: Option<JoinHandle<()>>,
}

impl PadChurn {
    /// 停止开关并返回完成的次数。线程内的断言失败在这里报出。
    pub fn finish(mut self) -> usize {
        self.stop.store(true, Ordering::Release);
        let result = self.thread.take().expect("只结束一次").join();
        if let Err(panic) = result {
            std::panic::resume_unwind(panic);
        }
        self.cycles.load(Ordering::Acquire)
    }
}

impl Drop for PadChurn {
    fn drop(&mut self) {
        self.stop.store(true, Ordering::Release);
        if let Some(thread) = self.thread.take() {
            let _ = thread.join();
        }
    }
}
