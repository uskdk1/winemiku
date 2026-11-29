//! `winewayland.drv` Linux 통신부·상태 머신의 Rust 구현.
//!
//! Wine의 `winewayland.so`에 정적 링크(`libwinewayland_rs.a`)된다.

pub mod geom;
pub mod policy;
pub mod systray;
pub mod window_state;

use wine_ffi::ffi_guard;

/// C ↔ Rust ABI 버전 (양쪽 헤더 불일치 조기 감지용)
pub const ABI_VERSION: u32 = 1;

#[no_mangle]
pub extern "C" fn winewayland_rs_abi_version() -> u32 {
    ffi_guard("winewayland_rs_abi_version", 0, || ABI_VERSION)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn abi_version_is_nonzero() {
        assert_eq!(winewayland_rs_abi_version(), ABI_VERSION);
    }
}
