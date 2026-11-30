//! `winewayland.drv` 창 관리 순수 정책 (Phase 1).
//!
//! Win32 스타일·플래그를 원시 정수로 받아 managed / resizeable 여부를 결정한다.
//! C의 `is_window_managed` 및 `data->resizeable` 계산과 1:1 동일 동작을 유지하며,
//! 그림자 실행(shadow mode)으로 불일치 여부를 먼저 검증한다.

use crate::geom::RawRect;
use wine_ffi::ffi_guard;

/// 비관리 팝업이 인접 toplevel에 붙을 수 있는 최대 여유 거리 (px).
pub const POPUP_OWNER_SLACK: i32 = 16;

// Win32 GWL_STYLE 상수 (Windows ABI 고정값)
pub const WS_POPUP: u32 = 0x8000_0000;
pub const WS_CHILD: u32 = 0x4000_0000;
pub const WS_MINIMIZE: u32 = 0x2000_0000;
pub const WS_VISIBLE: u32 = 0x1000_0000;
pub const WS_MAXIMIZE: u32 = 0x0100_0000;
pub const WS_CAPTION: u32 = 0x00C0_0000;
pub const WS_SYSMENU: u32 = 0x0008_0000;
pub const WS_THICKFRAME: u32 = 0x0004_0000;
pub const WS_MAXIMIZEBOX: u32 = 0x0001_0000;

// Win32 GWL_EXSTYLE 상수
pub const WS_EX_TOPMOST: u32 = 0x0000_0008;
pub const WS_EX_TRANSPARENT: u32 = 0x0000_0020;
pub const WS_EX_TOOLWINDOW: u32 = 0x0000_0080;
pub const WS_EX_APPWINDOW: u32 = 0x0004_0000;
pub const WS_EX_LAYERED: u32 = 0x0008_0000;
pub const WS_EX_NOACTIVATE: u32 = 0x0800_0000;

// Win32 SWP_* 플래그
pub const SWP_NOACTIVATE: u32 = 0x0010;
pub const SWP_HIDEWINDOW: u32 = 0x0080;

#[repr(C)]
#[derive(Debug, Clone, Copy, Default)]
pub struct ManagedInput {
    pub style: u32,
    pub ex_style: u32,
    pub swp_flags: u32,
    pub is_fullscreen: u32,
    pub is_active: u32,
    pub has_owned_popups: u32,
    pub was_managed: u32,
}

/// `window.c`의 `is_window_managed()` + `keep_managed`(0014)와 동일한 판단.
pub fn decide_window_managed(input: ManagedInput) -> bool {
    let base = decide_window_managed_base(input);
    if !base && (input.style & WS_VISIBLE) != 0 {
        input.was_managed != 0
    } else {
        base
    }
}

/// `window.c`의 `is_window_managed()` 순수 본문 (0003, 0023, 0026 반영).
pub fn decide_window_managed_base(input: ManagedInput) -> bool {
    let style = input.style;
    let ex_style = input.ex_style;
    let swp_flags = input.swp_flags;
    let fullscreen = input.is_fullscreen != 0;

    // 1. 순수 child 창은 비관리
    if (style & (WS_CHILD | WS_POPUP)) == WS_CHILD {
        return false;
    }
    // 2. 테두리 없는 WS_POPUP | WS_CHILD 그림자/장식 창 (0026)
    if (style & WS_CHILD) != 0
        && (style & WS_CAPTION) != WS_CAPTION
        && (style & (WS_THICKFRAME | WS_SYSMENU)) == 0
        && (ex_style & WS_EX_APPWINDOW) == 0
    {
        return false;
    }
    // 3. 클릭 통과 layered 오버레이 (0026)
    if (ex_style & (WS_EX_LAYERED | WS_EX_TRANSPARENT)) == (WS_EX_LAYERED | WS_EX_TRANSPARENT) {
        return false;
    }
    // 4. 테두리 없는 WS_EX_TOPMOST 팝업 (LINE 커스텀 컨텍스트 메뉴 등, 0023)
    if (style & WS_POPUP) != 0
        && (ex_style & WS_EX_TOPMOST) != 0
        && !fullscreen
        && (style & WS_CAPTION) != WS_CAPTION
        && (style & (WS_THICKFRAME | WS_SYSMENU)) == 0
        && (ex_style & WS_EX_APPWINDOW) == 0
    {
        return false;
    }
    // 5. 활성화되는 창은 관리
    if (swp_flags & (SWP_NOACTIVATE | SWP_HIDEWINDOW)) == 0 {
        return true;
    }
    // 6. WS_EX_NOACTIVATE 팝업(메뉴·툴팁, Qt frameless 메뉴 포함)은 비관리 (0003)
    if (style & WS_POPUP) != 0 && (ex_style & WS_EX_NOACTIVATE) != 0 {
        return false;
    }
    if input.is_active != 0 {
        return true;
    }
    if (style & WS_CAPTION) == WS_CAPTION {
        return true;
    }
    if (style & WS_THICKFRAME) != 0 {
        return true;
    }
    if (style & WS_POPUP) != 0 {
        if (style & WS_SYSMENU) != 0 {
            return true;
        }
        if fullscreen {
            return true;
        }
    }
    if (ex_style & WS_EX_APPWINDOW) != 0 {
        return true;
    }
    if input.has_owned_popups != 0 {
        return true;
    }
    false
}

/// `window.c`의 `data->resizeable` 판정 (0013).
pub fn decide_window_resizeable(style: u32) -> bool {
    (style & (WS_THICKFRAME | WS_MAXIMIZE | WS_MAXIMIZEBOX)) != 0
}

/// 비관리 팝업을 후보 toplevel의 subsurface로 부착해도 되는지 판정한다.
///
/// 임시 비관리 팝업(`!owner_managed`, 예: 알림 토스트)이 폴백 toplevel로 떠 있는 경우,
/// 그 위에 겹쳐 뜬 다른 알림창을 subsurface로 붙이면 앞 알림이 닫힐 때 뒤 알림이 고아가 되어
/// DXVK 스왑체인 `Present()`에서 멈춘다. 따라서 반드시 관리 창(`owner_managed`)만
/// `popup_owner` 후보로 허용한다.
pub fn can_attach_popup_to_toplevel(
    owner_managed: bool,
    owner_is_toplevel: bool,
    owner_rect: RawRect,
    popup_rect: RawRect,
) -> bool {
    if !owner_managed || !owner_is_toplevel {
        return false;
    }
    if owner_rect.left >= owner_rect.right || owner_rect.top >= owner_rect.bottom {
        return false;
    }
    let near_left = popup_rect.left.saturating_sub(POPUP_OWNER_SLACK);
    let near_top = popup_rect.top.saturating_sub(POPUP_OWNER_SLACK);
    let near_right = popup_rect.right.saturating_add(POPUP_OWNER_SLACK);
    let near_bottom = popup_rect.bottom.saturating_add(POPUP_OWNER_SLACK);
    if near_left >= near_right || near_top >= near_bottom {
        return false;
    }
    owner_rect.left < near_right
        && owner_rect.right > near_left
        && owner_rect.top < near_bottom
        && owner_rect.bottom > near_top
}

#[no_mangle]
pub extern "C" fn winewayland_policy_is_managed(input: ManagedInput) -> i32 {
    ffi_guard("winewayland_policy_is_managed", 0, || {
        if decide_window_managed(input) { 1 } else { 0 }
    })
}

#[no_mangle]
pub extern "C" fn winewayland_policy_is_resizeable(style: u32) -> i32 {
    ffi_guard("winewayland_policy_is_resizeable", 0, || {
        if decide_window_resizeable(style) { 1 } else { 0 }
    })
}

#[no_mangle]
pub extern "C" fn winewayland_policy_can_attach_popup(
    owner_managed: i32,
    owner_is_toplevel: i32,
    owner_rect: RawRect,
    popup_rect: RawRect,
) -> i32 {
    ffi_guard("winewayland_policy_can_attach_popup", 0, || {
        if can_attach_popup_to_toplevel(
            owner_managed != 0,
            owner_is_toplevel != 0,
            owner_rect,
            popup_rect,
        ) {
            1
        } else {
            0
        }
    })
}

/// owner 없는 독립 최상위 팝업(예: 카카오톡 알림 토스트)을 `wlr-layer-shell`
/// 오버레이로 배치할지 판정한다.
///
/// 일반 `xdg_toplevel`로 띄우면 타일링 컴포지터(niri 등)가 임의 위치에 배치하고
/// 키보드 포커스를 빼앗는다. `WS_EX_TOPMOST` + (`WS_EX_TOOLWINDOW` 또는 `WS_EX_NOACTIVATE`)
/// 조합의 비관리·무소유자 팝업을 오버레이 레이어로 분류해 앱이 요청한 모니터 모서리에 띄운다.
pub fn is_standalone_overlay_popup(
    managed: bool,
    has_owner_surface: bool,
    style: u32,
    ex_style: u32,
) -> bool {
    !managed
        && !has_owner_surface
        && (style & (WS_POPUP | WS_CHILD)) == WS_POPUP
        && (ex_style & WS_EX_TRANSPARENT) == 0
        && (ex_style & WS_EX_TOPMOST) != 0
        && (ex_style & (WS_EX_TOOLWINDOW | WS_EX_NOACTIVATE)) != 0
}

#[no_mangle]
pub extern "C" fn winewayland_policy_is_overlay_popup(
    managed: i32,
    has_owner_surface: i32,
    style: u32,
    ex_style: u32,
) -> i32 {
    ffi_guard("winewayland_policy_is_overlay_popup", 0, || {
        if is_standalone_overlay_popup(managed != 0, has_owner_surface != 0, style, ex_style) {
            1
        } else {
            0
        }
    })
}

/// 아직 화면에 매핑되지 않은 창(`!has_active_role`)이 `WS_MINIMIZE` 상태로 표시될 때
/// (예: 트레이에 숨은 창에 `SW_SHOWMINNOACTIVE` 호출) Wayland toplevel 생성을 건너뛸지 판정한다.
pub fn should_skip_minimized_map(style: u32, has_active_role: bool) -> bool {
    (style & WS_MINIMIZE) != 0 && !has_active_role
}

#[no_mangle]
pub extern "C" fn winewayland_policy_should_skip_minimized_map(
    style: u32,
    has_active_role: i32,
) -> i32 {
    ffi_guard("winewayland_policy_should_skip_minimized_map", 0, || {
        if should_skip_minimized_map(style, has_active_role != 0) {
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
    fn qt_noactivate_menu_with_caption_is_unmanaged() {
        // 0003: Qt frameless 메뉴는 WS_CAPTION을 달고 있어도 WS_POPUP + WS_EX_NOACTIVATE면 비관리
        let input = ManagedInput {
            style: WS_POPUP | WS_CAPTION | WS_VISIBLE,
            ex_style: WS_EX_NOACTIVATE,
            swp_flags: SWP_NOACTIVATE,
            ..Default::default()
        };
        assert!(!decide_window_managed(input));
    }

    #[test]
    fn line_topmost_borderless_menu_is_unmanaged_even_if_activated() {
        // 0023: SWP_NOACTIVATE 없이 떠도 테두리 없는 WS_EX_TOPMOST 팝업은 비관리
        let input = ManagedInput {
            style: WS_POPUP | WS_VISIBLE,
            ex_style: WS_EX_TOPMOST,
            swp_flags: 0,
            ..Default::default()
        };
        assert!(!decide_window_managed(input));
    }

    #[test]
    fn shadow_popup_child_and_clickthrough_are_unmanaged() {
        // 0026: 그림자 창 (WS_POPUP | WS_CHILD) 및 클릭 통과 layered 오버레이
        let shadow = ManagedInput {
            style: WS_POPUP | WS_CHILD | WS_VISIBLE,
            ..Default::default()
        };
        assert!(!decide_window_managed(shadow));

        let overlay = ManagedInput {
            style: WS_POPUP | WS_VISIBLE,
            ex_style: WS_EX_LAYERED | WS_EX_TRANSPARENT,
            ..Default::default()
        };
        assert!(!decide_window_managed(overlay));
    }

    #[test]
    fn visible_managed_window_stays_managed_when_deactivated() {
        // 0014: 보이는 동안 기존에 managed였던 창은 비활성화돼도 managed 유지
        let input = ManagedInput {
            style: WS_POPUP | WS_VISIBLE,
            swp_flags: SWP_NOACTIVATE,
            was_managed: 1,
            ..Default::default()
        };
        assert!(decide_window_managed(input));
    }

    #[test]
    fn borderless_maximizebox_window_is_resizeable() {
        // 0013: FL Studio 같은 테두리 없는 최대화 버튼 창도 resizeable
        assert!(decide_window_resizeable(WS_POPUP | WS_MAXIMIZEBOX));
        assert!(decide_window_resizeable(WS_POPUP | WS_MAXIMIZE));
        assert!(!decide_window_resizeable(WS_POPUP | WS_CAPTION));
    }

    #[test]
    fn unmanaged_toast_toplevel_cannot_own_stacked_popup() {
        // 카카오톡 알림 토스트(비관리 폴백 toplevel) 위에 겹쳐 뜬 두 번째 알림창은
        // 앞 알림의 subsurface로 붙으면 안 된다.
        let first_toast = RawRect {
            left: 1600,
            top: 924,
            right: 1924,
            bottom: 1081,
        };
        let second_toast = RawRect {
            left: 1600,
            top: 823,
            right: 1924,
            bottom: 933,
        };
        assert!(!can_attach_popup_to_toplevel(
            false,
            true,
            first_toast,
            second_toast
        ));
    }

    #[test]
    fn managed_toplevel_near_popup_can_own_popup() {
        // 카카오톡 채팅창(관리 toplevel) 옆의 날짜 말풍선 팝업은 정상 부착 허용
        let chat_win = RawRect {
            left: 1208,
            top: 238,
            right: 1588,
            bottom: 878,
        };
        let date_bubble = RawRect {
            left: 1590,
            top: 556,
            right: 1646,
            bottom: 579,
        };
        assert!(can_attach_popup_to_toplevel(
            true,
            true,
            chat_win,
            date_bubble
        ));

        let far_popup = RawRect {
            left: 1650,
            top: 556,
            right: 1700,
            bottom: 579,
        };
        assert!(!can_attach_popup_to_toplevel(
            true,
            true,
            chat_win,
            far_popup
        ));
    }

    #[test]
    fn kakaotalk_toast_is_standalone_overlay_popup() {
        // 카카오톡 알림창: WS_POPUP | WS_VISIBLE, WS_EX_LAYERED | WS_EX_TOOLWINDOW | WS_EX_TOPMOST
        assert!(is_standalone_overlay_popup(
            false,
            false,
            WS_POPUP | WS_VISIBLE,
            WS_EX_LAYERED | WS_EX_TOOLWINDOW | WS_EX_TOPMOST
        ));
        // owner가 있으면 subsurface로 가므로 오버레이 아님
        assert!(!is_standalone_overlay_popup(
            false,
            true,
            WS_POPUP | WS_VISIBLE,
            WS_EX_LAYERED | WS_EX_TOOLWINDOW | WS_EX_TOPMOST
        ));
        // 클릭 통과 오버레이는 제외
        assert!(!is_standalone_overlay_popup(
            false,
            false,
            WS_POPUP | WS_VISIBLE,
            WS_EX_LAYERED | WS_EX_TRANSPARENT | WS_EX_TOOLWINDOW | WS_EX_TOPMOST
        ));
        // 관리 창은 제외
        assert!(!is_standalone_overlay_popup(
            true,
            false,
            WS_POPUP | WS_VISIBLE,
            WS_EX_TOOLWINDOW | WS_EX_TOPMOST
        ));
    }

    #[test]
    fn hidden_window_shown_minimized_skips_mapping() {
        assert!(should_skip_minimized_map(
            WS_POPUP | WS_VISIBLE | WS_MINIMIZE,
            false
        ));
        assert!(!should_skip_minimized_map(
            WS_POPUP | WS_VISIBLE | WS_MINIMIZE,
            true
        ));
        assert!(!should_skip_minimized_map(WS_POPUP | WS_VISIBLE, false));
    }
}
