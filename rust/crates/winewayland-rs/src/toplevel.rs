//! xdg_toplevel 상태 결정: Win32 창에서 원하는 상태를 읽고, 컴포지터에 보낼 요청을 정한다.

use crate::policy::{WS_CAPTION, WS_MAXIMIZE, WS_MAXIMIZEBOX, WS_MINIMIZE, WS_THICKFRAME, WS_VISIBLE};
use crate::window_state::{STATE_FULLSCREEN, STATE_MAXIMIZED};
use wine_ffi::ffi_guard;

#[repr(C)]
#[derive(Debug, Clone, Copy, Default, PartialEq, Eq)]
pub struct WindowStateDecision {
    pub state: u32,
    pub minimized: u32,
    pub visible: u32,
}

/// Win32 창이 원하는 xdg_toplevel 상태.
///
/// `compositor_fullscreen` 은 컴포지터가 전체화면을 시작했고 아직 유지 중인지.
/// `is_fullscreen` 은 창이 모니터를 덮는지(win32u 판단).
pub fn decide_window_state(style: u32, compositor_fullscreen: bool, is_fullscreen: bool) -> WindowStateDecision {
    let minimized = (style & WS_MINIMIZE) != 0;
    let caption = (style & WS_CAPTION) == WS_CAPTION;

    let state = if compositor_fullscreen && is_fullscreen && !minimized {
        // 컴포지터가 시작한 전체화면은 창이 모니터를 덮는 동안 유지한다. 아니면 이후의
        // WindowPosChanged 가 FULLSCREEN 이 빠진 상태로 보고 해제해 버린다
        STATE_FULLSCREEN
    } else if (style & WS_MAXIMIZE) != 0 {
        // 작업 영역을 배우기 전의 최대화 창은 모니터 전체를 덮는다. 제목줄이 없어도
        // (FL Studio) 최대화로 둔다: xdg 전체화면은 바를 가리고 다른 창을 막는다
        STATE_MAXIMIZED
    } else if !is_fullscreen {
        0
    } else if !caption && (style & WS_MAXIMIZEBOX) != 0 {
        // 최대화 상자가 있는 테두리 없는 창이 모니터 크기가 된 경우도 같다
        STATE_MAXIMIZED
    } else if !(caption && (style & WS_THICKFRAME) != 0) && !minimized {
        // 제목줄과 크기 조절 테두리가 있는 창이 우연히 모니터 크기인 것은 일반 창
        STATE_FULLSCREEN
    } else {
        0
    };

    WindowStateDecision {
        state,
        minimized: u32::from(minimized),
        visible: u32::from((style & WS_VISIBLE) != 0),
    }
}

/// 컴포지터에 보낼 요청. C 는 선언 순서대로 실행한다
/// (일부 컴포지터는 해제보다 설정이 먼저 오면 오작동한다).
#[repr(C)]
#[derive(Debug, Clone, Copy, Default, PartialEq, Eq)]
pub struct StateSync {
    /// 컴포지터 configure 를 처리 중: 요청 대신 처리됨 표시만 한다
    pub mark_processed: u32,
    /// 상태가 실제로 바뀌므로 크기 제한을 먼저 푼다
    pub lift_size_limits: u32,
    pub unset_maximized: u32,
    pub unset_fullscreen: u32,
    pub set_maximized: u32,
    pub set_fullscreen: u32,
    pub set_minimized: u32,
}

pub fn plan_state_sync(processing_config: bool, window_state: u32, current_state: u32, minimized: bool) -> StateSync {
    if processing_config {
        return StateSync { mark_processed: 1, ..Default::default() };
    }
    let wants = |bit| (window_state & bit) != 0;
    let has = |bit| (current_state & bit) != 0;
    // 최소화 중에는 이전 상태를 풀지 않는다 (복원할 때 필요)
    let unset = |bit| u32::from(!wants(bit) && has(bit) && !minimized);
    let set = |bit| u32::from(wants(bit) && !has(bit));
    StateSync {
        mark_processed: 0,
        lift_size_limits: u32::from(
            minimized || ((window_state ^ current_state) & (STATE_MAXIMIZED | STATE_FULLSCREEN)) != 0,
        ),
        unset_maximized: unset(STATE_MAXIMIZED),
        unset_fullscreen: unset(STATE_FULLSCREEN),
        set_maximized: set(STATE_MAXIMIZED),
        set_fullscreen: set(STATE_FULLSCREEN),
        set_minimized: u32::from(minimized),
    }
}

/// configure 처리 후 `WS_MAXIMIZE` 스타일 비트를 컴포지터 상태에 맞춰 뒤집어야 하는지.
pub fn should_toggle_maximize_style(config_state: u32, style: u32) -> bool {
    ((config_state & STATE_MAXIMIZED) != 0) != ((style & WS_MAXIMIZE) != 0)
        && (config_state & STATE_FULLSCREEN) == 0
}

#[no_mangle]
pub extern "C" fn winewayland_toplevel_window_state(
    style: u32,
    compositor_fullscreen: u32,
    is_fullscreen: u32,
) -> WindowStateDecision {
    ffi_guard("winewayland_toplevel_window_state", WindowStateDecision::default(), || {
        decide_window_state(style, compositor_fullscreen != 0, is_fullscreen != 0)
    })
}

#[no_mangle]
pub extern "C" fn winewayland_toplevel_plan_state_sync(
    processing_config: u32,
    window_state: u32,
    current_state: u32,
    minimized: u32,
) -> StateSync {
    ffi_guard("winewayland_toplevel_plan_state_sync", StateSync::default(), || {
        plan_state_sync(processing_config != 0, window_state, current_state, minimized != 0)
    })
}

#[no_mangle]
pub extern "C" fn winewayland_toplevel_should_toggle_maximize(config_state: u32, style: u32) -> i32 {
    ffi_guard("winewayland_toplevel_should_toggle_maximize", 0, || {
        i32::from(should_toggle_maximize_style(config_state, style))
    })
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn window_state_from_style_and_monitor_coverage() {
        let state = |style, comp, full| decide_window_state(style, comp, full).state;
        assert_eq!(state(WS_CAPTION, true, true), STATE_FULLSCREEN);
        assert_eq!(state(WS_MAXIMIZE, false, true), STATE_MAXIMIZED);
        assert_eq!(state(WS_MAXIMIZEBOX, false, true), STATE_MAXIMIZED);
        assert_eq!(state(0, false, true), STATE_FULLSCREEN);
        assert_eq!(state(WS_CAPTION | WS_THICKFRAME, false, true), 0);
        assert_eq!(state(0, false, false), 0);
        assert_eq!(state(WS_MINIMIZE, true, true), 0);
    }

    #[test]
    fn state_sync_unsets_before_setting_and_keeps_state_while_minimized() {
        let sync = plan_state_sync(false, STATE_FULLSCREEN, STATE_MAXIMIZED, false);
        assert_eq!((sync.unset_maximized, sync.set_fullscreen, sync.lift_size_limits), (1, 1, 1));
        let minimized = plan_state_sync(false, 0, STATE_MAXIMIZED, true);
        assert_eq!((minimized.unset_maximized, minimized.set_minimized, minimized.lift_size_limits), (0, 1, 1));
        assert_eq!(plan_state_sync(false, 0, 0, false), StateSync::default());
        assert_eq!(plan_state_sync(true, STATE_MAXIMIZED, 0, false).mark_processed, 1);
        assert_eq!(plan_state_sync(true, STATE_MAXIMIZED, 0, false).set_maximized, 0);
    }

    #[test]
    fn maximize_style_follows_compositor_except_in_fullscreen() {
        assert!(should_toggle_maximize_style(STATE_MAXIMIZED, 0));
        assert!(should_toggle_maximize_style(0, WS_MAXIMIZE));
        assert!(!should_toggle_maximize_style(STATE_MAXIMIZED, WS_MAXIMIZE));
        assert!(!should_toggle_maximize_style(STATE_FULLSCREEN, WS_MAXIMIZE));
    }
}
