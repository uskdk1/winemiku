//! `winewayland.drv` 창 관리 순수 정책 (Phase 1).
//!
//! Win32 스타일·플래그를 원시 정수로 받아 managed / resizeable 여부를 결정한다.
//! C의 `is_window_managed` 및 `data->resizeable` 계산과 1:1 동일 동작을 유지하며,
//! 그림자 실행(shadow mode)으로 불일치 여부를 먼저 검증한다.

use wine_ffi::ffi_guard;

// Win32 GWL_STYLE 상수 (Windows ABI 고정값)
pub const WS_POPUP: u32 = 0x8000_0000;
pub const WS_CHILD: u32 = 0x4000_0000;
pub const WS_VISIBLE: u32 = 0x1000_0000;
pub const WS_MAXIMIZE: u32 = 0x0100_0000;
pub const WS_CAPTION: u32 = 0x00C0_0000;
pub const WS_SYSMENU: u32 = 0x0008_0000;
pub const WS_THICKFRAME: u32 = 0x0004_0000;
pub const WS_MAXIMIZEBOX: u32 = 0x0001_0000;

// Win32 GWL_EXSTYLE 상수
pub const WS_EX_TOPMOST: u32 = 0x0000_0008;
pub const WS_EX_TRANSPARENT: u32 = 0x0000_0020;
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
}
