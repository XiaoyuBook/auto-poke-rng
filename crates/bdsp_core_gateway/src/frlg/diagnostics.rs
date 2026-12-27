//! FR-85：一轮原生任务共用采集单调时钟，在内存中限量记录，失败时独立落盘。
use super::{
    CoreGateway,
    export_script::{Control, KeyLog, Receipt},
    frame_image,
};
use base64::{Engine, engine::general_purpose::STANDARD};
use ecs_runtime::{AdapterError, GamepadSink, ScriptInput};
use serde_json::{Value, json};
use std::{
    cell::RefCell,
    collections::VecDeque,
    fs,
    io::{self, Read},
    path::{Path, PathBuf},
};
use video_hub::RawFrame;
use vision_ops::pixel::Rect;

const LIMIT: u64 = 64 * 1024 * 1024;
const PREFIX: &str = "frlg-failure-";

#[derive(Default)]
pub(super) struct Trace {
    run: PathBuf,
    plan: Value,
    pub(super) failure_png: RefCell<Option<Vec<u8>>>,
    events: RefCell<VecDeque<Value>>,
    frames: RefCell<VecDeque<(u64, u64, Vec<u8>)>>,
    rounds: RefCell<VecDeque<Value>>,
    /// 当前轮的完整按键，不受事件条数限制。
    pub(super) keys: KeyLog,
}

fn retain_latest<T>(queue: &RefCell<VecDeque<T>>, value: T, limit: usize) {
    let mut items = queue.borrow_mut();
    if items.len() == limit {
        items.pop_front();
    }
    items.push_back(value);
}

impl Trace {
    pub(super) fn new(run: PathBuf, plan: Value) -> Self {
        Self {
            keys: KeyLog::new(run.clone(), plan.clone()),
            run,
            plan,
            ..Self::default()
        }
    }

    pub(super) fn event(&self, value: Value) {
        retain_latest(&self.events, value, 2048);
    }

    pub(super) fn round(&self, value: &Value) {
        retain_latest(&self.rounds, value.clone(), 3);
        self.keys.result(value);
    }

    // 仅在已有识图采样点按秒抽取 160×90 灰度预览，避免为诊断单独解码或写盘。
    // 按行取样避免复制整张 1080p 画面。失败仅记诊断，不参与控制决策。
    pub(super) fn frame(&self, frame: &RawFrame) {
        let ms = frame.captured_at_ms;
        if self
            .frames
            .borrow()
            .back()
            .is_some_and(|(last, _, _)| ms.saturating_sub(*last) < 1000)
        {
            return;
        }
        let sample = || -> Result<Vec<u8>, String> {
            let view = frame_image(frame).map_err(|e| e.to_string())?;
            let mut gray = Vec::with_capacity(160 * 90);
            for y in (6..1080).step_by(12) {
                let row = view
                    .crop_gray(Rect {
                        x: 0,
                        y,
                        width: 1920,
                        height: 2,
                    })
                    .map_err(|e| e.to_string())?;
                gray.extend(row.bytes()[..1920].iter().skip(6).step_by(12));
            }
            Ok(gray)
        };
        match sample() {
            Ok(gray) => retain_latest(&self.frames, (ms, frame.frame_seq, gray), 120),
            Err(error) => self.event(json!({"ms":ms, "previewError":error})),
        }
    }

    // FR-85：文件独立于最近三次工程。导出只接受程序生成的普通文件，不接受调用方路径。
    pub(super) fn save(&self, root: &Path, error: &str, ms: u64) -> io::Result<()> {
        let samples: Vec<_> = self
            .frames
            .borrow()
            .iter()
            .map(|(time, seq, gray)| json!({"ms": time, "seq":seq, "gray8":STANDARD.encode(gray)}))
            .collect();
        let report = json!({
            "version":2, "failure":error, "failedMs":ms,
            "run":self.run.file_name().and_then(|name| name.to_str()), "plan":self.plan,
            "failurePng":self.failure_png.borrow().as_deref().map(|bytes| STANDARD.encode(bytes)),
            "events":self.events.borrow().iter().collect::<Vec<_>>(),
            "frames":samples, "width":160, "height":90,
            "rounds":self.rounds.borrow().iter().collect::<Vec<_>>(),
            "replay":self.keys.replay(self.run.file_name().and_then(|name| name.to_str()).unwrap_or_default()),
        });
        let bytes = serde_json::to_vec(&report)?;
        if bytes.len() as u64 > LIMIT {
            return Err(io::Error::other("本次诊断数据超过容量上限"));
        }
        let dir = root.join("failures");
        fs::create_dir_all(&dir)?;
        let files = reports(&dir)?;
        // 系统时钟回拨时也按实际写入顺序保留最新结果。
        let stamp = match files.last() {
            Some((latest, _, _)) => crate::wall_ms().max(
                latest
                    .checked_add(1)
                    .ok_or_else(|| io::Error::other("诊断编号超出范围"))?,
            ),
            None => crate::wall_ms(),
        };
        ecs_assets::atomic_write_bytes(dir.join(format!("{PREFIX}{stamp}.json")), &bytes)?;
        let mut total = bytes.len() as u64;
        for (_, file, size) in files.into_iter().rev() {
            total = total.saturating_add(size);
            if total > LIMIT {
                fs::remove_file(file)?;
            }
        }
        Ok(())
    }
}

// 仅管理本模块创建的数字编号报告，忽略用户的其他文件及链接。
fn reports(dir: &Path) -> io::Result<Vec<(u64, PathBuf, u64)>> {
    if ecs_assets::is_link(&fs::symlink_metadata(dir)?) {
        return Err(io::Error::other("诊断目录不能是链接"));
    }
    let mut files = Vec::new();
    for item in fs::read_dir(dir)? {
        let entry = item?;
        let name = entry.file_name();
        let Some(stamp) = name
            .to_str()
            .and_then(|n| n.strip_prefix(PREFIX))
            .and_then(|n| n.strip_suffix(".json"))
            .and_then(|n| n.parse::<u64>().ok())
        else {
            continue;
        };
        let meta = fs::symlink_metadata(entry.path())?;
        if meta.is_file() && !ecs_assets::is_link(&meta) {
            files.push((stamp, entry.path(), meta.len()));
        }
    }
    files.sort_unstable();
    Ok(files)
}

pub(super) fn export(root: &Path, logs: &Path) -> Result<String, String> {
    let dir = root.join("failures");
    let missing = "暂无原生校准失败记录";
    let files = reports(&dir).map_err(|e| {
        if e.kind() == io::ErrorKind::NotFound {
            missing.into()
        } else {
            e.to_string()
        }
    })?;
    let (stamp, path, size) = files.last().ok_or(missing)?;
    if *size > LIMIT {
        return Err("诊断文件过大".into());
    }
    let file = format!("{PREFIX}{stamp}.json");
    fs::create_dir_all(logs).map_err(|e| e.to_string())?;
    if ecs_assets::is_link(&fs::symlink_metadata(logs).map_err(|e| e.to_string())?) {
        return Err("日志目录不能是链接".into());
    }
    // 读取期间文件可能变化，导出与入库采用相同的空间上限。
    let mut bytes = Vec::new();
    fs::File::open(path)
        .and_then(|f| f.take(LIMIT + 1).read_to_end(&mut bytes))
        .map_err(|e| e.to_string())?;
    if bytes.len() as u64 != *size {
        return Err("诊断文件已变化，请重新导出".into());
    }
    ecs_assets::atomic_write_bytes(logs.join(&file), &bytes).map_err(|e| e.to_string())?;
    Ok(file)
}

// 控制器的同步回执代表串口写完。失败时仅记录提交和错误，不能伪造写入时间。
pub(super) struct TracedPad<'a> {
    pub gateway: &'a CoreGateway,
    pub sink: &'a mut dyn GamepadSink,
    pub trace: &'a Trace,
}

impl TracedPad<'_> {
    fn record(
        &self,
        submitted: u64,
        input: Option<&ScriptInput>,
        result: &Result<(), AdapterError>,
    ) {
        let receipt = self.gateway.clock.now_ms();
        let at = Receipt {
            ms: submitted,
            written_ms: result.is_ok().then_some(receipt),
            error: result.as_ref().err().map(|e| e.message.clone()),
        };
        self.trace.event(
            json!({"ms":at.ms, "writtenMs":at.written_ms, "error":at.error,
            "input":input.map_or_else(|| json!("归中"), |i| json!(Control::from(i)))}),
        );
        self.trace.keys.record(at, input);
    }
}

impl GamepadSink for TracedPad<'_> {
    fn apply(&mut self, input: &ScriptInput) -> Result<(), AdapterError> {
        let start = self.gateway.clock.now_ms();
        let result = self.sink.apply(input);
        self.record(start, Some(input), &result);
        result
    }

    fn neutral_for_pause(&mut self) -> Result<(), AdapterError> {
        let start = self.gateway.clock.now_ms();
        let result = self.sink.neutral_for_pause();
        self.record(start, None, &result);
        result
    }
}

#[test]
fn fr85_bounded_failure_replay_survives_successful_runs() {
    let root = tempfile::tempdir().unwrap();
    let dir = root.path().join("failures");
    let logs = root.path().join("logs");
    assert!(export(root.path(), &logs).is_err());
    fs::create_dir_all(&dir).unwrap();
    let other = dir.join("personal.json");
    fs::write(&other, "keep").unwrap();
    fs::File::create(dir.join("frlg-failure-1.json"))
        .unwrap()
        .set_len(LIMIT)
        .unwrap();
    let mut trace = Trace::default();
    let mut frame = RawFrame {
        source_id: "灰度采样".into(),
        frame_seq: 1,
        frame_id: 1,
        video_generation: 1,
        captured_at_ms: 10,
        width: 1920,
        height: 1080,
        pixel_format: video_hub::PixelFormat::Gray8,
        planes: vec![video_hub::PlaneLayout {
            offset: 0,
            stride: 1920,
        }],
        bytes: std::sync::Arc::new(vec![81; 1920 * 1080]),
    };
    for ms in [10, 11, 1009, 1010, 1900, 2010] {
        frame.captured_at_ms = ms;
        frame.frame_seq += 1;
        trace.frame(&frame);
    }
    for n in 1..=2100 {
        trace.event(json!({"ms":n}));
        trace.round(&json!(n));
    }
    for n in 0..4 {
        let run = super::create_run_dir(&root.path().join("native-runs")).unwrap();
        trace.run = run.clone();
        trace.save(root.path(), "反查无解", 2100 + n).unwrap();
        super::prune_runs(&root.path().join("native-runs"), 3, &run);
    }
    for _ in 0..4 {
        let run = super::create_run_dir(&root.path().join("native-runs")).unwrap();
        super::prune_runs(&root.path().join("native-runs"), 3, &run);
    }
    assert_eq!(reports(&dir).unwrap().len(), 4);
    assert_eq!(fs::read(&other).unwrap(), b"keep");
    let name = export(root.path(), &logs).unwrap();
    let value: Value = serde_json::from_slice(&fs::read(logs.join(name)).unwrap()).unwrap();
    assert_eq!(value["rounds"], json!([2098, 2099, 2100]));
    assert_eq!(value["events"][0]["ms"], 53);
    assert_eq!(value["failedMs"], 2103);
    let frames = value["frames"].as_array().unwrap();
    assert_eq!(frames.len(), 3);
    for (sample, ms) in frames.iter().zip([10, 1010, 2010]) {
        assert_eq!(sample["ms"], ms);
        assert_eq!(
            STANDARD.decode(sample["gray8"].as_str().unwrap()).unwrap(),
            vec![81; 160 * 90]
        );
    }
}
