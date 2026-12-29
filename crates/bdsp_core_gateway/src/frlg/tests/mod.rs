use super::*;
mod lifecycle;
mod records;
mod replay;
use crate::GatewayOptions;
use std::time::Duration;
mod admission;
mod calibration;
mod faults;
mod interop;
mod saves;

/// 带虚拟伊机控（及可选视频）的网关，用来测试火红叶绿原生流程与设备保护。
struct Rig {
    dir: PathBuf,
    gateway: CoreGateway,
}

impl Rig {
    /// `video`：`None` 不连视频；`Some(None)` 连 1080p 合成画面；`Some(Some((w, h)))` 连该尺寸的回放画面。
    fn new(name: &str, video: Option<Option<(u32, u32)>>) -> Self {
        Self::with(name, video, |_| {})
    }

    /// 同 [`Rig::new`]，`configure` 可再注入时钟或 OCR。
    fn with(
        name: &str,
        video: Option<Option<(u32, u32)>>,
        configure: impl FnOnce(&mut GatewayOptions),
    ) -> Self {
        let mut bytes = [0; 8];
        getrandom::fill(&mut bytes).unwrap();
        let dir = std::env::temp_dir().join(format!(
            "frlg-rig-{name}-{:016X}",
            u64::from_ne_bytes(bytes)
        ));
        fs::create_dir_all(dir.join("scripts")).unwrap();
        let mut options = GatewayOptions::new(&dir, dir.join("scripts"));
        options.synthetic.enabled = true;
        if let Some(Some((width, height))) = video {
            fs::write(
                dir.join("frame.raw"),
                vec![0u8; (width * height * 4) as usize],
            )
            .unwrap();
            let manifest = json!({"fps": 30, "frames": [{"path": "frame.raw", "raw": {
                "width": width, "height": height, "pixelFormat": "bgra8",
                "planes": [{"offset": 0, "stride": width * 4}]}}]});
            fs::write(dir.join("replay.json"), manifest.to_string()).unwrap();
            options.synthetic.replay_manifest = Some(dir.join("replay.json"));
        }
        configure(&mut options);
        let gateway = CoreGateway::new(options).unwrap();
        gateway
            .request(
                "devices.connectEasyCon",
                json!({"port": crate::VIRTUAL_EASYCON_PORT}),
            )
            .unwrap();
        if video.is_some() {
            gateway
                .request(
                    "devices.connectVideo",
                    json!({"api": "auto", "device": crate::SYNTHETIC_VIDEO_ID}),
                )
                .unwrap();
            let deadline = std::time::Instant::now() + Duration::from_secs(10);
            while gateway
                .frames
                .latest_meta(gateway.frames.generation())
                .is_err()
            {
                assert!(std::time::Instant::now() < deadline, "视频没有画面");
                std::thread::sleep(Duration::from_millis(10));
            }
        }
        Self { dir, gateway }
    }

    fn native_cmd(&self) -> Value {
        json!({
            "request": {
                "game": "fr_nx2", "sid": 38448, "method": "All Wild Methods",
                "category": "Grass", "location": "Cerulean Cave 1F", "pokemon": "Golbat",
                "minAdvances": 3000, "directMode": true, "directSeed": "7422",
                "directAdvances": 25296,
            },
            "options": {},
        })
    }

    fn start_native(&self, init: init::Initialization) -> Result<(), GatewayError> {
        let ticket = self.gateway.admit_checked()?;
        self.gateway.start_calibration(
            native::blocked_launch(&self.dir),
            FrlgRunHooks {
                initialization: init,
            },
            ticket,
        )
    }

    /// 等工作线程收尾完毕，返回最终运行态（正常结束为 idle，出错为 error）。
    /// FR-55：在同一把会话锁下判断空闲并读取快照，避免返回陈旧的 `running`。
    fn wait_idle(&self) -> Value {
        let deadline = std::time::Instant::now() + Duration::from_secs(20);
        loop {
            if let Some(state) = self.gateway.script_state_if_idle() {
                return state;
            }
            assert!(
                std::time::Instant::now() < deadline,
                "脚本没有结束：{}",
                self.gateway.script_snapshot_event()["state"]
            );
            std::thread::sleep(Duration::from_millis(5));
        }
    }

    /// 按时间顺序的串口报告与脚本输出、火红叶绿告警。
    fn trail(&self) -> Vec<String> {
        let logs = self
            .gateway
            .request(
                "logs.query",
                json!({"sources": ["easycon", "script", "frlg"], "limit": 2000}),
            )
            .unwrap();
        let mut rows: Vec<(u64, String)> = logs
            .as_array()
            .unwrap()
            .iter()
            .map(|row| {
                (
                    row["id"].as_u64().unwrap(),
                    row["text"].as_str().unwrap_or_default().to_owned(),
                )
            })
            .collect();
        rows.sort_unstable();
        rows.into_iter().map(|(_, text)| text).collect()
    }

    /// 非归中的串口报告数，即实际写出的按键。
    fn presses(&self) -> usize {
        self.trail()
            .iter()
            .filter(|row| row.starts_with("VIRTUAL-EASYCON:") && !row.ends_with(NEUTRAL))
            .count()
    }
}

impl Drop for Rig {
    fn drop(&mut self) {
        let _ = self.gateway.shutdown_drain();
        let _ = fs::remove_dir_all(&self.dir);
    }
}

const NEUTRAL: &str = "00 00 01 08 04 02 01 80";

// 同一代先发 720p 再恢复，检查跨过两帧的准备和识别也能留住首次异常。
fn publish_screen(gateway: &CoreGateway, seq: u64, width: u32, height: u32) {
    gateway
        .frames
        .publish(Arc::new(video_hub::RawFrame {
            source_id: "初始化回放".into(),
            frame_id: seq,
            frame_seq: seq,
            video_generation: gateway.frames.generation(),
            captured_at_ms: gateway.clock.now_ms() + 1,
            width,
            height,
            pixel_format: video_hub::PixelFormat::Gray8,
            planes: vec![video_hub::PlaneLayout {
                offset: 0,
                stride: width as usize,
            }],
            bytes: Arc::new(vec![seq as u8; (width * height) as usize]),
        }))
        .unwrap();
}

struct StepClock(std::sync::atomic::AtomicU64);

impl arbiter::Clock for StepClock {
    fn now_ms(&self) -> u64 {
        self.0.load(Ordering::Acquire)
    }
}

/// 游戏画面与「HOME 正在游玩」画面。各用例共用同一份 1080p 像素，避免重复放大占满测试机。
static PICTURES: std::sync::LazyLock<[Arc<Vec<u8>>; 2]> = std::sync::LazyLock::new(|| {
    [init::game_picture(), init::playing_picture()].map(|gray| Arc::new(init::enlarge(&gray)))
});

/// 一次关卡复核时的进度：运行编号，以及当前是否有键按住。
struct Moment {
    run: u64,
    held: bool,
}

/// 连着真实合成采集卡与虚拟伊机控，画面内容由测试决定的运行现场。
struct Stage {
    rig: Rig,
    clock: Arc<StepClock>,
    keys: Arc<Mutex<Vec<controller_port::SwitchButton>>>,
}

impl Stage {
    fn new(name: &str) -> Self {
        let clock = Arc::new(StepClock(1000.into()));
        let host_clock = clock.clone();
        let rig = Rig::with(name, Some(None), move |options| {
            options.clock = Some(host_clock);
        });
        Self {
            rig,
            clock,
            keys: Arc::default(),
        }
    }

    /// 首键之前显示游戏画面，按下首键后显示「HOME 正在游玩」。每次关卡复核推进 4 ms 并发布一帧新画面，
    /// 再调用 `on_check`：触发点由流程自身的进度决定，不与另一线程抢时机（R.4）。因此首键之后只要漏掉一处保护，流程就会继续按下关闭游戏的 X。
    fn play(&self, mut on_check: impl FnMut(&CoreGateway, &Moment) + Send + 'static) {
        let gateway = self.rig.gateway.clone();
        let clock = self.clock.clone();
        let keys = self.keys.clone();
        keys.lock().unwrap().clear();
        let [game, playing] = PICTURES.clone();
        let generation = gateway.frames.generation();
        // 帧序号远超采集卡自己的帧，之后只有这里发布的画面有效，设备连接仍是真的。
        let mut seq = gateway.frames.latest_meta(generation).unwrap().frame_seq + 1_000_000;
        let mut held = false;
        let mut advance = move |run: u64| {
            let report = gateway.controller.output().report;
            let down = report != controller_port::SwitchReport::NEUTRAL;
            let mut keys = keys.lock().unwrap();
            if down && !held {
                keys.extend(report.buttons);
            }
            held = down;
            seq += 1;
            let now = clock.0.fetch_add(4, Ordering::AcqRel) + 4;
            let picture = if keys.is_empty() { &game } else { &playing };
            // 注入断流或改尺寸后本代不再接收，发布失败即故障已经生效。
            let _ = gateway.frames.publish(Arc::new(video_hub::RawFrame {
                source_id: "可控画面".into(),
                frame_id: seq,
                frame_seq: seq,
                video_generation: generation,
                captured_at_ms: now,
                width: 1920,
                height: 1080,
                pixel_format: video_hub::PixelFormat::Gray8,
                planes: vec![video_hub::PlaneLayout {
                    offset: 0,
                    stride: 1920,
                }],
                bytes: picture.clone(),
            }));
            drop(keys);
            if run != 0 {
                on_check(&gateway, &Moment { run, held });
            }
        };
        advance(0);
        *self.rig.gateway.frlg.check_probe.lock().unwrap() = Some(Box::new(advance));
    }

    /// 首次按住按键时注入一次故障。返回的标志确认故障确实在按住期间触发。
    fn play_with_fault_while_held(&self, fault: &'static str) -> Arc<AtomicBool> {
        let fired = Arc::new(AtomicBool::new(false));
        let mark = fired.clone();
        self.play(move |gateway, moment| {
            if moment.held && !mark.swap(true, Ordering::AcqRel) {
                inject(gateway, fault);
            }
        });
        fired
    }

    fn start(&self) {
        self.rig
            .start_native(init::playing_fixture(&self.rig.dir))
            .unwrap();
    }

    /// 已按下的键，按先后排列。
    fn keys(&self) -> Vec<controller_port::SwitchButton> {
        self.keys.lock().unwrap().clone()
    }

    /// 恰好写出一次 HOME，紧接着归中，此后只有归中。
    fn assert_only_home(&self, context: &str) {
        assert_eq!(
            self.keys(),
            [controller_port::SwitchButton::Home],
            "{context}"
        );
        let trail = self.rig.trail();
        assert_eq!(self.rig.presses(), 1, "{context}: {trail:?}");
        let last = trail
            .iter()
            .rev()
            .find(|row| row.starts_with("VIRTUAL-EASYCON:"))
            .unwrap();
        assert!(last.ends_with(NEUTRAL), "{context}: {trail:?}");
    }
}

impl Drop for Stage {
    fn drop(&mut self) {
        // 探针持有网关，先解除再排空，避免循环引用。
        // 探针内断言失败会让锁中毒，这里仍要解除，不能在展开时再次 panic 中止整个测试进程。
        *self
            .rig
            .gateway
            .frlg
            .check_probe
            .lock()
            .unwrap_or_else(std::sync::PoisonError::into_inner) = None;
    }
}

const RESIZE: &str = "同代短暂改尺寸";
const VIDEO_FAULTS: [(&str, &str); 3] = [
    ("devices.disconnectVideo", "视频已断开或换源"),
    ("devices.reconnectVideo", "视频已断开或换源"),
    (RESIZE, "1280×720"),
];

/// 在调用线程上执行一次玩家操作或设备故障。
fn inject(gateway: &CoreGateway, fault: &str) {
    let payload = match fault {
        RESIZE => {
            let meta = gateway.frames.latest_meta(gateway.frames.generation());
            let seq = meta.unwrap().frame_seq + 1000;
            publish_screen(gateway, seq, 1280, 720);
            return publish_screen(gateway, seq + 1, 1920, 1080);
        }
        "devices.reconnectVideo" => {
            json!({"api": "auto", "device": crate::SYNTHETIC_VIDEO_ID})
        }
        "devices.reconnectEasyCon" => json!({"port": crate::VIRTUAL_EASYCON_PORT}),
        // 前端按 `runId` 停止此刻这一次运行。
        "task.stop" => json!({"runId": gateway.stoppable_run().unwrap().to_string()}),
        _ => json!({}),
    };
    gateway.request(fault, payload).unwrap();
}

/// 本流程的测试入口。`admit_checked` 相当于瞬间完成的 `frlg.run` 准备阶段（FR-16、FR-27），
/// `press_stop` 就是火叶页的停止按钮（FR-16）。
impl CoreGateway {
    fn admit_checked(&self) -> Result<run::PreparingRun<'_>, GatewayError> {
        let run = self.admit_frlg()?;
        run.check()?;
        Ok(run)
    }

    fn start_calibration(
        &self,
        job: native::Calibration,
        hooks: FrlgRunHooks,
        run: run::PreparingRun<'_>,
    ) -> Result<(), GatewayError> {
        run.start(job, hooks)
    }

    fn press_stop(&self) {
        self.request("scripts.stop", json!({})).unwrap();
    }
}

/// 串口写出的全部报告（含归中），用来确认被拒绝的交接没有碰串口。
fn serial_writes(rig: &Rig) -> usize {
    rig.trail()
        .iter()
        .filter(|row| row.starts_with("VIRTUAL-EASYCON:"))
        .count()
}
