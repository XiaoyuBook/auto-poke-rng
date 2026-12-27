//! 执行循环对入口的约定：检查先于轮询，叫停只清理一次，轮询后的叫停覆盖本次结果。

use arbiter::VirtualClock;
use ecs_runtime::{
    AdapterError, GamepadSink, LabelEvaluator, ScriptError, ScriptInput, ScriptLocation,
    ScriptProgress, ScriptStatus, compile_text,
};
use run_kit::script_loop::{HostedRuntime, ScriptClock, ScriptEnd, ScriptHost, drive_script};

#[derive(Default)]
struct Pad {
    inputs: usize,
    releases: usize,
}

impl GamepadSink for Pad {
    fn apply(&mut self, _: &ScriptInput) -> Result<(), AdapterError> {
        self.inputs += 1;
        Ok(())
    }
    fn neutral_for_pause(&mut self) -> Result<(), AdapterError> {
        Ok(())
    }
    fn release_after_run(&mut self, _: bool, _: bool) -> Result<(), AdapterError> {
        self.releases += 1;
        Ok(())
    }
}

struct NoLabels;
impl LabelEvaluator for NoLabels {
    fn evaluate(&mut self, _: &str, _: &ScriptLocation) -> Result<i32, AdapterError> {
        unreachable!("用例不含标签")
    }
}

/// 在第 `stop_at` 次回调时叫停，并记下回调顺序。
struct Host<'a> {
    clock: &'a VirtualClock,
    stop_at: usize,
    pause_at: usize,
    calls: Vec<String>,
}

impl Host<'_> {
    fn call(&mut self, name: String) -> bool {
        self.calls.push(name);
        self.calls.len() != self.stop_at
    }
}

impl ScriptHost for Host<'_> {
    const POLL_STEPS: usize = 2;

    fn before_poll(&mut self, runtime: &mut HostedRuntime<'_, '_>) -> bool {
        if self.calls.len() + 1 == self.pause_at {
            runtime.pause().unwrap();
        }
        self.call("前".into())
    }

    fn after_poll(
        &mut self,
        _: &HostedRuntime<'_, '_>,
        progress: &Result<ScriptProgress, ScriptError>,
    ) -> bool {
        self.call(match progress {
            Ok(progress) => format!("{progress:?}"),
            Err(_) => "Err".into(),
        })
    }

    fn wait(&mut self, remaining_ms: Option<u32>) -> bool {
        if let Some(ms) = remaining_ms {
            self.clock
                .advance_by(std::time::Duration::from_millis(ms.into()));
        }
        self.call(format!("等{remaining_ms:?}"))
    }
}

fn run(text: &str, stop_at: usize, pause_at: usize) -> (ScriptEnd, Vec<String>, Pad, ScriptStatus) {
    let clock = VirtualClock::default();
    let mut pad = Pad::default();
    let mut labels = NoLabels;
    let mut host = Host {
        clock: &clock,
        stop_at,
        pause_at,
        calls: Vec::new(),
    };
    let program = compile_text("循环.ecs", text).unwrap();
    let mut runtime =
        HostedRuntime::new("测试", program, ScriptClock(&clock), &mut pad, &mut labels);
    let end = drive_script(&mut runtime, &mut host);
    let status = runtime.state().status;
    drop(runtime);
    (end, host.calls, pad, status)
}

#[test]
fn every_callback_can_stop_the_script_and_cleanup_runs_once() {
    let text = "A 10\n$a = 1\nB DOWN\nB UP";
    let (end, full, pad, _) = run(text, usize::MAX, 0);
    assert!(matches!(end, ScriptEnd::Finished));
    assert_eq!(
        full,
        [
            "前",
            "Runnable",
            "前",
            "Waiting(10)",
            "等Some(10)",
            "前",
            "Runnable",
            "前",
            "Runnable",
            "前",
            "Finished"
        ]
    );
    assert_eq!((pad.inputs, pad.releases), (4, 1));
    // 属性：在任一回调叫停，此前的回调顺序不变，之后不再有回调，包括覆盖已完成的结果。
    for stop_at in 1..=full.len() {
        let (end, calls, pad, status) = run(text, stop_at, 0);
        assert!(matches!(end, ScriptEnd::Stopped(Ok(()))), "{stop_at}");
        assert_eq!(calls, full[..stop_at], "{stop_at}");
        assert_eq!(pad.releases, 1, "{stop_at}");
        assert_eq!(status, ScriptStatus::Idle, "{stop_at}");
    }
}

#[test]
fn pause_waits_without_a_deadline_and_errors_are_reported_after_cleanup() {
    let (_, calls, ..) = run("A 10", 5, 3);
    assert_eq!(calls[2..], ["前", "Paused", "等None"]);

    let text = "A DOWN\n$b = 0\n$a = 1 / $b";
    let (end, calls, pad, status) = run(text, usize::MAX, 0);
    assert!(matches!(end, ScriptEnd::Failed(_)));
    assert_eq!(calls.last().unwrap(), "Err");
    assert_eq!((pad.inputs, pad.releases), (2, 1));
    assert_eq!(status, ScriptStatus::Error);
}
