//! 独立后台音频采集线程封装。
//!
//! 将采集循环、自动重连与异常隔离在独立线程内，保证任何音频故障或拔插都不影响视频与控制通道。

use crate::{
    AudioBackend, AudioBuffer, AudioClock, AudioError, AudioLevel, AudioSession, AudioStatus,
    CaptureConfig, SystemClock, WindowSnapshot,
};
use std::{
    panic::{AssertUnwindSafe, catch_unwind},
    sync::{Arc, Condvar, Mutex},
    thread::{self, JoinHandle},
    time::Duration,
};

struct StopSignal {
    stopped: Mutex<bool>,
    wake: Condvar,
}

impl StopSignal {
    fn new() -> Self {
        Self {
            stopped: Mutex::new(false),
            wake: Condvar::new(),
        }
    }

    fn is_stopped(&self) -> bool {
        *self.stopped.lock().unwrap()
    }

    fn wait_or_stop(&self, wait: Duration) -> bool {
        let guard = self.stopped.lock().unwrap();
        if *guard {
            return true;
        }
        if wait.is_zero() {
            return false;
        }
        let (guard, _) = self
            .wake
            .wait_timeout_while(guard, wait, |stopped| !*stopped)
            .unwrap();
        *guard
    }

    fn request_stop(&self) {
        let mut stopped = self.stopped.lock().unwrap();
        *stopped = true;
        self.wake.notify_all();
    }
}

/// 独立运行的后台录音采集器。析构时自动请求停止并回收工作线程。
pub struct AudioCapture {
    buffer: Arc<AudioBuffer>,
    signal: Arc<StopSignal>,
    worker: Option<JoinHandle<()>>,
}

impl AudioCapture {
    /// 使用系统默认共享时钟（与 [`video_hub`] 同源）启动后台采集。
    pub fn start(
        backend: Arc<dyn AudioBackend>,
        config: CaptureConfig,
    ) -> Result<Self, AudioError> {
        Self::start_with(backend, Arc::new(SystemClock), Arc::new(AudioBuffer::new()), config)
    }

    /// 使用自定义时钟与缓存实例启动后台采集。
    pub fn start_with(
        backend: Arc<dyn AudioBackend>,
        clock: Arc<dyn AudioClock>,
        buffer: Arc<AudioBuffer>,
        config: CaptureConfig,
    ) -> Result<Self, AudioError> {
        let mut session = AudioSession::new(backend, Arc::clone(&clock), Arc::clone(&buffer), config)?;
        let signal = Arc::new(StopSignal::new());
        let worker_signal = Arc::clone(&signal);
        let worker_buffer = Arc::clone(&buffer);
        let worker_clock = clock;

        let worker = thread::Builder::new()
            .name("audio-hub-capture".into())
            .spawn(move || {
                // 捕获后端意外 panic，避免音频采集异常拖垮进程或影响视频与手柄。
                let result = catch_unwind(AssertUnwindSafe(|| {
                    while !worker_signal.is_stopped() {
                        let hint = session.step();
                        if hint.stopped {
                            break;
                        }
                        if hint.wait_ns > 0
                            && worker_signal.wait_or_stop(Duration::from_nanos(hint.wait_ns))
                        {
                            break;
                        }
                    }
                    session.stop();
                }));
                if result.is_err() {
                    worker_buffer.record_fault(
                        worker_clock.now_ns(),
                        0,
                        "音频采集线程发生内部异常，已安全隔离",
                    );
                    worker_buffer.set_status(AudioStatus::Stopped);
                }
            })
            .map_err(|err| AudioError::Device(format!("无法创建音频采集线程：{err}")))?;

        Ok(Self {
            buffer,
            signal,
            worker: Some(worker),
        })
    }

    /// 获取只读共享音频缓存句柄，供多方并发读取窗口快照与状态。
    pub fn buffer(&self) -> Arc<AudioBuffer> {
        Arc::clone(&self.buffer)
    }

    /// 读取当前采集状态。
    pub fn status(&self) -> AudioStatus {
        self.buffer.status()
    }

    /// 读取最近一次实时音量表。
    pub fn latest_level(&self) -> Option<AudioLevel> {
        self.buffer.latest_level()
    }

    /// 读取 `[start_ns, end_ns)` 时间窗口的音频快照。
    pub fn snapshot_window(&self, start_ns: u64, end_ns: u64) -> WindowSnapshot {
        self.buffer.snapshot_window(start_ns, end_ns)
    }

    /// 请求停止采集并等待后台线程退出。重复调用无副作用。
    pub fn stop(&mut self) {
        self.signal.request_stop();
        if let Some(worker) = self.worker.take() {
            let _ = worker.join();
        }
    }
}

impl Drop for AudioCapture {
    fn drop(&mut self) {
        self.stop();
    }
}
