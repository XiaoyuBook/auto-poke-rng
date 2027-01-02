//! 《宝可梦 剑／盾》的观测闭环与自动流程。
//!
//! 只依赖 `swsh_rng`，设备访问由网关经窄接口注入。目前只有工作区骨架，
//! 内容见 `docs/records/SWSH_INTEGRATION_PLAN.md` 第 6、7 节。

#![forbid(unsafe_code)]
