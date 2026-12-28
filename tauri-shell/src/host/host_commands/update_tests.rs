//! 启动时自动检查更新的宿主用例。查询函数都由用例注入，不访问外网。

// 复用无头定点回放的夹具，部分入口在这里用不到。
#[allow(dead_code)]
#[path = "../../../../crates/core_scenarios/tests/hunt/replay.rs"]
mod replay;

use std::sync::mpsc;

use arbiter::Clock;
use controller_port::{SwitchButton, SwitchReport};
use update_check::UpdateCheck;

use super::*;
use replay::{Replay, WAIT, corpus, full_hunt_config};

const VERSION: &str = "0.0.1";

/// 从 `root` 读取偏好，相当于启动一次程序。
fn launch(root: &std::path::Path) -> HostState {
    let host = HostState::default();
    host.install_prefs(PreferencesStore::load(root).unwrap())
        .unwrap();
    host
}

/// 主窗报告可用 `times` 次，返回其中发起检查的次数。
fn starts(host: &HostState, times: usize) -> usize {
    let mut started = 0;
    for _ in 0..times {
        host.renderer_ready(&json!({"version": VERSION}), VERSION, || started += 1)
            .unwrap();
    }
    started
}

fn newer() -> UpdateCheck {
    UpdateCheck {
        current: VERSION.into(),
        latest: Some("0.0.2".into()),
        has_update: true,
        notes: "- 甲".into(),
        site: Some(update_check::Site::GitHub),
        error: None,
    }
}

#[test]
fn startup_check_runs_once_per_launch_and_follows_the_switch_read_at_launch() {
    for (saved, expected) in [(None, 1), (Some(true), 1), (Some(false), 0)] {
        let root = tempfile::tempdir().unwrap();
        if let Some(auto_check) = saved {
            PreferencesStore::load(root.path())
                .unwrap()
                .save_update_settings(&json!({"autoCheck": auto_check}))
                .unwrap();
        }
        let host = launch(root.path());
        // 运行中改成相反的选择，只影响下一次启动。
        host.prefs()
            .save_update_settings(&json!({"autoCheck": expected == 0}))
            .unwrap();
        // 窗口重载、前端重新挂载都会再次报告可用。
        assert_eq!(starts(&host, 3), expected, "saved={saved:?}");
        assert_eq!(starts(&launch(root.path()), 3), 1 - expected);
    }
}

#[test]
fn a_host_without_saved_preferences_or_a_matching_page_never_checks() {
    // 彩条演示和测试宿主没有数据目录，不联网。
    assert_eq!(starts(&HostState::default(), 2), 0);

    let root = tempfile::tempdir().unwrap();
    let host = launch(root.path());
    for payload in [json!({}), json!({"version": "0.0.9"})] {
        let error = host
            .renderer_ready(&payload, VERSION, || panic!("版本不符时不能检查"))
            .unwrap_err();
        assert_eq!(error.code.as_deref(), Some("RENDERER_VERSION"));
    }
    // 版本不符的页面没有用掉本次启动的检查。
    assert_eq!(starts(&host, 2), 1);
}

#[test]
fn only_a_new_version_reaches_the_window_and_every_result_is_logged_quietly() {
    let none = UpdateCheck {
        latest: Some(VERSION.into()),
        has_update: false,
        notes: String::new(),
        ..newer()
    };
    let failed = |reason: &str| UpdateCheck {
        current: VERSION.into(),
        error: Some(reason.into()),
        ..Default::default()
    };
    for (result, logged) in [
        (newer(), "发现新版本 0.0.2"),
        (none, "没有新版本"),
        (failed("GitHub 无法连接"), "GitHub 无法连接"),
        (failed("GitHub 连接超时"), "GitHub 连接超时"),
    ] {
        let root = tempfile::tempdir().unwrap();
        let mut options = bdsp_core_gateway::GatewayOptions::new(root.path(), root.path());
        options.synthetic.enabled = true;
        let gateway = Arc::new(CoreGateway::new(options).unwrap());
        let host = launch(root.path());
        host.attach_gateway(gateway.clone());
        assert_eq!(starts(&host, 1), 1);
        let mut events = Vec::new();
        host.check_update_at_startup(|| result.clone(), |event| events.push(event));
        // 查不到也不重试，等下一次启动。
        assert_eq!(starts(&host, 1), 0);

        let update = |announce: bool| json!({"type": "app.updateAvailable", "result": result, "announce": announce});
        let shown = result.has_update;
        assert_eq!(events, if shown { vec![update(true)] } else { vec![] });
        // 重载后的窗口从快照恢复标记，但不再提示一次。
        let snapshot = host.snapshot_value(VERSION).unwrap();
        let replayed: Vec<_> = snapshot["events"]
            .as_array()
            .unwrap()
            .iter()
            .filter(|event| event["type"] == "app.updateAvailable")
            .collect();
        assert_eq!(
            replayed,
            if shown { vec![update(false)] } else { vec![] }
                .iter()
                .collect::<Vec<_>>()
        );
        // debug 不进实时日志，也不增加未读警告。
        let logs = gateway.request("logs.query", json!({"limit": 50})).unwrap();
        let rows: Vec<_> = logs
            .as_array()
            .unwrap()
            .iter()
            .filter(|row| row["text"].as_str().unwrap().contains("启动时检查更新"))
            .collect();
        assert_eq!(rows.len(), 1, "{logs}");
        assert_eq!(rows[0]["level"], "debug");
        assert!(rows[0]["text"].as_str().unwrap().contains(logged), "{logs}");
        gateway.shutdown_drain().unwrap();
    }
}

/// 跑两轮定点：眨眼 40 次、没有候选、发 ZL 重开。返回每段按键结束时的虚拟时刻和全部串口报告。
/// `checking` 为真时，自动检查从启动前一直挂起到任务结束。
fn hunt_reports(checking: bool) -> (Vec<(u64, usize)>, Vec<SwitchReport>) {
    let samples = corpus();
    let mut replay = Replay::new(|_, _, _| String::new(), |_| {});
    let host = Arc::new(HostState::default());
    host.attach_gateway(Arc::new(replay.core.clone()));

    // 用例失败时 `release` 随栈释放，挂起的查询随之返回，不会卡住进程。
    let (release, blocked) = mpsc::channel::<()>();
    let (entered, waiting) = mpsc::channel();
    let (emitted, events) = mpsc::channel();
    if checking {
        let host = host.clone();
        thread::spawn(move || {
            host.check_update_at_startup(
                || {
                    entered.send(()).unwrap();
                    let _ = blocked.recv();
                    newer()
                },
                |event| {
                    let _ = emitted.send(event);
                },
            );
        });
        waiting.recv_timeout(WAIT).unwrap();
    }
    // 检查进行中不占控制器。
    let output = replay.core.controller_port().output();
    assert!(!output.lease_active && !output.automation_reserved);

    let config = full_hunt_config(json!({
        "target": {"species": 483, "groups": [{"ivMin": [31, 31, 31, 31, 31, 31]}]},
        "wakeBeforeCapture": false, "seedConfigId": "config_hunt_replay.json",
        "range": 64, "maxWait": 100000, "start": "capture", "loop": {"kind": "count", "count": 2},
        "delay": {"strategy": "last", "base": 8, "nextEstimate": 8, "window": 5},
        "shinyThresholdSec": 0, "reverseWindow": 4,
        "scripts": {"seed": "seed.txt", "shiny": "shiny.txt", "escape": "escape.txt"},
    }));
    // 经宿主入口启动。检查若占住宿主锁，这里超时失败。
    let (reply, started) = mpsc::channel();
    let starter = host.clone();
    thread::spawn(move || {
        let _ = reply.send(starter.request_core(MAIN, "hunt.start", json!({"config": config})));
    });
    started
        .recv_timeout(WAIT)
        .expect("检查更新拖住了任务启动")
        .unwrap();

    let mut marks = Vec::new();
    let mut fence = replay.reports().len();
    for round in 1..=2 {
        replay.event("round.started", |e| e["summary"]["round"] == round);
        if round > 1 {
            let end = replay.release_after(fence, |r| r.buttons == [SwitchButton::Zl]);
            marks.push((replay.clock.now_ms(), end));
        }
        marks.push((replay.capture(round, &samples), replay.reports().len()));
        fence = replay.capture_fence;
    }
    replay.event("run.stopped", |_| true);
    if checking {
        assert!(events.try_recv().is_err(), "任务结束前检查应仍在进行");
        release.send(()).unwrap();
        let event = events.recv_timeout(WAIT).unwrap();
        assert_eq!(event["result"]["latest"], "0.0.2");
    }
    replay.shutdown();
    (marks, replay.reports())
}

#[test]
fn an_update_check_in_progress_does_not_change_automation_keys_or_timing() {
    let baseline = hunt_reports(false);
    assert!(
        baseline
            .1
            .iter()
            .any(|report| report.buttons == [SwitchButton::Zl])
    );
    assert_eq!(hunt_reports(true), baseline);
}
