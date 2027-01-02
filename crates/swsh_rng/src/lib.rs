//! 《宝可梦 剑／盾》旷野乱数的纯数学计算。
//!
//! 算法移植自 owoow（GPL-3.0），来源与对拍方式见本目录 README。
//! 不依赖工作区内的其他模块，也不含设备、画面、按键或界面概念。

#![forbid(unsafe_code)]

pub mod encounter;
pub mod environment;
pub mod filter;
pub mod generate;
mod gf2;
pub mod item;
pub mod jump;
pub mod mark;
pub mod menu_close;
pub mod names;
pub mod observe;
pub mod prng;
pub mod profile;
pub mod relocate;
pub mod search;
pub mod seed_solver;
