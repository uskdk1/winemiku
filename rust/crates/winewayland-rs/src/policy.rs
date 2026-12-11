//! `winewayland.drv` 창 관리 순수 정책 (Phase 1).
//!
//! Win32 스타일·플래그를 원시 정수로 받아 managed / resizeable 여부를 결정한다.
//! C의 `is_window_managed` 및 `data->resizeable` 계산과 1:1 동일 동작을 유지하며,
//! 그림자 실행(shadow mode)으로 불일치 여부를 먼저 검증한다.

use crate::geom::RawRect;
use wine_ffi::ffi_guard;

/// 비관리 팝업이 인접 toplevel에 붙을 수 있는 최대 여유 거리 (px).
pub const POPUP_OWNER_SLACK: i32 = 16;

/// 그림자 창이 owner 보다 한쪽으로 더 클 수 있는 최대 폭 (px).
pub const SHADOW_MAX_MARGIN: i32 = 64;

// Win32 GWL_STYLE 상수 (Windows ABI 고정값)
pub const WS_POPUP: u32 = 0x8000_0000;
pub const WS_CHILD: u32 = 0x4000_0000;
pub const WS_MINIMIZE: u32 = 0x2000_0000;
pub const WS_VISIBLE: u32 = 0x1000_0000;
pub const WS_CLIPSIBLINGS: u32 = 0x0400_0000;
pub const WS_CLIPCHILDREN: u32 = 0x0200_0000;
pub const WS_MAXIMIZE: u32 = 0x0100_0000;
pub const WS_CAPTION: u32 = 0x00C0_0000;
pub const WS_SYSMENU: u32 = 0x0008_0000;
pub const WS_THICKFRAME: u32 = 0x0004_0000;
pub const WS_MINIMIZEBOX: u32 = 0x0002_0000;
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
    pub is_owner_shadow: u32,
}

/// `window.c`의 `is_window_managed()` + `keep_managed`와 동일한 판단.
pub fn decide_window_managed(input: ManagedInput) -> bool {
    // 그림자 창은 이전에 managed 였어도 toplevel 로 남기지 않는다
    if input.is_owner_shadow != 0 {
        return false;
    }
    let base = decide_window_managed_base(input);
    if !base && (input.style & WS_VISIBLE) != 0 {
        input.was_managed != 0
    } else {
        base
    }
}

/// `window.c`의 `is_window_managed()` 순수 본문.
pub fn decide_window_managed_base(input: ManagedInput) -> bool {
    let style = input.style;
    let ex_style = input.ex_style;
    let swp_flags = input.swp_flags;
    let fullscreen = input.is_fullscreen != 0;

    // 1. 순수 child 창은 비관리
    if (style & (WS_CHILD | WS_POPUP)) == WS_CHILD {
        return false;
    }
    // 2. 테두리 없는 WS_POPUP | WS_CHILD 그림자/장식 창
    if (style & WS_CHILD) != 0
        && (style & WS_CAPTION) != WS_CAPTION
        && (style & (WS_THICKFRAME | WS_SYSMENU)) == 0
        && (ex_style & WS_EX_APPWINDOW) == 0
    {
        return false;
    }
    // 3. 클릭 통과 layered 오버레이
    if (ex_style & (WS_EX_LAYERED | WS_EX_TRANSPARENT)) == (WS_EX_LAYERED | WS_EX_TRANSPARENT) {
        return false;
    }
    // 4. 테두리 없는 WS_EX_TOPMOST 팝업 (LINE 커스텀 컨텍스트 메뉴 등)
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
    // 6. WS_EX_NOACTIVATE 팝업(메뉴·툴팁, Qt frameless 메뉴 포함)은 비관리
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

/// `window.c`의 `data->resizeable` 판정. 아니면 xdg min/max 크기를 지금 크기로 고정한다.
///
/// 크기 테두리가 있거나 최대화된 창은 크기를 바꿀 수 있다. 테두리 없는 앱(FL Studio 메인 창)은
/// 스스로 크기 테두리를 그리므로 최대화 버튼이 있으면 크기를 바꿀 수 있다고 본다. 단 owner 가 있는
/// 테두리 없는 창은 대화상자다: WinForms 는 `FormBorderStyle.None` 이어도 `MaximizeBox` 기본값
/// 때문에 `WS_MAXIMIZEBOX` 가 남는다 (교보eBook 로그인 창: 고정 크기에 맞춘 둥근 창 영역).
pub fn decide_window_resizeable(style: u32, has_owner: bool) -> bool {
    if (style & (WS_THICKFRAME | WS_MAXIMIZE)) != 0 {
        return true;
    }
    (style & WS_MAXIMIZEBOX) != 0 && !has_owner
}

/// owner 를 사방에서 감싸는 테두리 없는 layered 창 = owner 의 그림자.
///
/// `WS_POPUP`/`WS_CHILD` 도 `WS_EX_TRANSPARENT` 도 없이 per-pixel alpha 만 쓰는 그림자 폼
/// (.NET WinForms 드롭 섀도우 등)은 toplevel 이 되면 owner 와 따로 떠다닌다.
/// owner 가 있는 창에만 호출한다.
pub fn is_owner_shadow(style: u32, ex_style: u32, rect: RawRect, owner_rect: RawRect) -> bool {
    if (ex_style & WS_EX_LAYERED) == 0 || (ex_style & WS_EX_APPWINDOW) != 0 {
        return false;
    }
    if (style & WS_CAPTION) == WS_CAPTION || (style & (WS_THICKFRAME | WS_SYSMENU)) != 0 {
        return false;
    }
    if owner_rect.left >= owner_rect.right || owner_rect.top >= owner_rect.bottom {
        return false;
    }
    let margins = [
        owner_rect.left.saturating_sub(rect.left),
        owner_rect.top.saturating_sub(rect.top),
        rect.right.saturating_sub(owner_rect.right),
        rect.bottom.saturating_sub(owner_rect.bottom),
    ];
    margins.iter().all(|m| (0..=SHADOW_MAX_MARGIN).contains(m)) && margins.iter().any(|m| *m > 0)
}

/// 소유자가 다른 프로세스에 있는 팝업(웹뷰의 말풍선·드롭다운 등)인지. 이런 창은 소유자의 최상위 창이
/// 하위 표면으로 위에 얹어 보여 주므로 자기 Wayland 표면(최상위 창)을 만들지 않는다. 캡션이 있는
/// 창(대화 상자)이나 앱 창, 시스템 메뉴가 있는 창은 진짜 창이라 제외한다.
pub fn is_hosted_popup(style: u32, ex_style: u32, owner_in_other_process: bool) -> bool {
    owner_in_other_process
        && style & WS_POPUP != 0
        && style & WS_CAPTION != WS_CAPTION
        && style & WS_SYSMENU == 0
        && ex_style & WS_EX_APPWINDOW == 0
}

#[no_mangle]
pub extern "C" fn winewayland_policy_is_hosted_popup(style: u32, ex_style: u32, owner_in_other_process: i32) -> i32 {
    ffi_guard("winewayland_policy_is_hosted_popup", 0, || {
        i32::from(is_hosted_popup(style, ex_style, owner_in_other_process != 0))
    })
}

#[no_mangle]
pub extern "C" fn winewayland_policy_is_owner_shadow(
    style: u32,
    ex_style: u32,
    rect: RawRect,
    owner_rect: RawRect,
) -> i32 {
    ffi_guard("winewayland_policy_is_owner_shadow", 0, || {
        i32::from(is_owner_shadow(style, ex_style, rect, owner_rect))
    })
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
pub extern "C" fn winewayland_policy_is_resizeable(style: u32, has_owner: i32) -> i32 {
    ffi_guard("winewayland_policy_is_resizeable", 0, || {
        i32::from(decide_window_resizeable(style, has_owner != 0))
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

/// 아직 화면에 매핑되지 않은 창(`!has_active_role`)이 `WS_MINIMIZE` 상태로 표시될 때
/// (예: 트레이에 숨은 창에 `SW_SHOWMINNOACTIVE` 호출) Wayland toplevel 생성을 건너뛸지 판정한다.
pub fn should_skip_minimized_map(style: u32, has_active_role: bool) -> bool {
    (style & WS_MINIMIZE) != 0 && !has_active_role
}

/// `enum wayland_surface_role` (`waylanddrv.h`) 와 같은 값.
pub const ROLE_NONE: u32 = 0;
pub const ROLE_TOPLEVEL: u32 = 1;
pub const ROLE_SUBSURFACE: u32 = 2;
pub const ROLE_LAYER: u32 = 3;

/// 창의 Wayland 표면 종류를 정하는 데 필요한 사실들. 불리언은 0/1.
#[repr(C)]
#[derive(Debug, Clone, Copy, Default)]
pub struct SurfaceInput {
    pub style: u32,
    pub ex_style: u32,
    pub window_rect: RawRect,
    pub layered_attribs_set: u32,
    pub managed: u32,
    pub is_owner_shadow: u32,
    /// 화면에 있는(역할 있는) owner 표면이 있음
    pub has_owner_surface: u32,
    pub has_layer_shell: u32,
    /// 지금 살아 있는 역할 객체가 있음
    pub has_active_role: u32,
    /// 그중 layer surface (생성 대기 포함)
    pub has_active_layer: u32,
    pub active_layer_is_overlay: u32,
    /// 트레이 메뉴 위치를 얻었음. `wants_tray_menu_pos` 가 참일 때만 조회한다
    pub has_tray_menu_pos: u32,
}

#[repr(C)]
#[derive(Debug, Clone, Copy, Default, PartialEq, Eq)]
pub struct SurfaceDecision {
    pub role: u32,
    pub overlay_layer: u32,
    /// 입력을 받지 않고 아래 창으로 통과시킨다
    pub click_through: u32,
}

/// 보이지 않거나 크기가 없거나, 숨은 채 최소화로 표시되는 창은 띄우지 않는다.
/// 빈 창은 toplevel 이 되면 컴포지터가 크기를 정해 버리고(Delphi 의 0x0 TApplication),
/// 최소화를 무시하는 컴포지터에서는 최소화 창이 그대로 나타난다.
fn is_unmappable(input: &SurfaceInput) -> bool {
    let visible = (input.style & WS_VISIBLE) != 0
        && ((input.ex_style & WS_EX_LAYERED) == 0 || input.layered_attribs_set != 0);
    let rect = input.window_rect;
    !visible
        || rect.left >= rect.right
        || rect.top >= rect.bottom
        || should_skip_minimized_map(input.style, input.has_active_role != 0)
}

/// 트레이 아이콘 클릭 직후의 첫 팝업(트레이 메뉴)이 될 수 있는 창인지.
/// 위치 조회는 값을 소모하므로 이 조건일 때만 한다.
pub fn wants_tray_menu_pos(input: &SurfaceInput) -> bool {
    !is_unmappable(input)
        && input.has_active_layer == 0
        && input.managed == 0
        && input.has_layer_shell != 0
        && (input.style & (WS_POPUP | WS_CHILD)) == WS_POPUP
        && (input.ex_style & WS_EX_TRANSPARENT) == 0
}

fn decide_surface_role(input: &SurfaceInput) -> (u32, bool) {
    let click_through_overlay =
        (input.ex_style & (WS_EX_LAYERED | WS_EX_TRANSPARENT)) == (WS_EX_LAYERED | WS_EX_TRANSPARENT);

    if is_unmappable(input) {
        return (ROLE_NONE, false);
    }
    // 이미 layer surface 면 그대로
    if input.has_active_layer != 0 {
        return (ROLE_LAYER, input.active_layer_is_overlay != 0);
    }
    // 트레이 메뉴는 클릭한 자리에 layer surface 로
    if wants_tray_menu_pos(input) && input.has_tray_menu_pos != 0 {
        return (ROLE_LAYER, false);
    }
    if input.has_owner_surface != 0 {
        return (ROLE_SUBSURFACE, false);
    }
    // owner 가 화면에 없는 그림자는 감쌀 대상이 없다
    if input.is_owner_shadow != 0 {
        return (ROLE_NONE, false);
    }
    // owner 없는 topmost 팝업(알림 토스트)은 위치를 지정할 수 있는 overlay layer 로
    if input.has_layer_shell != 0
        && is_standalone_overlay_popup(input.managed != 0, false, input.style, input.ex_style)
    {
        return (ROLE_LAYER, true);
    }
    // 자식·장식 창은 owner 가 없어도 독립 창이 되면 안 된다
    if input.managed == 0 && ((input.style & WS_CHILD) != 0 || click_through_overlay) {
        return (ROLE_NONE, false);
    }
    (ROLE_TOPLEVEL, false)
}

/// 창의 표면 종류와 입력 통과 여부를 정한다.
pub fn decide_surface(input: &SurfaceInput) -> SurfaceDecision {
    let (role, overlay_layer) = decide_surface_role(input);
    // 클릭 통과: layered+transparent 창(Windows 와 같음)과 owner 위에 겹치는 그림자
    let click_through = input.is_owner_shadow != 0
        || (input.ex_style & (WS_EX_LAYERED | WS_EX_TRANSPARENT))
            == (WS_EX_LAYERED | WS_EX_TRANSPARENT);
    SurfaceDecision {
        role,
        overlay_layer: u32::from(overlay_layer),
        click_through: u32::from(click_through),
    }
}

#[no_mangle]
pub extern "C" fn winewayland_policy_wants_tray_menu_pos(input: SurfaceInput) -> i32 {
    ffi_guard("winewayland_policy_wants_tray_menu_pos", 0, || {
        i32::from(wants_tray_menu_pos(&input))
    })
}

#[no_mangle]
pub extern "C" fn winewayland_policy_decide_surface(input: SurfaceInput) -> SurfaceDecision {
    ffi_guard("winewayland_policy_decide_surface", SurfaceDecision::default(), || {
        decide_surface(&input)
    })
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn qt_noactivate_menu_with_caption_is_unmanaged() {
        // Qt frameless 메뉴는 WS_CAPTION을 달고 있어도 WS_POPUP + WS_EX_NOACTIVATE면 비관리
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
        // SWP_NOACTIVATE 없이 떠도 테두리 없는 WS_EX_TOPMOST 팝업은 비관리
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
        // 그림자 창 (WS_POPUP | WS_CHILD) 및 클릭 통과 layered 오버레이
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

    fn rect(left: i32, top: i32, right: i32, bottom: i32) -> RawRect {
        RawRect { left, top, right, bottom }
    }

    fn shown(style: u32, ex_style: u32) -> SurfaceInput {
        SurfaceInput {
            style: style | WS_VISIBLE,
            ex_style,
            window_rect: rect(10, 10, 110, 110),
            layered_attribs_set: 1,
            has_layer_shell: 1,
            ..Default::default()
        }
    }

    #[test]
    fn hidden_empty_or_minimized_windows_get_no_role() {
        let base = shown(WS_CAPTION, 0);
        assert_eq!(decide_surface(&base).role, ROLE_TOPLEVEL);
        let hidden = SurfaceInput { style: WS_CAPTION, ..base };
        let empty = SurfaceInput { window_rect: rect(0, 0, 0, 0), ..base };
        let unset_layered = SurfaceInput { ex_style: WS_EX_LAYERED, layered_attribs_set: 0, ..base };
        let minimized = SurfaceInput { style: base.style | WS_MINIMIZE, ..base };
        for input in [hidden, empty, unset_layered, minimized] {
            assert_eq!(decide_surface(&input).role, ROLE_NONE);
        }
        // 이미 떠 있던 창의 최소화는 그대로 둔다
        let mapped = SurfaceInput { has_active_role: 1, ..minimized };
        assert_eq!(decide_surface(&mapped).role, ROLE_TOPLEVEL);
    }

    #[test]
    fn tray_menu_position_is_only_asked_for_unmanaged_popups() {
        let menu = shown(WS_POPUP, 0);
        assert!(wants_tray_menu_pos(&menu));
        assert!(!wants_tray_menu_pos(&SurfaceInput { managed: 1, ..menu }));
        assert!(!wants_tray_menu_pos(&SurfaceInput { has_layer_shell: 0, ..menu }));
        assert!(!wants_tray_menu_pos(&SurfaceInput { has_active_layer: 1, ..menu }));
        assert!(!wants_tray_menu_pos(&shown(WS_POPUP, WS_EX_TRANSPARENT)));
        let placed = SurfaceInput { has_tray_menu_pos: 1, has_owner_surface: 1, ..menu };
        assert_eq!(decide_surface(&placed).role, ROLE_LAYER);
        assert_eq!(decide_surface(&placed).overlay_layer, 0);
    }

    #[test]
    fn role_follows_layer_owner_toast_and_decoration_rules() {
        let layer = SurfaceInput { has_active_layer: 1, active_layer_is_overlay: 1, ..shown(WS_POPUP, 0) };
        assert_eq!(decide_surface(&layer).role, ROLE_LAYER);
        assert_eq!(decide_surface(&layer).overlay_layer, 1);
        let owned = SurfaceInput { has_owner_surface: 1, ..shown(WS_POPUP, 0) };
        assert_eq!(decide_surface(&owned).role, ROLE_SUBSURFACE);
        let toast = shown(WS_POPUP, WS_EX_TOPMOST | WS_EX_TOOLWINDOW);
        assert_eq!(decide_surface(&toast).role, ROLE_LAYER);
        assert_eq!(decide_surface(&toast).overlay_layer, 1);
        assert_eq!(decide_surface(&shown(WS_CHILD, 0)).role, ROLE_NONE);
        let clickthrough = shown(WS_POPUP, WS_EX_LAYERED | WS_EX_TRANSPARENT);
        assert_eq!(decide_surface(&clickthrough), SurfaceDecision { role: ROLE_NONE, overlay_layer: 0, click_through: 1 });
    }

    #[test]
    fn owner_shadow_attaches_to_owner_or_stays_hidden_and_takes_no_input() {
        let shadow = SurfaceInput { is_owner_shadow: 1, ..shown(0, WS_EX_LAYERED) };
        assert_eq!(decide_surface(&shadow), SurfaceDecision { role: ROLE_NONE, overlay_layer: 0, click_through: 1 });
        let attached = SurfaceInput { has_owner_surface: 1, ..shadow };
        assert_eq!(decide_surface(&attached), SurfaceDecision { role: ROLE_SUBSURFACE, overlay_layer: 0, click_through: 1 });
    }

    #[test]
    fn layered_window_surrounding_owner_is_its_shadow() {
        // 교보eBook 로그인 창(455x716)과 그 그림자(사방 15px) 실측값
        let owner = rect(221, 0, 676, 716);
        let shadow = rect(206, -15, 691, 731);
        assert!(is_owner_shadow(0x1601_0000, 0x0009_0000, shadow, owner));
        // 이전에 managed 였어도 비관리
        let input = ManagedInput {
            style: 0x1601_0000,
            ex_style: 0x0009_0000,
            was_managed: 1,
            is_owner_shadow: 1,
            ..Default::default()
        };
        assert!(!decide_window_managed(input));
    }

    #[test]
    fn ordinary_owned_windows_are_not_shadows() {
        let owner = rect(100, 100, 500, 500);
        let around = rect(90, 90, 510, 510);
        let layered = WS_EX_LAYERED;
        // layered 가 아니거나 제목줄·크기 조절 테두리·APPWINDOW 가 있으면 일반 창
        assert!(!is_owner_shadow(WS_VISIBLE, 0, around, owner));
        assert!(!is_owner_shadow(WS_CAPTION, layered, around, owner));
        assert!(!is_owner_shadow(WS_THICKFRAME, layered, around, owner));
        assert!(!is_owner_shadow(WS_VISIBLE, layered | WS_EX_APPWINDOW, around, owner));
        // owner 와 같은 크기, 한 변이 안쪽, 너무 큰 창(전체 화면 가림막)은 그림자가 아니다
        assert!(!is_owner_shadow(WS_VISIBLE, layered, owner, owner));
        assert!(!is_owner_shadow(WS_VISIBLE, layered, rect(110, 90, 510, 510), owner));
        assert!(!is_owner_shadow(WS_VISIBLE, layered, rect(0, 0, 1920, 1080), owner));
    }

    #[test]
    fn visible_managed_window_stays_managed_when_deactivated() {
        // 보이는 동안 기존에 managed였던 창은 비활성화돼도 managed 유지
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
        // FL Studio 같은 테두리 없는 최대화 버튼 창도 resizeable
        assert!(decide_window_resizeable(WS_POPUP | WS_MINIMIZEBOX | WS_MAXIMIZEBOX, false));
        assert!(decide_window_resizeable(WS_POPUP | WS_MAXIMIZEBOX, false));
        assert!(decide_window_resizeable(WS_POPUP | WS_MAXIMIZE, false));
        assert!(!decide_window_resizeable(WS_POPUP | WS_CAPTION, false));
    }

    #[test]
    fn owned_borderless_dialog_keeps_its_size() {
        // 교보eBook 로그인 창 (WinForms FormBorderStyle.None, owner = 메인 창): 0x16010000
        let kyobo_login = WS_VISIBLE | WS_CLIPSIBLINGS | WS_CLIPCHILDREN | WS_MAXIMIZEBOX;
        assert!(!decide_window_resizeable(kyobo_login, true));
        assert!(decide_window_resizeable(kyobo_login, false), "owner 가 없으면 앱 창");
        // 크기 테두리가 있거나 최대화됐으면 owner 와 무관하게 크기를 바꾼다
        assert!(decide_window_resizeable(WS_CAPTION | WS_THICKFRAME, true));
        assert!(decide_window_resizeable(WS_POPUP | WS_MAXIMIZE | WS_MAXIMIZEBOX, true));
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

#[cfg(test)]
mod hosted_popup_tests {
    use super::*;

    #[test]
    fn hosted_popups_are_borderless_popups_owned_by_another_process() {
        // Chromium 의 링크 상태 말풍선: WS_POPUP, 도구 창, 활성화 안 됨
        let style = WS_POPUP | WS_VISIBLE | WS_CLIPSIBLINGS | WS_CLIPCHILDREN;
        let ex = WS_EX_TOOLWINDOW | WS_EX_NOACTIVATE | WS_EX_TRANSPARENT;
        assert!(is_hosted_popup(style, ex, true));
        // 소유자가 같은 프로세스면 기존대로 (서브서피스·xdg_popup)
        assert!(!is_hosted_popup(style, ex, false));
        // 캡션이 있는 창(대화 상자)·시스템 메뉴·앱 창은 진짜 창
        assert!(!is_hosted_popup(style | WS_CAPTION, ex, true));
        assert!(!is_hosted_popup(style | WS_SYSMENU, ex, true));
        assert!(!is_hosted_popup(style, ex | WS_EX_APPWINDOW, true));
        // WS_POPUP 이 아니면(최상위 일반 창) 아니다
        assert!(!is_hosted_popup(WS_VISIBLE, ex, true));
        // 테두리만 있는 WS_BORDER 팝업은 (캡션의 일부일 뿐) 해당된다
        assert!(is_hosted_popup(style | 0x0080_0000, ex, true));
    }
}
