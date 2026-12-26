//! 确定性的音频采集与自动重连状态机。
//!
//! 全部时间判断均通过注入的 [`AudioClock`] 进行，不内部睡眠，便于使用可控时钟和模拟设备做完整行为验证。

use crate::{
    AudioBackend, AudioBuffer, AudioClock, AudioError, AudioFormat, AudioStatus, AudioStream,
    ReadPoll,
};
use std::sync::Arc;

/// 采集已连接且无包可读时的默认轮询间隔（5 ms，单位纳秒）。
pub const DEFAULT_POLL_INTERVAL_NS: u64 = 5_000_000;

/// 连接后无新数据触发主动断流重连的默认阈值（3 秒，单位纳秒）。
pub const DEFAULT_STALL_TIMEOUT_NS: u64 = 3_000_000_000;

/// 断开或读取失败后的初始重连退避（200 ms，单位纳秒）。
pub const DEFAULT_RECONNECT_INITIAL_NS: u64 = 200_000_000;

/// 自动重连指数退避上限（2 秒，单位纳秒）。
pub const DEFAULT_RECONNECT_MAX_NS: u64 = 2_000_000_000;

/// 单次 `step()` 最多排空的包数，防止高负载下长时间独占循环而延迟响应停止请求。
const MAX_PACKETS_PER_STEP: usize = 64;

/// 采集会话配置。
#[derive(Clone, Debug, Eq, PartialEq)]
pub struct CaptureConfig {
    /// 使用者选定的录音设备标识（不能为空）。
    pub device_id: String,
    /// 空读后的建议等待间隔（纳秒）。
    pub poll_interval_ns: u64,
    /// 连续无新数据多久后判定断流并自动重连（纳秒）。
    pub stall_timeout_ns: u64,
    /// 首次重连退避时长（纳秒）。
    pub reconnect_initial_ns: u64,
    /// 指数退避上限（纳秒）。
    pub reconnect_max_ns: u64,
}

impl CaptureConfig {
    /// 为指定录音设备构造默认配置。
    pub fn new(device_id: impl Into<String>) -> Self {
        Self {
            device_id: device_id.into(),
            poll_interval_ns: DEFAULT_POLL_INTERVAL_NS,
            stall_timeout_ns: DEFAULT_STALL_TIMEOUT_NS,
            reconnect_initial_ns: DEFAULT_RECONNECT_INITIAL_NS,
            reconnect_max_ns: DEFAULT_RECONNECT_MAX_NS,
        }
    }

    fn validate(&self) -> Result<(), AudioError> {
        if self.device_id.trim().is_empty() {
            return Err(AudioError::InvalidArgument("请选择录音输入设备".into()));
        }
        if self.stall_timeout_ns == 0 {
            return Err(AudioError::InvalidArgument("断流超时必须大于 0".into()));
        }
        Ok(())
    }
}

/// 单次推进状态机后的等待建议。
#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub struct StepHint {
    /// 建议外层驱动下次调用 `step()` 前等待的纳秒数。
    pub wait_ns: u64,
    /// 会话是否已主动停止。
    pub stopped: bool,
}

/// 可控时钟驱动的音频采集与自动重连状态机。
pub struct AudioSession {
    backend: Arc<dyn AudioBackend>,
    clock: Arc<dyn AudioClock>,
    buffer: Arc<AudioBuffer>,
    config: CaptureConfig,
    active_stream: Option<Box<dyn AudioStream>>,
    active_format: Option<AudioFormat>,
    active_device_name: String,
    session_id: u64,
    last_data_ns: u64,
    reconnect_attempt: u32,
    next_retry_at_ns: u64,
    stopped: bool,
}

impl AudioSession {
    /// 初始化采集会话并进入 `Connecting` 状态，尚未打开底层设备。
    pub fn new(
        backend: Arc<dyn AudioBackend>,
        clock: Arc<dyn AudioClock>,
        buffer: Arc<AudioBuffer>,
        config: CaptureConfig,
    ) -> Result<Self, AudioError> {
        config.validate()?;
        let now = clock.now_ns();
        buffer.set_status(AudioStatus::Connecting {
            device_id: config.device_id.clone(),
        });
        Ok(Self {
            backend,
            clock,
            buffer,
            config,
            active_stream: None,
            active_format: None,
            active_device_name: String::new(),
            session_id: 0,
            last_data_ns: now,
            reconnect_attempt: 0,
            next_retry_at_ns: now,
            stopped: false,
        })
    }

    /// 推进一次采集或重连步骤，返回建议等待时长。
    ///
    /// - 未连接且到达重试时间时尝试打开设备；成功则递增 `session_id` 并进入 `Connected`。
    /// - 已连接时排空就绪音频块写入缓存；遇设备拔出、读取失败或断流超时时立即释放旧流并安排自动重连。
    pub fn step(&mut self) -> StepHint {
        if self.stopped {
            return StepHint {
                wait_ns: 0,
                stopped: true,
            };
        }

        let now = self.clock.now_ns();

        if self.active_stream.is_none() {
            if now < self.next_retry_at_ns {
                return StepHint {
                    wait_ns: self.next_retry_at_ns - now,
                    stopped: false,
                };
            }
            self.try_connect();
            if self.active_stream.is_none() {
                let wait = self.next_retry_at_ns.saturating_sub(self.clock.now_ns());
                return StepHint {
                    wait_ns: wait,
                    stopped: false,
                };
            }
        }

        self.drain_active_stream()
    }

    /// 主动停止采集并立即释放底层音频流。
    pub fn stop(&mut self) {
        if self.stopped {
            return;
        }
        self.stopped = true;
        self.active_stream = None;
        self.active_format = None;
        self.buffer.set_status(AudioStatus::Stopped);
    }

    /// 返回当前已建立过的最新会话代数（尚未连接成功过为 0）。
    pub fn session_id(&self) -> u64 {
        self.session_id
    }

    /// 返回共享音频缓存引用。
    pub fn buffer(&self) -> &Arc<AudioBuffer> {
        &self.buffer
    }

    fn try_connect(&mut self) {
        let open_result = self.backend.open_stream(&self.config.device_id, &*self.clock);
        // 打开设备本身可能耗时数秒（例如驱动唤醒或热插拔枚举），成功后的断流计时与失败后的
        // 重连退避均必须以 `open_stream` 返回时刻为起点，避免首读 `Empty` 立刻误判断流或吞掉退避。
        let finished_at = self.clock.now_ns();
        match open_result {
            Ok(stream) => {
                let format = stream.format();
                if let Err(err) = format.validate() {
                    self.schedule_reconnect(finished_at, err.to_string());
                    return;
                }
                let device_name = stream.device_name().to_string();
                self.session_id += 1;
                self.last_data_ns = finished_at;
                self.reconnect_attempt = 0;
                self.active_format = Some(format);
                self.active_device_name = device_name.clone();
                self.active_stream = Some(stream);
                self.buffer.set_status(AudioStatus::Connected {
                    device_id: self.config.device_id.clone(),
                    device_name,
                    session_id: self.session_id,
                    format,
                });
            }
            Err(err) => {
                self.schedule_reconnect(finished_at, err.to_string());
            }
        }
    }

    fn drain_active_stream(&mut self) -> StepHint {
        for _ in 0..MAX_PACKETS_PER_STEP {
            let poll = {
                let stream = self.active_stream.as_mut().unwrap();
                stream.read_packet(&*self.clock)
            };
            let now = self.clock.now_ns();
            match poll {
                Ok(ReadPoll::Packet(raw)) => {
                    let pkt_format = AudioFormat {
                        sample_rate: raw.sample_rate,
                        channels: raw.channels,
                    };
                    match self.buffer.publish(self.session_id, raw, now) {
                        Ok(_) => {
                            self.last_data_ns = now;
                            // 若底层流在会话内发生格式变化，同步更新状态快照，避免界面停留在陈旧格式。
                            if self.active_format != Some(pkt_format) {
                                self.active_format = Some(pkt_format);
                                self.buffer.set_status(AudioStatus::Connected {
                                    device_id: self.config.device_id.clone(),
                                    device_name: self.active_device_name.clone(),
                                    session_id: self.session_id,
                                    format: pkt_format,
                                });
                            }
                        }
                        Err(err) => {
                            // 块参数非法意味着驱动输出异常，关闭当前流并触发重连。
                            self.disconnect_and_reconnect(now, err.to_string());
                            return StepHint {
                                wait_ns: self.next_retry_at_ns.saturating_sub(now),
                                stopped: false,
                            };
                        }
                    }
                }
                Ok(ReadPoll::Empty) => {
                    if now.saturating_sub(self.last_data_ns) >= self.config.stall_timeout_ns {
                        self.disconnect_and_reconnect(now, "音频输入超时无新数据，正在自动重连".into());
                        return StepHint {
                            wait_ns: self.next_retry_at_ns.saturating_sub(now),
                            stopped: false,
                        };
                    }
                    return StepHint {
                        wait_ns: self.config.poll_interval_ns,
                        stopped: false,
                    };
                }
                Err(err) => {
                    self.disconnect_and_reconnect(now, err.to_string());
                    return StepHint {
                        wait_ns: self.next_retry_at_ns.saturating_sub(now),
                        stopped: false,
                    };
                }
            }
        }
        // 本轮排满上限，立即准备下一轮继续读取。
        StepHint {
            wait_ns: 0,
            stopped: false,
        }
    }

    fn disconnect_and_reconnect(&mut self, now: u64, reason: String) {
        self.active_stream = None;
        self.active_format = None;
        self.schedule_reconnect(now, reason);
    }

    fn schedule_reconnect(&mut self, now: u64, reason: String) {
        self.buffer.record_fault(now, self.session_id, reason.clone());
        let shift = self.reconnect_attempt.min(10);
        let delay = self
            .config
            .reconnect_initial_ns
            .saturating_mul(1_u64 << shift)
            .min(self.config.reconnect_max_ns);
        self.reconnect_attempt = self.reconnect_attempt.saturating_add(1);
        self.next_retry_at_ns = now.saturating_add(delay);
        self.buffer.set_status(AudioStatus::Reconnecting {
            device_id: self.config.device_id.clone(),
            attempt: self.reconnect_attempt,
            last_error: reason,
            next_retry_at_ns: self.next_retry_at_ns,
        });
    }
}
