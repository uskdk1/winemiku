//! `winewayland.drv` Linux 통신부·상태 머신의 Rust 구현.
//!
//! Wine의 `winewayland.so`에 정적 링크(`libwinewayland_rs.a`)된다.

pub mod dnd;
pub mod frames;
pub mod geom;
pub mod owner;
pub mod policy;
pub mod systray;
pub mod toplevel;
pub mod window_state;

#[cfg(test)]
mod c_consts_tests;
