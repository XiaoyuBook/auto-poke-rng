//! 交互会话的活动采样、发布与阻塞项。

use super::*;

impl CoreGateway {
    /// 读取并广播当前活动状态。返回时，调用前已完成的状态变化都已反映在最后一次活动广播中。
    pub(crate) fn sync_activity(&self) {
        self.publish_activity(self.sample_activity());
    }

    fn sample_activity(&self) -> ActivitySample {
        self.sample_activity_with(|| (self.activity_blockers(), self.closing()))
    }

    /// 登记序号后执行 `read`，后者依次返回占用项和是否正在关窗。
    fn sample_activity_with(&self, read: impl FnOnce() -> (Vec<Value>, bool)) -> ActivitySample {
        // SPEC-LOCK：序号必须先于各项状态取得。读完再登记时，读取后被抢占的线程会拿到
        // 比释放后那次读取更大的序号，旧的忙碌仍会盖住已发布的空闲。
        let order = self.events.begin_sample(SampleKind::Activity);
        let (blockers, closing) = read();
        ActivitySample {
            order,
            blockers,
            closing,
        }
    }

    fn publish_activity(&self, sample: ActivitySample) {
        let ActivitySample {
            order,
            blockers,
            closing,
        } = sample;
        let idle = blockers.is_empty() && !closing;
        let build = || json!({"type":"app.activity", "activity":activity_wire(blockers, closing)});
        if idle {
            // SPEC-LOCK：只有预留、租约对应的阻塞项和后台作业均已清空，且未关窗时才复用。
            static IDLE: OnceLock<Value> = OnceLock::new();
            self.emit_stable(&IDLE, order, build);
        } else {
            self.emit_sampled(build(), order);
        }
    }

    pub(super) fn activity(&self) -> Value {
        activity_wire(self.activity_blockers(), self.closing())
    }

    /// 等脚本与采集会话锁都放开。两把锁依次取得、立即放开，不嵌套。调用方不得持有其中任何一把，
    /// 持有它们的一方也不得等待本次读取完成。
    ///
    /// SPEC-LOCK / R.4：收尾持会话锁先归还交互槽，再发布终态。后台扫描此时读到槽已空，若直接广播空闲，
    /// 界面会先收到空闲、后收到脚本终态或采集结果。读到槽已空之后再取一次锁，空闲因此总在终态之后。
    fn wait_interactive_results(&self) {
        self.wait_script_published();
        self.wait_capture_published();
    }

    /// 等会话锁放开，不读取内容。`T` 是脚本或采集的会话。
    ///
    /// 只借锁排在持有者之后，所以忽略中毒：某个工作线程持锁 panic 后，后台扫描和无关请求仍要继续。
    pub(crate) fn wait_session<T>(&self, session: &Mutex<T>) {
        #[cfg(test)]
        if matches!(session.try_lock(), Err(std::sync::TryLockError::WouldBlock)) {
            let hook = self.idle_blocked_hook.lock().unwrap().clone();
            if let Some(hook) = hook {
                hook();
            }
        }
        drop(session.lock().unwrap_or_else(PoisonError::into_inner));
    }

    fn activity_blockers(&self) -> Vec<Value> {
        let mut blockers = Vec::new();
        let state = self.arbiter.state();
        // 已登记的种类只决定文案。火红叶绿在界面上按脚本项显示，前端据 `kind` 与 `stage` 判断准备期（FR-34）。
        let frlg = self.frlg_busy().is_some();
        let (kind, label) = match (frlg, state == RunSlotState::Preparing) {
            (true, true) => ("script", "火红叶绿准备中"),
            (true, false) => ("script", "火红叶绿运行"),
            (false, true) => ("prepare", "自动任务准备"),
            (false, false) => ("run", "自动任务"),
        };
        let stage = match state {
            RunSlotState::Preparing => Some("preparing"),
            RunSlotState::Running => Some("running"),
            RunSlotState::Stopping => Some("saving"),
            // SPEC-LOCK: 紧急停止会先令槽位空闲，在收尾保护真正释放任务预留前仍应保持忙碌状态。
            RunSlotState::Idle => self
                .controller
                .output()
                .automation_reserved
                .then_some("saving"),
        };
        if let Some(stage) = stage {
            blockers.push(json!({"id":"automation", "kind":kind, "label":label, "stage":stage, "cancellable":stage != "saving"}));
        }
        if self.arbiter.interactive_tools().is_occupied() {
            let script = self.script_runtime_state();
            let (kind, label) = if !matches!(
                script.status,
                ecs_runtime::ScriptStatus::Idle | ecs_runtime::ScriptStatus::Error
            ) {
                ("script", "脚本运行")
            } else if self.active_capture() {
                ("capture", "手动测种或校正")
            } else if self.active_ocr() {
                ("ocr", "OCR 识别")
            } else {
                ("ocr", "当前操作")
            };
            blockers.push(json!({"id":"interactive", "kind":kind, "label":label, "stage":"running", "cancellable":true}));
        } else {
            self.wait_interactive_results();
        }
        for job in self.arbiter.background_jobs().snapshots() {
            let name = job.kind.to_ascii_lowercase();
            let (kind, label) =
                if name.contains("tid") && !name.contains("export") && !name.contains("transfer") {
                    ("tidBuild", "生成 ID 表")
                } else if name.contains("static")
                    && !name.contains("export")
                    && !name.contains("transfer")
                {
                    ("staticQuery", "生成定点候选")
                } else {
                    ("export", "导出数据")
                };
            blockers.push(json!({"id":job.job_id.to_string(), "kind":kind, "label":label, "stage":"running", "cancellable":!job.cancelled}));
        }
        blockers
    }
}

/// 一次活动状态读取的结果。`order` 在读取其余字段之前取得，用于丢弃迟到的发布。
struct ActivitySample {
    order: SampleTicket,
    blockers: Vec<Value>,
    closing: bool,
}

fn activity_wire(blockers: Vec<Value>, closing: bool) -> Value {
    json!({"busy":!blockers.is_empty(), "mode":if closing { "shuttingDown" } else { "normal" }, "blockers":blockers})
}

#[cfg(test)]
mod tests;
