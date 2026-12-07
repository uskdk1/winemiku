//! 창을 화면에서 어느 창에 붙일지(owner)와 앱의 자체 드래그 판정.
//!
//! HWND 는 정수로 받는다. 창 목록 순회와 사각형 수집은 C 가 한다.

use crate::geom::RawRect;
use crate::policy::{WS_CHILD, WS_POPUP, WS_VISIBLE};
use wine_ffi::ffi_guard;

/// 팝업 부착 대상.
pub const POPUP_KEEP_OWNER: u32 = 0;
pub const POPUP_ATTACH_ACTIVE: u32 = 1;
pub const POPUP_FIND_BELOW: u32 = 2;

/// 표면을 붙일 후보 owner. 그림자는 감싸는 창, 비관리 창은 win32u 의 힌트, 그 외는 root.
pub fn choose_owner(root: usize, hint: usize, shadow_owner: usize, managed: bool, has_window_surface: bool) -> usize {
    if shadow_owner != 0 {
        shadow_owner
    } else if !managed && has_window_surface {
        hint
    } else {
        root
    }
}

#[repr(C)]
#[derive(Debug, Clone, Copy, Default)]
pub struct PopupInput {
    pub hwnd: usize,
    pub owner: usize,
    pub active: usize,
    pub style: u32,
    pub managed: u32,
    pub has_window_surface: u32,
    /// `active` 가 팝업을 붙일 수 있을 만큼 가까운 toplevel
    pub active_is_near: u32,
    /// `owner` 가 화면에 있음
    pub has_owner_surface: u32,
}

/// 비관리 팝업은 소유자가 아니라 그 위에 표시되는 창의 것이다 (FL Studio 설정 창의
/// 드롭다운은 메인 창이 소유). 활성 창 위면 그쪽에 붙이고, 화면에 owner 가 없으면
/// toplevel 이 되어 아무 데나 놓이므로 바로 아래 창을 찾는다.
pub fn popup_target(input: &PopupInput) -> u32 {
    if input.managed != 0
        || input.has_window_surface == 0
        || (input.style & (WS_POPUP | WS_CHILD | WS_VISIBLE)) != (WS_POPUP | WS_VISIBLE)
    {
        return POPUP_KEEP_OWNER;
    }
    if input.active != 0 && input.active != input.hwnd && input.active != input.owner && input.active_is_near != 0 {
        POPUP_ATTACH_ACTIVE
    } else if input.has_owner_surface == 0 {
        POPUP_FIND_BELOW
    } else {
        POPUP_KEEP_OWNER
    }
}

/// 버튼을 누른 채 앱이 창을 같은 크기로 옮기면 자체 드래그다. Wayland 에서는 창이 화면에서
/// 움직이지 않아 커서가 따라 움직인 것처럼 보이고, 앱이 계속 옮겨 창이 화면 밖으로 달아난다.
pub fn is_app_drag(is_toplevel: bool, style: u32, old: RawRect, new: RawRect) -> bool {
    let size = |r: RawRect| (r.right.wrapping_sub(r.left), r.bottom.wrapping_sub(r.top));
    is_toplevel
        && (style & WS_VISIBLE) != 0
        && size(old) == size(new)
        && (old.left, old.top) != (new.left, new.top)
}

#[no_mangle]
pub extern "C" fn winewayland_owner_choose(
    root: usize,
    hint: usize,
    shadow_owner: usize,
    managed: u32,
    has_window_surface: u32,
) -> usize {
    ffi_guard("winewayland_owner_choose", 0, || {
        choose_owner(root, hint, shadow_owner, managed != 0, has_window_surface != 0)
    })
}

#[no_mangle]
pub extern "C" fn winewayland_owner_popup_target(input: PopupInput) -> u32 {
    ffi_guard("winewayland_owner_popup_target", POPUP_KEEP_OWNER, || popup_target(&input))
}

#[no_mangle]
pub extern "C" fn winewayland_owner_is_app_drag(is_toplevel: u32, style: u32, old: RawRect, new: RawRect) -> i32 {
    ffi_guard("winewayland_owner_is_app_drag", 0, || {
        i32::from(is_app_drag(is_toplevel != 0, style, old, new))
    })
}

#[cfg(test)]
mod tests {
    use super::*;

    fn rect(left: i32, top: i32, right: i32, bottom: i32) -> RawRect {
        RawRect { left, top, right, bottom }
    }

    #[test]
    fn owner_is_shadow_target_then_hint_for_unmanaged_then_root() {
        assert_eq!(choose_owner(1, 2, 3, false, true), 3);
        assert_eq!(choose_owner(1, 2, 0, false, true), 2);
        assert_eq!(choose_owner(1, 2, 0, true, true), 1);
        assert_eq!(choose_owner(1, 2, 0, false, false), 1);
    }

    #[test]
    fn popup_prefers_nearby_active_window_then_searches_without_owner() {
        let popup = PopupInput {
            hwnd: 10,
            owner: 20,
            active: 30,
            style: WS_POPUP | WS_VISIBLE,
            has_window_surface: 1,
            active_is_near: 1,
            has_owner_surface: 1,
            ..Default::default()
        };
        assert_eq!(popup_target(&popup), POPUP_ATTACH_ACTIVE);
        assert_eq!(popup_target(&PopupInput { active: 20, ..popup }), POPUP_KEEP_OWNER);
        assert_eq!(popup_target(&PopupInput { active_is_near: 0, has_owner_surface: 0, ..popup }), POPUP_FIND_BELOW);
        assert_eq!(popup_target(&PopupInput { managed: 1, ..popup }), POPUP_KEEP_OWNER);
        assert_eq!(popup_target(&PopupInput { style: WS_POPUP, ..popup }), POPUP_KEEP_OWNER);
    }

    #[test]
    fn app_drag_is_a_move_without_resize_of_a_visible_toplevel() {
        let old = rect(0, 0, 100, 100);
        assert!(is_app_drag(true, WS_VISIBLE, old, rect(5, 0, 105, 100)));
        assert!(!is_app_drag(true, WS_VISIBLE, old, old));
        assert!(!is_app_drag(true, WS_VISIBLE, old, rect(5, 0, 110, 100)));
        assert!(!is_app_drag(false, WS_VISIBLE, old, rect(5, 0, 105, 100)));
        assert!(!is_app_drag(true, 0, old, rect(5, 0, 105, 100)));
    }
}
