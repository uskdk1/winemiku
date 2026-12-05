//! `winewayland.drv` 크기·전체화면·최대화 상태 머신 (Phase 2).
//!
//! `wayland_configure_window()`와 `wayland_surface_reconfigure_geometry()`에 흩어진
//! 상태(config 4벌, `compositor_fullscreen`, `unfullscreen_rect`, `resizing`,
//! `min_track_size`, `sent_min`/`sent_max` 캐시)를 `WinState` 하나로 모은다.
//!
//! 규약:
//! - `WinState`는 `wayland_win_data`가 소유하며 `win_data_mutex` 아래에서만 호출된다.
//! - `SetRawWindowPos`는 재진입 배리어이므로 항상 명령 배치의 마지막 명령으로 발행된다.
//!   이후 크기 불변 ack/commit 판단은 `AfterSetRawWindowPos` 이벤트의 다음 `step()`에서 수행한다.
//! - 고정 명령 배열(`MAX_COMMANDS = 16`)을 초과하면 조용히 자르지 않고 에러를 반환한다.

use crate::geom::{clamp_rect_to_monitor, RawRect, Win32Rect};
use crate::policy::WS_MAXIMIZE;
use wine_ffi::ffi_guard;

// Wayland surface config state 비트 (waylanddrv.h WAYLAND_SURFACE_CONFIG_STATE_*)
pub const STATE_MAXIMIZED: u32 = 1 << 0;
pub const STATE_RESIZING: u32 = 1 << 1;
pub const STATE_TILED: u32 = 1 << 2;
pub const STATE_FULLSCREEN: u32 = 1 << 3;

// Win32 SWP_* 플래그 (Windows ABI 고정값)
pub const SWP_NOSIZE: u32 = 0x0001;
pub const SWP_NOMOVE: u32 = 0x0002;
pub const SWP_NOZORDER: u32 = 0x0004;
pub const SWP_NOACTIVATE: u32 = 0x0010;
pub const SWP_FRAMECHANGED: u32 = 0x0020;
pub const SWP_NOOWNERZORDER: u32 = 0x0200;
pub const SWP_NOSENDCHANGING: u32 = 0x0400;

pub const MAX_COMMANDS: usize = 16;

#[derive(Debug, Clone, Copy, Default, PartialEq, Eq)]
pub struct SurfaceConfig {
    pub serial: u32,
    pub state: u32,
    pub width: i32,
    pub height: i32,
    pub processed: bool,
}

#[derive(Debug, Clone, Copy, Default, PartialEq)]
pub struct WindowConfig {
    pub rect: Win32Rect,
    pub state: u32,
    pub scale: f64,
    pub resizeable: bool,
    pub minimized: bool,
}

impl WindowConfig {
    fn map_from_surface(&self, w: i32, h: i32) -> (i32, i32) {
        let s = if self.scale > 0.0 { self.scale } else { 1.0 };
        ((w as f64 * s).round() as i32, (h as f64 * s).round() as i32)
    }

    /// C `map_rect_to_surface`와 같게 각 변을 따로 반올림한 뒤 폭·높이를 구한다.
    /// (폭을 한 번에 반올림하면 분수 배율에서 1px 어긋나 `cw == width` 같은 정확 비교가 달라진다)
    fn map_rect_to_surface(&self, r: Win32Rect) -> (i32, i32) {
        let s = if self.scale > 0.0 { self.scale } else { 1.0 };
        let map = |v: i32| (v as f64 / s).round() as i32;
        (map(r.0.right) - map(r.0.left), map(r.0.bottom) - map(r.0.top))
    }
}

#[derive(Debug, Clone, Copy, Default, PartialEq, Eq)]
pub struct MonitorBounds {
    pub monitor: Win32Rect,
    pub work: Win32Rect,
}

/// `wayland_win_data`가 소유하는 창별 크기·전체화면 상태.
#[derive(Debug, Clone)]
pub struct WinState {
    pub requested: SurfaceConfig,
    pub processing: SurfaceConfig,
    pub current: SurfaceConfig,
    pub window: WindowConfig,

    pub compositor_fullscreen: bool,
    pub unfullscreen_rect: Option<Win32Rect>,
    pub resizing: bool,

    pub min_track: (i32, i32),
    pub min_track_queried: bool,

    // 마지막으로 xdg_toplevel에 보낸 min/max 크기 캐시 (niri configure 루프 방지)
    // `None` = 이 toplevel에 아직 보낸 적 없음 (C의 옛 `-1` 표시와 같음)
    pub sent_min: Option<(i32, i32)>,
    pub sent_max: Option<(i32, i32)>,

    // SetRawWindowPos 배리어 직전 스냅샷 (AfterSetRawWindowPos에서 크기 불변 ack 판정용)
    pub pending_ack_serial: u32,
    pub prev_visible_size: (i32, i32),

    // C `wayland_surface::role_generation`의 마지막 관측값. C가 역할을 해제하면
    // (창 숨김/재매핑, `wayland_surface_clear_role`) 값이 바뀌므로 그때 `RoleCleared`를 적용해
    // C가 초기화한 `compositor_fullscreen`·`min_track_queried` 등과 어긋나지 않게 한다.
    pub role_generation: u32,
}

impl Default for WinState {
    fn default() -> Self {
        Self {
            requested: SurfaceConfig::default(),
            processing: SurfaceConfig::default(),
            current: SurfaceConfig::default(),
            window: WindowConfig {
                scale: 1.0,
                ..Default::default()
            },
            compositor_fullscreen: false,
            unfullscreen_rect: None,
            resizing: false,
            min_track: (0, 0),
            min_track_queried: false,
            sent_min: None,
            sent_max: None,
            pending_ack_serial: 0,
            prev_visible_size: (0, 0),
            role_generation: 0,
        }
    }
}

#[derive(Debug, Clone, Copy)]
pub enum Event {
    /// 컴포지터 configure 도착 (`wayland_configure_window` 진입 시점).
    /// `monitor`와 `work_moved`는 C 전처리(`wayland_learn_work_area`) 이후의 최신 값.
    Configure {
        serial: u32,
        state: u32,
        width: i32,
        height: i32,
        cur_style: u32,
        cur_window_rect: Win32Rect,
        cur_client_rect: Win32Rect,
        cur_visible_rect: Win32Rect,
        monitor: Option<MonitorBounds>,
        work_changed: bool,
        work_moved: RawRect,
    },
    /// `WAYLAND_WindowPosChanged`: Win32 쪽 창이 더는 모니터를 덮지 않으면(앱이 스스로 줄임)
    /// 컴포지터 주도 전체화면 표시를 푼다. 창 크기·상태·배율은 configure 때 C 값으로 다시 맞추므로 여기서 받지 않는다.
    Win32FullscreenChanged { is_fullscreen: bool },
    /// `WM_GETMINMAXINFO` 조회 결과 반영 (surface 논리 좌표).
    MinTrackUpdated {
        width: i32,
        height: i32,
    },
    /// `SetRawWindowPos` 배리어 직후 크기 불변 ack/commit 여부 판단.
    ///
    /// `expected_serial`은 이 배리어를 낸 configure의 serial, `live_serial`은 지금 C
    /// `surface->processing.serial`. 앱이 `WM_GETMINMAXINFO` 등을 처리하며 메시지 루프를 돌아
    /// 그사이 다른 configure가 처리됐으면 둘이 달라지므로 ack하지 않는다 (이식 전 C와 동일).
    AfterSetRawWindowPos {
        expected_serial: u32,
        live_serial: u32,
        visible_w: i32,
        visible_h: i32,
        content_w: i32,
        content_h: i32,
        processing_processed: bool,
    },
    /// `wayland_surface_reconfigure_geometry` 시점의 min/max 전송 여부 계산.
    /// 바뀐 값만 보낸다: niri 등은 min/max 요청마다 configure로 답해 루프가 돈다.
    UpdateSizeLimits {
        geom_w: i32,
        geom_h: i32,
        resizeable: bool,
    },
    /// 최대화·전체화면·최소화 전환 직전 크기 제한 해제 (`wayland_surface_update_state_toplevel`).
    LiftSizeLimits,
    /// 서피스 역할 해제 (`wayland_surface_clear_role`).
    RoleCleared,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Command {
    /// `SC_RESTORE` 우회 경로: 즉시 ack 후 `WM_SYSCOMMAND(SC_RESTORE)` 전송.
    AckAndRestore { serial: u32 },
    /// `WM_GETMINMAXINFO` 조회.
    QueryMinTrack,
    /// `WM_ENTERSIZEMOVE` 전송.
    SendEnterSizeMove,
    /// `WM_EXITSIZEMOVE` 전송.
    SendExitSizeMove,
    /// **배리어 명령**: 항상 명령 배치의 마지막에 위치. C가 락 해제 후 실행.
    SetRawWindowPos { rect: Win32Rect, flags: u32 },
    /// 크기 불변 시 즉시 ack + `wl_surface_commit`.
    ReconfigureAndCommit,
    /// `xdg_toplevel_set_min_size` (캐시와 다를 때만 발행).
    SetMinSize { width: i32, height: i32 },
    /// `xdg_toplevel_set_max_size` (캐시와 다를 때만 발행).
    SetMaxSize { width: i32, height: i32 },
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum StepError {
    CommandBufferOverflow,
}

fn push_cmd(out: &mut Vec<Command>, cmd: Command) -> Result<(), StepError> {
    if out.len() >= MAX_COMMANDS {
        return Err(StepError::CommandBufferOverflow);
    }
    out.push(cmd);
    Ok(())
}

/// C `wayland_surface_config_is_compatible`과 동일.
///
/// 전체화면은 창이 더 커도 surface geometry로 잘라 보여 줄 수 있으므로 항상 호환이고,
/// 그 밖에는 최대화 상태가 같아야 하며 최대화면 configure 크기보다 작으면 안 된다.
fn config_is_compatible(cfg: &SurfaceConfig, surface_w: i32, surface_h: i32, win_state: u32) -> bool {
    if (cfg.state & STATE_FULLSCREEN) != 0 {
        return true;
    }
    if (win_state & STATE_MAXIMIZED) != (cfg.state & STATE_MAXIMIZED) {
        return false;
    }
    if (cfg.state & STATE_MAXIMIZED) != 0 && (surface_w < cfg.width || surface_h < cfg.height) {
        return false;
    }
    true
}

fn intersect_rect(a: Win32Rect, b: Win32Rect) -> Option<Win32Rect> {
    let left = a.0.left.max(b.0.left);
    let top = a.0.top.max(b.0.top);
    let right = a.0.right.min(b.0.right);
    let bottom = a.0.bottom.min(b.0.bottom);
    if left < right && top < bottom {
        Some(Win32Rect::new(left, top, right, bottom))
    } else {
        None
    }
}

/// 상태 전이 함수: 현재 `window.c` 동작을 1:1 동일하게 모델링한다.
pub fn step(state: &mut WinState, ev: Event) -> Result<Vec<Command>, StepError> {
    let mut cmds = Vec::new();

    match ev {
        Event::RoleCleared => {
            state.requested = SurfaceConfig::default();
            state.processing = SurfaceConfig::default();
            state.current = SurfaceConfig::default();
            state.compositor_fullscreen = false;
            state.unfullscreen_rect = None;
            state.resizing = false;
            state.min_track = (0, 0);
            state.min_track_queried = false;
            state.sent_min = None;
            state.sent_max = None;
            state.pending_ack_serial = 0;
        }

        Event::Win32FullscreenChanged { is_fullscreen } => {
            // 이식 전 window.c 동작 그대로 (앱의 일시적 크기 변경에도 풀리는 한계는 별도 검토)
            if !is_fullscreen {
                state.compositor_fullscreen = false;
            }
        }

        Event::MinTrackUpdated { width, height } => {
            state.min_track = (width.max(0), height.max(0));
        }

        Event::Configure {
            serial,
            state: cfg_state,
            width: raw_w,
            height: raw_h,
            cur_style,
            cur_window_rect,
            cur_client_rect,
            cur_visible_rect,
            monitor,
            work_changed,
            work_moved,
        } => {
            if serial == 0 {
                return Ok(cmds);
            }

            state.processing = SurfaceConfig {
                serial,
                state: cfg_state,
                width: raw_w,
                height: raw_h,
                processed: false,
            };
            state.requested = SurfaceConfig::default();

            // 1. 컴포지터 주도 전체화면 진입 감지
            if (cfg_state & STATE_FULLSCREEN) != 0
                && !state.compositor_fullscreen
                && (state.current.state & STATE_FULLSCREEN) == 0
                && (state.window.state & STATE_FULLSCREEN) == 0
            {
                state.unfullscreen_rect = Some(cur_window_rect);
                state.compositor_fullscreen = true;
            }

            let leaving_fullscreen = ((state.current.state & STATE_FULLSCREEN) != 0
                || state.compositor_fullscreen)
                && (cfg_state & STATE_FULLSCREEN) == 0;

            let (width, height) = if cfg_state != 0 || leaving_fullscreen || state.resizing {
                (raw_w, raw_h)
            } else {
                (0, 0)
            };

            let mut use_saved_rect = false;
            let mut move_win = false;
            let mut saved_rect = Win32Rect::default();

            if leaving_fullscreen {
                state.compositor_fullscreen = false;
                if let Some(saved) = state.unfullscreen_rect.take() {
                    if !saved.is_empty() {
                        saved_rect = saved;
                        if (cfg_state & STATE_MAXIMIZED) != 0 && (cur_style & WS_MAXIMIZE) != 0 {
                            // 전체화면 -> 최대화 복귀 시 프레임 오버행 유지
                            use_saved_rect = true;
                            move_win = true;
                        } else if cfg_state == 0 && (cur_style & WS_MAXIMIZE) == 0 {
                            move_win = true;
                            if width == 0 || height == 0 {
                                use_saved_rect = true;
                            }
                        }
                    }
                }
            }

            let mut needs_enter_size_move = false;
            let mut needs_exit_size_move = false;
            if (cfg_state & STATE_RESIZING) != 0 && !state.resizing {
                state.resizing = true;
                needs_enter_size_move = true;
            }
            if (cfg_state & STATE_RESIZING) == 0 && state.resizing {
                state.resizing = false;
                needs_exit_size_move = true;
            }

            let mut flags = 0u32;
            if ((cfg_state ^ state.current.state) & (STATE_MAXIMIZED | STATE_FULLSCREEN)) != 0 {
                flags |= SWP_FRAMECHANGED;
            }

            let (surf_w, surf_h) = state.window.map_rect_to_surface(state.window.rect);
            let mut refit = false;

            if (cfg_state & STATE_FULLSCREEN) != 0
                && (state.window.state & STATE_FULLSCREEN) != 0
                && config_is_compatible(&state.processing, surf_w, surf_h, state.window.state)
            {
                flags |= SWP_NOSIZE;
            } else if (cfg_state & STATE_MAXIMIZED) != 0
                && (cfg_state & STATE_FULLSCREEN) == 0
                && (state.window.state & STATE_MAXIMIZED) != 0
            {
                let (cw, ch) = state.window.map_rect_to_surface(cur_client_rect);
                let vis_surf = monitor
                    .and_then(|m| intersect_rect(m.work, cur_window_rect))
                    .map(|v| state.window.map_rect_to_surface(v))
                    .unwrap_or((0, 0));
                if cw == width && ch == height {
                    flags |= SWP_NOSIZE;
                } else if work_changed {
                    refit = true;
                } else if vis_surf.0 == width && vis_surf.1 == height {
                    flags |= SWP_NOSIZE;
                }
            }

            // 2. 최소화 복원 / 크기 없는 unmaximize -> SC_RESTORE 우회
            let mut restoring = state.window.rect.0.left <= -32000
                && state.window.rect.0.top <= -32000
                && state.window.minimized;
            if !restoring
                && cfg_state == 0
                && width == 0
                && height == 0
                && ((state.window.state & STATE_MAXIMIZED) != 0
                    || (leaving_fullscreen && (cur_style & WS_MAXIMIZE) != 0))
                && !state.window.minimized
            {
                restoring = true;
            }
            if restoring {
                state.current = state.processing;
                state.processing = SurfaceConfig::default();
                push_cmd(&mut cmds, Command::AckAndRestore { serial })?;
                return Ok(cmds);
            }

            // 3. 목표 Win32 rect 계산
            let rect = if refit {
                move_win = true;
                Win32Rect::new(
                    cur_window_rect.0.left + work_moved.left,
                    cur_window_rect.0.top + work_moved.top,
                    cur_window_rect.0.right + work_moved.right,
                    cur_window_rect.0.bottom + work_moved.bottom,
                )
            } else if use_saved_rect {
                saved_rect
            } else {
                let (win_w, win_h) = state.window.map_from_surface(width, height);
                let mut r = Win32Rect::new(0, 0, win_w, win_h);
                if (cfg_state & STATE_FULLSCREEN) != 0
                    && monitor.is_some()
                    && ((flags & SWP_NOSIZE) == 0 || state.compositor_fullscreen)
                {
                    let mon = monitor.unwrap().monitor;
                    r = r.offset(mon.0.left, mon.0.top);
                    move_win = true;
                } else if (cfg_state & STATE_MAXIMIZED) != 0
                    && (state.window.state & STATE_MAXIMIZED) == 0
                    && monitor.is_some()
                {
                    let work = monitor.unwrap().work;
                    r = r.offset(work.0.left, work.0.top);
                    move_win = true;
                } else {
                    let (ox, oy) = if move_win {
                        (saved_rect.0.left, saved_rect.0.top)
                    } else {
                        (cur_window_rect.0.left, cur_window_rect.0.top)
                    };
                    r = r.offset(ox, oy);
                    if let Some(m) = monitor {
                        if (flags & SWP_NOSIZE) == 0
                            && (cfg_state & STATE_MAXIMIZED) == 0
                            && (cur_style & WS_MAXIMIZE) == 0
                        {
                            let (clamped, moved) = clamp_rect_to_monitor(r, m.monitor);
                            if moved {
                                r = clamped;
                                move_win = true;
                            }
                        }
                    }
                }
                r
            };

            // 4. 최소 크기 조회
            let query_min_track = state.window.resizeable
                && (needs_enter_size_move
                    || (!state.min_track_queried
                        && (cfg_state & (STATE_MAXIMIZED | STATE_FULLSCREEN)) == 0));
            if query_min_track {
                state.min_track_queried = true;
                push_cmd(&mut cmds, Command::QueryMinTrack)?;
            }

            if needs_enter_size_move {
                push_cmd(&mut cmds, Command::SendEnterSizeMove)?;
            }
            if needs_exit_size_move {
                push_cmd(&mut cmds, Command::SendExitSizeMove)?;
            }

            flags |= SWP_NOACTIVATE | SWP_NOZORDER | SWP_NOOWNERZORDER;
            if !move_win {
                flags |= SWP_NOMOVE;
            }
            if rect.0.left == rect.0.right || rect.0.bottom == rect.0.top {
                flags |= SWP_NOSIZE;
            }

            // WS_MAXIMIZE 비트 맞추기는 C가 WM_GETMINMAXINFO 등을 보낸 뒤의 최신 스타일로 직접 한다.

            if (cfg_state & (STATE_MAXIMIZED | STATE_FULLSCREEN | STATE_TILED)) != 0 {
                flags |= SWP_NOSENDCHANGING;
            }

            // 배리어 직전 스냅샷 저장 (AfterSetRawWindowPos에서 사용)
            state.pending_ack_serial = serial;
            state.prev_visible_size = (
                cur_visible_rect.0.right - cur_visible_rect.0.left,
                cur_visible_rect.0.bottom - cur_visible_rect.0.top,
            );

            // 배리어 명령은 항상 배치의 마지막!
            push_cmd(&mut cmds, Command::SetRawWindowPos { rect, flags })?;
        }

        Event::AfterSetRawWindowPos {
            expected_serial,
            live_serial,
            visible_w,
            visible_h,
            content_w,
            content_h,
            processing_processed,
        } => {
            let (prev_w, prev_h) = state.prev_visible_size;
            if state.pending_ack_serial != 0
                && state.pending_ack_serial == expected_serial
                && live_serial == expected_serial
                && state.processing.serial == state.pending_ack_serial
                && processing_processed
                && visible_w == prev_w
                && visible_h == prev_h
                && content_w == prev_w
                && content_h == prev_h
            {
                state.current = state.processing;
                state.processing = SurfaceConfig::default();
                state.pending_ack_serial = 0;
                push_cmd(&mut cmds, Command::ReconfigureAndCommit)?;
            }
        }

        Event::LiftSizeLimits => {
            // C `wayland_surface_update_state_toplevel`: 최대 제한이 걸려 있을 때만(보낸 적 없는 경우 포함)
            // 상태 전환 전에 제한을 푼다. 고정 크기 창을 매번 풀었다 다시 잠그면 niri가 configure로 답하며 돈다.
            if state.sent_max != Some((0, 0)) {
                state.sent_min = Some((0, 0));
                state.sent_max = Some((0, 0));
                push_cmd(&mut cmds, Command::SetMinSize { width: 0, height: 0 })?;
                push_cmd(&mut cmds, Command::SetMaxSize { width: 0, height: 0 })?;
            }
        }

        Event::UpdateSizeLimits {
            geom_w,
            geom_h,
            resizeable,
        } => {
            state.window.resizeable = resizeable;
            if geom_w <= 0 || geom_h <= 0 {
                return Ok(cmds);
            }
            let (min_w, min_h) = if state.window.resizeable {
                state.min_track
            } else {
                (geom_w, geom_h)
            };
            let (max_w, max_h) = if state.window.resizeable {
                (0, 0)
            } else {
                (geom_w, geom_h)
            };
            if Some((min_w, min_h)) != state.sent_min {
                state.sent_min = Some((min_w, min_h));
                push_cmd(
                    &mut cmds,
                    Command::SetMinSize {
                        width: min_w,
                        height: min_h,
                    },
                )?;
            }
            if Some((max_w, max_h)) != state.sent_max {
                state.sent_max = Some((max_w, max_h));
                push_cmd(
                    &mut cmds,
                    Command::SetMaxSize {
                        width: max_w,
                        height: max_h,
                    },
                )?;
            }
        }
    }

    Ok(cmds)
}

#[repr(C)]
#[derive(Debug, Clone, Copy, Default)]
pub struct ConfigureInput {
    pub serial: u32,
    pub state: u32,
    pub width: i32,
    pub height: i32,
    pub cur_style: u32,
    pub cur_window_rect: RawRect,
    pub cur_client_rect: RawRect,
    pub cur_visible_rect: RawRect,
    pub has_monitor: u32,
    pub monitor_rect: RawRect,
    pub work_rect: RawRect,
    pub work_changed: u32,
    pub work_moved: RawRect,
    // C 쪽 surface->current / surface->window 동기화용 (ack은 wayland_surface.c에서 발생)
    pub current_serial: u32,
    pub current_state: u32,
    pub window_rect: RawRect,
    pub window_state: u32,
    pub window_scale: f64,
    pub window_resizeable: u32,
    pub window_minimized: u32,
    // C `wayland_surface::role_generation` (역할 해제마다 증가)
    pub role_generation: u32,
}

#[repr(C)]
#[derive(Debug, Clone, Copy, Default)]
pub struct ConfigureDecision {
    pub is_restore: u32,
    pub query_min_track: u32,
    pub enter_size_move: u32,
    pub exit_size_move: u32,
    pub has_set_pos: u32,
    pub set_pos_rect: RawRect,
    pub set_pos_flags: u32,
}

/// C가 그사이 역할을 해제했으면(창 숨김 후 재매핑 등, `role_generation` 변경)
/// C가 초기화한 상태를 Rust에서도 초기화한다. 모든 FFI 진입점이 먼저 호출한다.
fn sync_role_generation(st: &mut WinState, role_generation: u32) {
    if st.role_generation != role_generation {
        let _ = step(st, Event::RoleCleared);
        st.role_generation = role_generation;
    }
}

#[repr(C)]
#[derive(Debug, Clone, Copy, Default, PartialEq, Eq)]
pub struct SizeLimitsDecision {
    pub set_min: u32,
    pub min_width: i32,
    pub min_height: i32,
    pub set_max: u32,
    pub max_width: i32,
    pub max_height: i32,
}

impl SizeLimitsDecision {
    fn from_commands(cmds: &[Command]) -> Self {
        let mut dec = Self::default();
        for cmd in cmds {
            match *cmd {
                Command::SetMinSize { width, height } => {
                    dec.set_min = 1;
                    dec.min_width = width;
                    dec.min_height = height;
                }
                Command::SetMaxSize { width, height } => {
                    dec.set_max = 1;
                    dec.max_width = width;
                    dec.max_height = height;
                }
                _ => {}
            }
        }
        dec
    }
}

/// FFI용: `wayland_win_data`가 소유하는 불투명 `WinState` 생성/해제.
#[no_mangle]
pub extern "C" fn winewayland_win_state_new() -> *mut WinState {
    ffi_guard("winewayland_win_state_new", std::ptr::null_mut(), || {
        Box::into_raw(Box::new(WinState::default()))
    })
}

#[no_mangle]
pub unsafe extern "C" fn winewayland_win_state_free(ptr: *mut WinState) {
    ffi_guard("winewayland_win_state_free", (), || {
        if !ptr.is_null() {
            drop(Box::from_raw(ptr));
        }
    });
}

#[no_mangle]
pub unsafe extern "C" fn winewayland_win_state_role_cleared(ptr: *mut WinState) {
    ffi_guard("winewayland_win_state_role_cleared", (), || {
        if let Some(st) = ptr.as_mut() {
            let _ = step(st, Event::RoleCleared);
        }
    });
}

/// `WAYLAND_WindowPosChanged`: Win32 창의 전체화면(모니터를 덮음) 여부를 알린다.
#[no_mangle]
pub unsafe extern "C" fn winewayland_win_state_set_win32_fullscreen(
    ptr: *mut WinState,
    role_generation: u32,
    is_fullscreen: u32,
) {
    ffi_guard("winewayland_win_state_set_win32_fullscreen", (), || {
        if let Some(st) = ptr.as_mut() {
            sync_role_generation(st, role_generation);
            let _ = step(
                st,
                Event::Win32FullscreenChanged {
                    is_fullscreen: is_fullscreen != 0,
                },
            );
        }
    });
}

/// 컴포지터가 주도한 전체화면인지 (C `wayland_win_data_get_config`가 FULLSCREEN 상태 유지에 쓴다).
/// 이 상태의 유일한 원본은 `WinState`다.
#[no_mangle]
pub unsafe extern "C" fn winewayland_win_state_compositor_fullscreen(
    ptr: *mut WinState,
    role_generation: u32,
) -> u32 {
    ffi_guard("winewayland_win_state_compositor_fullscreen", 0, || {
        let Some(st) = ptr.as_mut() else { return 0 };
        sync_role_generation(st, role_generation);
        u32::from(st.compositor_fullscreen)
    })
}

/// C `wayland_surface_config_is_compatible`의 본체 (C는 이 함수를 부르기만 한다).
#[no_mangle]
pub extern "C" fn winewayland_config_is_compatible(
    cfg_state: u32,
    cfg_width: i32,
    cfg_height: i32,
    surface_width: i32,
    surface_height: i32,
    window_state: u32,
) -> i32 {
    ffi_guard("winewayland_config_is_compatible", 0, || {
        let cfg = SurfaceConfig {
            state: cfg_state,
            width: cfg_width,
            height: cfg_height,
            ..Default::default()
        };
        i32::from(config_is_compatible(&cfg, surface_width, surface_height, window_state))
    })
}

#[no_mangle]
pub unsafe extern "C" fn winewayland_win_state_on_configure(
    ptr: *mut WinState,
    input: *const ConfigureInput,
    out: *mut ConfigureDecision,
) -> i32 {
    ffi_guard("winewayland_win_state_on_configure", -1, || {
        let (Some(st), Some(inp), Some(dec)) = (ptr.as_mut(), input.as_ref(), out.as_mut()) else {
            return -1;
        };
        *dec = ConfigureDecision::default();

        sync_role_generation(st, inp.role_generation);

        // wayland_surface.c 쪽 ack 및 window config 동기화
        st.current.serial = inp.current_serial;
        st.current.state = inp.current_state;
        st.window.rect = Win32Rect(inp.window_rect);
        st.window.state = inp.window_state;
        if inp.window_scale > 0.0 {
            st.window.scale = inp.window_scale;
        }
        st.window.resizeable = inp.window_resizeable != 0;
        st.window.minimized = inp.window_minimized != 0;

        let monitor = if inp.has_monitor != 0 {
            Some(MonitorBounds {
                monitor: Win32Rect(inp.monitor_rect),
                work: Win32Rect(inp.work_rect),
            })
        } else {
            None
        };

        let cmds = match step(
            st,
            Event::Configure {
                serial: inp.serial,
                state: inp.state,
                width: inp.width,
                height: inp.height,
                cur_style: inp.cur_style,
                cur_window_rect: Win32Rect(inp.cur_window_rect),
                cur_client_rect: Win32Rect(inp.cur_client_rect),
                cur_visible_rect: Win32Rect(inp.cur_visible_rect),
                monitor,
                work_changed: inp.work_changed != 0,
                work_moved: inp.work_moved,
            },
        ) {
            Ok(c) => c,
            Err(_) => return -1,
        };

        for cmd in cmds {
            match cmd {
                Command::AckAndRestore { .. } => dec.is_restore = 1,
                Command::QueryMinTrack => dec.query_min_track = 1,
                Command::SendEnterSizeMove => dec.enter_size_move = 1,
                Command::SendExitSizeMove => dec.exit_size_move = 1,
                Command::SetRawWindowPos { rect, flags } => {
                    dec.has_set_pos = 1;
                    dec.set_pos_rect = rect.0;
                    dec.set_pos_flags = flags;
                }
                _ => {}
            }
        }
        0
    })
}

#[no_mangle]
pub unsafe extern "C" fn winewayland_win_state_on_after_set_pos(
    ptr: *mut WinState,
    expected_serial: u32,
    live_serial: u32,
    visible_w: i32,
    visible_h: i32,
    content_w: i32,
    content_h: i32,
    processing_processed: u32,
) -> i32 {
    ffi_guard("winewayland_win_state_on_after_set_pos", 0, || {
        let Some(st) = ptr.as_mut() else { return 0 };
        match step(
            st,
            Event::AfterSetRawWindowPos {
                expected_serial,
                live_serial,
                visible_w,
                visible_h,
                content_w,
                content_h,
                processing_processed: processing_processed != 0,
            },
        ) {
            Ok(cmds) if cmds.contains(&Command::ReconfigureAndCommit) => 1,
            _ => 0,
        }
    })
}

/// `WM_GETMINMAXINFO`로 얻은 최소 추적 크기(surface 논리 좌표) 저장.
#[no_mangle]
pub unsafe extern "C" fn winewayland_win_state_set_min_track(
    ptr: *mut WinState,
    role_generation: u32,
    width: i32,
    height: i32,
) {
    ffi_guard("winewayland_win_state_set_min_track", (), || {
        if let Some(st) = ptr.as_mut() {
            sync_role_generation(st, role_generation);
            let _ = step(st, Event::MinTrackUpdated { width, height });
        }
    });
}

/// `wayland_surface_reconfigure_geometry`: 보낼 xdg min/max 크기를 결정한다 (바뀐 값만).
/// 반환: 0 성공, -1 실패 (`out`은 아무것도 보내지 않는 값으로 채워짐).
#[no_mangle]
pub unsafe extern "C" fn winewayland_win_state_size_limits(
    ptr: *mut WinState,
    role_generation: u32,
    geom_w: i32,
    geom_h: i32,
    resizeable: u32,
    out: *mut SizeLimitsDecision,
) -> i32 {
    ffi_guard("winewayland_win_state_size_limits", -1, || {
        let (Some(st), Some(dec)) = (ptr.as_mut(), out.as_mut()) else {
            return -1;
        };
        *dec = SizeLimitsDecision::default();
        sync_role_generation(st, role_generation);
        match step(
            st,
            Event::UpdateSizeLimits {
                geom_w,
                geom_h,
                resizeable: resizeable != 0,
            },
        ) {
            Ok(cmds) => {
                *dec = SizeLimitsDecision::from_commands(&cmds);
                0
            }
            Err(_) => -1,
        }
    })
}

/// `wayland_surface_update_state_toplevel`: 상태 전환 직전 크기 제한을 풀어야 하면
/// `out`에 min/max (0,0) 전송을 채운다. 반환: 0 성공, -1 실패.
#[no_mangle]
pub unsafe extern "C" fn winewayland_win_state_lift_size_limits(
    ptr: *mut WinState,
    role_generation: u32,
    out: *mut SizeLimitsDecision,
) -> i32 {
    ffi_guard("winewayland_win_state_lift_size_limits", -1, || {
        let (Some(st), Some(dec)) = (ptr.as_mut(), out.as_mut()) else {
            return -1;
        };
        *dec = SizeLimitsDecision::default();
        sync_role_generation(st, role_generation);
        match step(st, Event::LiftSizeLimits) {
            Ok(cmds) => {
                *dec = SizeLimitsDecision::from_commands(&cmds);
                0
            }
            Err(_) => -1,
        }
    })
}

#[cfg(test)]
mod tests {
    use super::*;

    fn mon_1080p() -> MonitorBounds {
        MonitorBounds {
            monitor: Win32Rect::new(0, 0, 1920, 1080),
            work: Win32Rect::new(0, 32, 1920, 1080),
        }
    }

    #[test]
    fn scenario_1_fl_studio_borderless_maximize_and_restore() {
        // 테두리 없는 최대화 창이 maximize configure -> unmaximize configure를 거침
        let mut st = WinState::default();
        st.window.resizeable = true;
        let normal = Win32Rect::new(100, 100, 1100, 700);
        st.window.rect = normal;

        let cmds = step(
            &mut st,
            Event::Configure {
                serial: 1,
                state: STATE_MAXIMIZED,
                width: 1920,
                height: 1048,
                cur_style: 0,
                cur_window_rect: normal,
                cur_client_rect: normal,
                cur_visible_rect: normal,
                monitor: Some(mon_1080p()),
                work_changed: false,
                work_moved: RawRect::default(),
            },
        )
        .unwrap();

        assert!(cmds.len() <= MAX_COMMANDS);
        assert_eq!(
            cmds.last(),
            Some(&Command::SetRawWindowPos {
                rect: Win32Rect::new(0, 32, 1920, 1080),
                flags: SWP_FRAMECHANGED
                    | SWP_NOACTIVATE
                    | SWP_NOZORDER
                    | SWP_NOOWNERZORDER
                    | SWP_NOSENDCHANGING,
            })
        );
    }

    #[test]
    fn scenario_2_compositor_fullscreen_enter_and_leave_restores_size() {
        // 컴포지터 전체화면 진입 시 원래 rect 저장 -> 이탈 시 원래 크기 복원
        let mut st = WinState::default();
        let orig = Win32Rect::new(200, 150, 1000, 750);
        st.window.rect = orig;

        let cmds_enter = step(
            &mut st,
            Event::Configure {
                serial: 10,
                state: STATE_FULLSCREEN,
                width: 1920,
                height: 1080,
                cur_style: 0,
                cur_window_rect: orig,
                cur_client_rect: orig,
                cur_visible_rect: orig,
                monitor: Some(mon_1080p()),
                work_changed: false,
                work_moved: RawRect::default(),
            },
        )
        .unwrap();
        assert!(st.compositor_fullscreen);
        assert_eq!(st.unfullscreen_rect, Some(orig));
        assert!(matches!(
            cmds_enter.last(),
            Some(Command::SetRawWindowPos { rect, .. }) if *rect == Win32Rect::new(0, 0, 1920, 1080)
        ));

        // 전체화면 해제 (크기 0x0으로 온 경우 저장된 orig로 복원)
        let cmds_leave = step(
            &mut st,
            Event::Configure {
                serial: 11,
                state: 0,
                width: 0,
                height: 0,
                cur_style: 0,
                cur_window_rect: Win32Rect::new(0, 0, 1920, 1080),
                cur_client_rect: Win32Rect::new(0, 0, 1920, 1080),
                cur_visible_rect: Win32Rect::new(0, 0, 1920, 1080),
                monitor: Some(mon_1080p()),
                work_changed: false,
                work_moved: RawRect::default(),
            },
        )
        .unwrap();
        assert!(!st.compositor_fullscreen);
        assert!(matches!(
            cmds_leave.last(),
            Some(Command::SetRawWindowPos { rect, flags })
                if *rect == orig && (*flags & SWP_NOMOVE) == 0 && (*flags & SWP_NOSIZE) == 0
        ));
    }

    #[test]
    fn scenario_3_fullscreen_back_to_maximized_keeps_frame_overhang() {
        // 최대화(프레임 오버행 포함) -> 전체화면 -> 최대화 복귀 시 오버행 rect 유지
        let mut st = WinState::default();
        let max_overhang = Win32Rect::new(-8, 24, 1928, 1088);
        st.window.rect = max_overhang;
        st.window.state = STATE_MAXIMIZED;
        st.current.state = STATE_MAXIMIZED;

        let _ = step(
            &mut st,
            Event::Configure {
                serial: 20,
                state: STATE_FULLSCREEN,
                width: 1920,
                height: 1080,
                cur_style: WS_MAXIMIZE,
                cur_window_rect: max_overhang,
                cur_client_rect: Win32Rect::new(0, 32, 1920, 1080),
                cur_visible_rect: Win32Rect::new(0, 32, 1920, 1080),
                monitor: Some(mon_1080p()),
                work_changed: false,
                work_moved: RawRect::default(),
            },
        )
        .unwrap();

        let cmds_back = step(
            &mut st,
            Event::Configure {
                serial: 21,
                state: STATE_MAXIMIZED,
                width: 1920,
                height: 1048,
                cur_style: WS_MAXIMIZE,
                cur_window_rect: Win32Rect::new(0, 0, 1920, 1080),
                cur_client_rect: Win32Rect::new(0, 0, 1920, 1080),
                cur_visible_rect: Win32Rect::new(0, 0, 1920, 1080),
                monitor: Some(mon_1080p()),
                work_changed: false,
                work_moved: RawRect::default(),
            },
        )
        .unwrap();
        assert!(matches!(
            cmds_back.last(),
            Some(Command::SetRawWindowPos { rect, .. }) if *rect == max_overhang
        ));
    }

    #[test]
    fn scenario_4_unmaximize_without_size_triggers_sc_restore() {
        // 최대화 상태에서 컴포지터가 state=0, 0x0으로 unmaximize하면 SC_RESTORE로 우회
        let mut st = WinState::default();
        st.window.state = STATE_MAXIMIZED;
        st.current.state = STATE_MAXIMIZED;

        let cmds = step(
            &mut st,
            Event::Configure {
                serial: 30,
                state: 0,
                width: 0,
                height: 0,
                cur_style: WS_MAXIMIZE,
                cur_window_rect: Win32Rect::new(0, 32, 1920, 1080),
                cur_client_rect: Win32Rect::new(0, 32, 1920, 1080),
                cur_visible_rect: Win32Rect::new(0, 32, 1920, 1080),
                monitor: Some(mon_1080p()),
                work_changed: false,
                work_moved: RawRect::default(),
            },
        )
        .unwrap();
        assert_eq!(cmds, vec![Command::AckAndRestore { serial: 30 }]);
        assert_eq!(st.current.serial, 30);
    }

    #[test]
    fn scenario_5_niri_min_max_cache_prevents_configure_loop() {
        // 동일한 min/max 값은 두 번째 호출에서 xdg_toplevel_set_min/max_size를 다시 보내지 않음
        let mut st = WinState::default();
        st.window.resizeable = true;
        st.min_track = (400, 300);

        // 새 toplevel에서는 아직 보낸 적이 없으므로(C의 -1) min과 max(0,0 = 제한 없음)를 모두 보낸다
        let first = step(
            &mut st,
            Event::UpdateSizeLimits {
                geom_w: 800,
                geom_h: 600,
                resizeable: true,
            },
        )
        .unwrap();
        assert_eq!(
            first,
            vec![
                Command::SetMinSize {
                    width: 400,
                    height: 300
                },
                Command::SetMaxSize {
                    width: 0,
                    height: 0
                }
            ]
        );

        let second = step(
            &mut st,
            Event::UpdateSizeLimits {
                geom_w: 900,
                geom_h: 700,
                resizeable: true,
            },
        )
        .unwrap();
        assert!(second.is_empty());
    }

    #[test]
    fn fixed_size_window_limits_and_lift_on_state_change() {
        // 고정 크기 창: min=max=geometry, 상태 전환 시에만 (0,0)으로 풀고 다음 geometry에서 다시 잠금
        let mut st = WinState::default();
        let lock = |st: &mut WinState| {
            step(
                st,
                Event::UpdateSizeLimits {
                    geom_w: 640,
                    geom_h: 480,
                    resizeable: false,
                },
            )
            .unwrap()
        };
        assert_eq!(
            lock(&mut st),
            vec![
                Command::SetMinSize { width: 640, height: 480 },
                Command::SetMaxSize { width: 640, height: 480 }
            ]
        );
        assert!(lock(&mut st).is_empty());

        assert_eq!(
            step(&mut st, Event::LiftSizeLimits).unwrap(),
            vec![
                Command::SetMinSize { width: 0, height: 0 },
                Command::SetMaxSize { width: 0, height: 0 }
            ]
        );
        // 이미 풀려 있으면 다시 보내지 않음 (niri configure 루프 방지)
        assert!(step(&mut st, Event::LiftSizeLimits).unwrap().is_empty());
        assert_eq!(lock(&mut st).len(), 2);
    }

    #[test]
    fn size_limits_ffi_resets_cache_for_new_toplevel() {
        // 역할이 바뀌면(새 xdg_toplevel) 같은 값이라도 다시 보내야 한다
        let ptr = winewayland_win_state_new();
        let mut dec = SizeLimitsDecision::default();

        unsafe { winewayland_win_state_set_min_track(ptr, 1, 400, 300) };
        assert_eq!(unsafe { winewayland_win_state_size_limits(ptr, 1, 800, 600, 1, &mut dec) }, 0);
        assert_eq!(
            dec,
            SizeLimitsDecision {
                set_min: 1,
                min_width: 400,
                min_height: 300,
                set_max: 1,
                max_width: 0,
                max_height: 0
            }
        );
        assert_eq!(unsafe { winewayland_win_state_size_limits(ptr, 1, 800, 600, 1, &mut dec) }, 0);
        assert_eq!(dec, SizeLimitsDecision::default());

        // 숨겼다 다시 매핑: min_track도 초기화되므로 (0,0)부터 다시 보냄
        assert_eq!(unsafe { winewayland_win_state_size_limits(ptr, 2, 800, 600, 1, &mut dec) }, 0);
        assert_eq!((dec.set_min, dec.min_width, dec.set_max), (1, 0, 1));

        unsafe { winewayland_win_state_free(ptr) };
    }

    #[test]
    fn scenario_6_clamped_min_size_unchanged_acks_immediately() {
        // 리사이즈 중 최소 크기에 걸려 크기가 안 변하면 AfterSetRawWindowPos에서 즉시 ack/commit
        let mut st = WinState::default();
        st.window.resizeable = true;
        let cur = Win32Rect::new(100, 100, 500, 400);
        st.window.rect = cur;

        let cmds = step(
            &mut st,
            Event::Configure {
                serial: 40,
                state: STATE_RESIZING,
                width: 300,
                height: 200,
                cur_style: 0,
                cur_window_rect: cur,
                cur_client_rect: cur,
                cur_visible_rect: cur,
                monitor: Some(mon_1080p()),
                work_changed: false,
                work_moved: RawRect::default(),
            },
        )
        .unwrap();
        assert!(cmds.contains(&Command::QueryMinTrack));
        assert!(cmds.contains(&Command::SendEnterSizeMove));
        assert!(matches!(cmds.last(), Some(Command::SetRawWindowPos { .. })));

        // 그사이 다른 configure가 처리됐으면(C processing serial이 바뀜) ack하지 않는다
        let mut nested = st.clone();
        let after = step(
            &mut nested,
            Event::AfterSetRawWindowPos {
                expected_serial: 40,
                live_serial: 41,
                visible_w: 400,
                visible_h: 300,
                content_w: 400,
                content_h: 300,
                processing_processed: true,
            },
        )
        .unwrap();
        assert!(after.is_empty());

        // 앱이 최소 크기(400x300)로 막아 visible 크기가 그대로인 경우
        let after = step(
            &mut st,
            Event::AfterSetRawWindowPos {
                expected_serial: 40,
                live_serial: 40,
                visible_w: 400,
                visible_h: 300,
                content_w: 400,
                content_h: 300,
                processing_processed: true,
            },
        )
        .unwrap();
        assert_eq!(after, vec![Command::ReconfigureAndCommit]);
        assert_eq!(st.current.serial, 40);
    }

    #[test]
    fn surface_mapping_rounds_each_edge_like_c() {
        // C map_rect_to_surface: round(2/1.25)=2, round(803/1.25)=642 -> 640 (폭을 한 번에 반올림하면 641)
        let cfg = WindowConfig {
            scale: 1.25,
            ..Default::default()
        };
        assert_eq!(cfg.map_rect_to_surface(Win32Rect::new(2, 0, 803, 100)), (640, 80));
    }

    #[test]
    fn staying_fullscreen_keeps_app_size_even_if_larger() {
        // C wayland_surface_config_is_compatible: 전체화면 configure는 항상 호환 →
        // 앱이 고집하는 전체화면 크기(컴포지터 크기보다 커도)를 강제로 줄이지 않는다
        let mut st = WinState::default();
        let full = Win32Rect::new(0, 0, 1920, 1080);
        st.window.rect = full;
        st.window.state = STATE_FULLSCREEN;
        st.current.state = STATE_FULLSCREEN;

        let cmds = step(
            &mut st,
            Event::Configure {
                serial: 50,
                state: STATE_FULLSCREEN,
                width: 1920,
                height: 1048,
                cur_style: 0,
                cur_window_rect: full,
                cur_client_rect: full,
                cur_visible_rect: full,
                monitor: Some(mon_1080p()),
                work_changed: false,
                work_moved: RawRect::default(),
            },
        )
        .unwrap();
        match cmds.last() {
            Some(Command::SetRawWindowPos { flags, .. }) => assert_ne!(flags & SWP_NOSIZE, 0),
            other => panic!("unexpected {other:?}"),
        }
    }

    #[test]
    fn win32_unfullscreen_clears_compositor_fullscreen() {
        // 앱이 창을 스스로 줄여 더는 모니터를 덮지 않으면 컴포지터 전체화면 표시를 푼다 (이식 전 window.c 동작)
        let ptr = winewayland_win_state_new();
        let mut dec = ConfigureDecision::default();
        let normal = Win32Rect::new(100, 100, 900, 700);
        let inp = configure_input(2, STATE_FULLSCREEN, 1920, 1080, normal, 1);
        assert_eq!(unsafe { winewayland_win_state_on_configure(ptr, &inp, &mut dec) }, 0);
        assert_eq!(unsafe { winewayland_win_state_compositor_fullscreen(ptr, 1) }, 1);

        unsafe { winewayland_win_state_set_win32_fullscreen(ptr, 1, 1) };
        assert_eq!(unsafe { winewayland_win_state_compositor_fullscreen(ptr, 1) }, 1);
        unsafe { winewayland_win_state_set_win32_fullscreen(ptr, 1, 0) };
        assert_eq!(unsafe { winewayland_win_state_compositor_fullscreen(ptr, 1) }, 0);

        unsafe { winewayland_win_state_free(ptr) };
    }

    #[test]
    fn config_is_compatible_ffi_matches_c_rules() {
        // 전체화면은 항상 호환, 최대화는 상태가 같고 configure 크기 이상이어야 함
        assert_eq!(winewayland_config_is_compatible(STATE_FULLSCREEN, 800, 600, 1920, 1080, 0), 1);
        assert_eq!(winewayland_config_is_compatible(STATE_MAXIMIZED, 800, 600, 800, 600, STATE_MAXIMIZED), 1);
        assert_eq!(winewayland_config_is_compatible(STATE_MAXIMIZED, 800, 600, 799, 600, STATE_MAXIMIZED), 0);
        assert_eq!(winewayland_config_is_compatible(STATE_MAXIMIZED, 800, 600, 800, 600, 0), 0);
        assert_eq!(winewayland_config_is_compatible(0, 800, 600, 100, 100, STATE_MAXIMIZED), 0);
        assert_eq!(winewayland_config_is_compatible(0, 800, 600, 100, 100, 0), 1);
    }

    fn configure_input(serial: u32, state: u32, w: i32, h: i32, win: Win32Rect, role_gen: u32) -> ConfigureInput {
        let mon = mon_1080p();
        ConfigureInput {
            serial,
            state,
            width: w,
            height: h,
            cur_window_rect: win.0,
            cur_client_rect: win.0,
            cur_visible_rect: win.0,
            has_monitor: 1,
            monitor_rect: mon.monitor.0,
            work_rect: mon.work.0,
            window_rect: win.0,
            window_scale: 1.0,
            window_resizeable: 1,
            role_generation: role_gen,
            ..Default::default()
        }
    }

    #[test]
    fn role_cleared_by_c_resets_state_on_next_configure() {
        // 창을 숨겼다 다시 띄우면(C wayland_surface_clear_role → role_generation 증가)
        // C는 compositor_fullscreen·min_track_queried를 초기화하므로 Rust도 같이 초기화해야 한다.
        let ptr = winewayland_win_state_new();
        let st = unsafe { &mut *ptr };
        let normal = Win32Rect::new(100, 100, 900, 700);
        let mut dec = ConfigureDecision::default();

        // 첫 매핑: 최소 크기 조회
        let inp = configure_input(1, 0, 0, 0, normal, 1);
        assert_eq!(unsafe { winewayland_win_state_on_configure(ptr, &inp, &mut dec) }, 0);
        assert_eq!(dec.query_min_track, 1);

        // 컴포지터 주도 전체화면 진입
        let inp = configure_input(2, STATE_FULLSCREEN, 1920, 1080, normal, 1);
        assert_eq!(unsafe { winewayland_win_state_on_configure(ptr, &inp, &mut dec) }, 0);
        assert_eq!(unsafe { winewayland_win_state_compositor_fullscreen(ptr, 1) }, 1);
        assert!(st.min_track_queried);

        // 같은 역할 안에서는 다시 조회하지 않음
        let inp = configure_input(3, STATE_FULLSCREEN, 1920, 1080, normal, 1);
        assert_eq!(unsafe { winewayland_win_state_on_configure(ptr, &inp, &mut dec) }, 0);
        assert_eq!(dec.query_min_track, 0);

        // 트레이로 숨겼다가 다시 매핑: C가 역할을 해제해 세대가 바뀜.
        // 첫 configure(크기 미지정)에서 최소 크기를 다시 묻고, 예전 전체화면 복귀 이동은 없어야 한다.
        let inp = configure_input(1, 0, 0, 0, normal, 3);
        assert_eq!(unsafe { winewayland_win_state_on_configure(ptr, &inp, &mut dec) }, 0);
        assert_eq!(dec.query_min_track, 1);
        assert_eq!(unsafe { winewayland_win_state_compositor_fullscreen(ptr, 3) }, 0);
        assert_eq!(dec.is_restore, 0);
        assert_eq!(dec.has_set_pos, 1);
        assert_ne!(dec.set_pos_flags & SWP_NOMOVE, 0);
        assert!(st.unfullscreen_rect.is_none());

        unsafe { winewayland_win_state_free(ptr) };
    }
}
