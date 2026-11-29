//! `winewayland.drv` 좌표·기하 유틸리티.
//!
//! `Win32Rect`(Win32 물리 픽셀)와 `SurfaceRect`(Wayland 논리 좌표)를
//! 별도 Newtype으로 구분해 좌표계 혼동을 컴파일 타임에 방지한다.

use wine_ffi::ffi_guard;

#[repr(C)]
#[derive(Debug, Clone, Copy, Default, PartialEq, Eq)]
pub struct RawRect {
    pub left: i32,
    pub top: i32,
    pub right: i32,
    pub bottom: i32,
}

#[derive(Debug, Clone, Copy, Default, PartialEq, Eq)]
pub struct Win32Rect(pub RawRect);

#[derive(Debug, Clone, Copy, Default, PartialEq, Eq)]
pub struct SurfaceRect(pub RawRect);

impl Win32Rect {
    pub fn new(left: i32, top: i32, right: i32, bottom: i32) -> Self {
        Self(RawRect {
            left,
            top,
            right,
            bottom,
        })
    }

    pub fn is_empty(self) -> bool {
        self.0.left >= self.0.right || self.0.top >= self.0.bottom
    }

    pub fn offset(self, dx: i32, dy: i32) -> Self {
        Self(RawRect {
            left: self.0.left + dx,
            top: self.0.top + dy,
            right: self.0.right + dx,
            bottom: self.0.bottom + dy,
        })
    }
}

/// Wayland toplevel의 가상 Win32 좌표가 리사이즈로 모니터 밖으로 밀려나면
/// wineserver가 클릭을 잘라내므로 모니터 안쪽으로 끌어당긴다 (0021).
/// 반환: `(보정된 rect, 실제로 이동했는지 여부)`.
pub fn clamp_rect_to_monitor(rect: Win32Rect, monitor: Win32Rect) -> (Win32Rect, bool) {
    let mut dx = 0;
    let mut dy = 0;

    if rect.0.right > monitor.0.right {
        dx = monitor.0.right - rect.0.right;
    }
    if rect.0.left + dx < monitor.0.left {
        dx = monitor.0.left - rect.0.left;
    }
    if rect.0.bottom > monitor.0.bottom {
        dy = monitor.0.bottom - rect.0.bottom;
    }
    if rect.0.top + dy < monitor.0.top {
        dy = monitor.0.top - rect.0.top;
    }

    if dx != 0 || dy != 0 {
        (rect.offset(dx, dy), true)
    } else {
        (rect, false)
    }
}

#[no_mangle]
pub unsafe extern "C" fn winewayland_geom_clamp_to_monitor(
    rect: RawRect,
    monitor: RawRect,
    out_rect: *mut RawRect,
) -> i32 {
    ffi_guard("winewayland_geom_clamp_to_monitor", 0, || {
        let (clamped, moved) = clamp_rect_to_monitor(Win32Rect(rect), Win32Rect(monitor));
        if !out_rect.is_null() {
            *out_rect = clamped.0;
        }
        if moved { 1 } else { 0 }
    })
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn clamp_inside_monitor_does_not_move() {
        let mon = Win32Rect::new(0, 0, 1920, 1080);
        let r = Win32Rect::new(100, 100, 900, 700);
        let (out, moved) = clamp_rect_to_monitor(r, mon);
        assert!(!moved);
        assert_eq!(out, r);
    }

    #[test]
    fn clamp_overflow_right_bottom_pulls_back() {
        let mon = Win32Rect::new(0, 0, 1920, 1080);
        let r = Win32Rect::new(1500, 800, 2100, 1200);
        let (out, moved) = clamp_rect_to_monitor(r, mon);
        assert!(moved);
        assert_eq!(out, Win32Rect::new(1320, 680, 1920, 1080));
    }

    #[test]
    fn clamp_wider_than_monitor_pins_to_origin() {
        let mon = Win32Rect::new(100, 50, 1100, 850);
        let r = Win32Rect::new(0, 0, 1500, 1000);
        let (out, moved) = clamp_rect_to_monitor(r, mon);
        assert!(moved);
        assert_eq!(out, Win32Rect::new(100, 50, 1600, 1050));
    }
}
