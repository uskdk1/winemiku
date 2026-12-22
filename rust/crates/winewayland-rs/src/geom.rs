//! `winewayland.drv` 좌표·기하 유틸리티.
//!
//! `Win32Rect` 는 Win32 가상 화면 좌표의 사각형이다. FFI 로 오가는 값은 `RawRect` 를 쓴다.

use wine_ffi::ffi_guard;

#[repr(C)]
#[derive(Debug, Clone, Copy, Default, PartialEq, Eq)]
pub struct RawRect {
    pub left: i32,
    pub top: i32,
    pub right: i32,
    pub bottom: i32,
}

impl RawRect {
    pub fn new(left: i32, top: i32, right: i32, bottom: i32) -> Self {
        Self { left, top, right, bottom }
    }

    /// 왼쪽 위가 원점인 사각형
    pub fn from_size(width: i32, height: i32) -> Self {
        Self::new(0, 0, width, height)
    }

    pub fn is_empty(self) -> bool {
        self.left >= self.right || self.top >= self.bottom
    }

    /// 겹치지 않으면 빈 사각형 (`is_empty`, 폭·높이가 음수일 수 있다)
    pub fn intersect(self, other: Self) -> Self {
        Self::new(
            self.left.max(other.left),
            self.top.max(other.top),
            self.right.min(other.right),
            self.bottom.min(other.bottom),
        )
    }

    /// 둘을 덮는 경계 상자. 빈 사각형은 치지 않는다.
    pub fn union(self, other: Self) -> Self {
        if self.is_empty() {
            return other;
        }
        if other.is_empty() {
            return self;
        }
        Self::new(
            self.left.min(other.left),
            self.top.min(other.top),
            self.right.max(other.right),
            self.bottom.max(other.bottom),
        )
    }
}

#[derive(Debug, Clone, Copy, Default, PartialEq, Eq)]
pub struct Win32Rect(pub RawRect);

impl Win32Rect {
    pub fn new(left: i32, top: i32, right: i32, bottom: i32) -> Self {
        Self(RawRect::new(left, top, right, bottom))
    }

    pub fn is_empty(self) -> bool {
        self.0.is_empty()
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

/// 시험 코드용 줄임
#[cfg(test)]
pub(crate) fn rect(left: i32, top: i32, right: i32, bottom: i32) -> RawRect {
    RawRect::new(left, top, right, bottom)
}

/// Wayland toplevel의 가상 Win32 좌표가 리사이즈로 모니터 밖으로 밀려나면
/// wineserver가 클릭을 잘라내므로 모니터 안쪽으로 끌어당긴다.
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

/// `zwlr_layer_surface_v1::anchor` 비트마스크 (`wlr-layer-shell-unstable-v1`).
pub const LAYER_ANCHOR_TOP: u32 = 1;
pub const LAYER_ANCHOR_BOTTOM: u32 = 2;
pub const LAYER_ANCHOR_LEFT: u32 = 4;
pub const LAYER_ANCHOR_RIGHT: u32 = 8;

#[repr(C)]
#[derive(Debug, Clone, Copy, Default, PartialEq, Eq)]
pub struct OverlayLayerLayout {
    pub anchor: u32,
    pub margin_top: i32,
    pub margin_right: i32,
    pub margin_bottom: i32,
    pub margin_left: i32,
}

/// 독립 오버레이 팝업의 요청 사각형(`win_rect`)을 대상 출력(`output_rect`) 기준
/// `wlr-layer-shell` 앵커·마진으로 변환한다.
///
/// 창 중심이 속한 사분면의 가장 가까운 모서리(`TOP|LEFT`, `TOP|RIGHT`, `BOTTOM|LEFT`,
/// `BOTTOM|RIGHT`)에 앵커를 걸어 상단·하단 패널(`exclusive_zone=0`)을 자연스럽게 피하면서
/// 카카오톡 알림창처럼 모서리에 쌓이는 토스트를 정확한 위치에 배치한다.
pub fn compute_overlay_layer_layout(win_rect: RawRect, output_rect: RawRect) -> OverlayLayerLayout {
    let w = (win_rect.right - win_rect.left).max(0);
    let h = (win_rect.bottom - win_rect.top).max(0);
    let out_w = (output_rect.right - output_rect.left).max(0);
    let out_h = (output_rect.bottom - output_rect.top).max(0);
    let max_x = (out_w - w).max(0);
    let max_y = (out_h - h).max(0);

    let cx = (win_rect.left - output_rect.left).saturating_add(w / 2);
    let cy = (win_rect.top - output_rect.top).saturating_add(h / 2);

    let mut layout = OverlayLayerLayout::default();

    if out_w > 0 && cx >= out_w / 2 {
        layout.anchor |= LAYER_ANCHOR_RIGHT;
        layout.margin_right = (output_rect.right - win_rect.right).clamp(0, max_x);
    } else {
        layout.anchor |= LAYER_ANCHOR_LEFT;
        layout.margin_left = (win_rect.left - output_rect.left).clamp(0, max_x);
    }

    if out_h > 0 && cy >= out_h / 2 {
        layout.anchor |= LAYER_ANCHOR_BOTTOM;
        layout.margin_bottom = (output_rect.bottom - win_rect.bottom).clamp(0, max_y);
    } else {
        layout.anchor |= LAYER_ANCHOR_TOP;
        layout.margin_top = (win_rect.top - output_rect.top).clamp(0, max_y);
    }

    layout
}

#[no_mangle]
pub unsafe extern "C" fn winewayland_geom_overlay_layer_layout(
    win_rect: RawRect,
    output_rect: RawRect,
    out_layout: *mut OverlayLayerLayout,
) -> i32 {
    ffi_guard("winewayland_geom_overlay_layer_layout", 0, || {
        let layout = compute_overlay_layer_layout(win_rect, output_rect);
        if !out_layout.is_null() {
            *out_layout = layout;
            1
        } else {
            0
        }
    })
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn intersect_and_union_ignore_empty_rects() {
        let a = rect(0, 0, 10, 10);
        assert_eq!(a.intersect(rect(5, 5, 20, 20)), rect(5, 5, 10, 10));
        assert!(a.intersect(rect(10, 0, 20, 10)).is_empty()); // 맞닿기만 함
        assert!(a.intersect(rect(30, 30, 40, 40)).is_empty());
        assert_eq!(a.union(rect(5, 5, 20, 20)), rect(0, 0, 20, 20));
        assert_eq!(a.union(RawRect::default()), a);
        assert_eq!(rect(9, 9, 1, 1).union(a), a);
    }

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

    #[test]
    fn overlay_layout_anchors_bottom_right_stacked_toasts() {
        let mon = RawRect {
            left: 0,
            top: 0,
            right: 1920,
            bottom: 1080,
        };
        // 첫 번째 알림창 (그림자 여백으로 모니터 끝을 약간 넘김)
        let first = RawRect {
            left: 1600,
            top: 924,
            right: 1924,
            bottom: 1081,
        };
        assert_eq!(
            compute_overlay_layer_layout(first, mon),
            OverlayLayerLayout {
                anchor: LAYER_ANCHOR_BOTTOM | LAYER_ANCHOR_RIGHT,
                margin_top: 0,
                margin_right: 0,
                margin_bottom: 0,
                margin_left: 0,
            }
        );

        // 두 번째 알림창 (첫 번째 위에 쌓임)
        let second = RawRect {
            left: 1600,
            top: 823,
            right: 1924,
            bottom: 933,
        };
        assert_eq!(
            compute_overlay_layer_layout(second, mon),
            OverlayLayerLayout {
                anchor: LAYER_ANCHOR_BOTTOM | LAYER_ANCHOR_RIGHT,
                margin_top: 0,
                margin_right: 0,
                margin_bottom: 147,
                margin_left: 0,
            }
        );
    }

    #[test]
    fn overlay_layout_handles_top_left_and_secondary_monitor() {
        let primary = RawRect {
            left: 0,
            top: 0,
            right: 1920,
            bottom: 1080,
        };
        let top_left = RawRect {
            left: 16,
            top: 40,
            right: 340,
            bottom: 150,
        };
        assert_eq!(
            compute_overlay_layer_layout(top_left, primary),
            OverlayLayerLayout {
                anchor: LAYER_ANCHOR_TOP | LAYER_ANCHOR_LEFT,
                margin_top: 40,
                margin_right: 0,
                margin_bottom: 0,
                margin_left: 16,
            }
        );

        let secondary = RawRect {
            left: 1920,
            top: 0,
            right: 3840,
            bottom: 1080,
        };
        let sec_br = RawRect {
            left: 3520,
            top: 924,
            right: 3844,
            bottom: 1081,
        };
        assert_eq!(
            compute_overlay_layer_layout(sec_br, secondary),
            OverlayLayerLayout {
                anchor: LAYER_ANCHOR_BOTTOM | LAYER_ANCHOR_RIGHT,
                margin_top: 0,
                margin_right: 0,
                margin_bottom: 0,
                margin_left: 0,
            }
        );
    }
}
