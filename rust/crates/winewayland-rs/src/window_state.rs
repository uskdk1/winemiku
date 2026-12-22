//! `winewayland.drv` 크기·전체화면·최대화 상태 머신.
//!
//! surface 의 configure 상태(pending → requested → processing → current), 컴포지터 주도 전체화면,
//! 최소 추적 크기, 보낸 min/max 크기를 `WinState` 가 갖는다. C 에는 복사본이 없다.
//!
//! 규약:
//! - `WinState`는 `wayland_surface`가 소유하며 `win_data_mutex` 아래에서만 호출된다.
//! - `SetRawWindowPos`는 재진입 배리어이므로 항상 명령 배치의 마지막 명령으로 발행된다.
//!   이후 크기 불변 ack/commit 판단은 `AfterSetRawWindowPos` 이벤트의 다음 `step()`에서 수행한다.
//! - 고정 명령 배열(`MAX_COMMANDS = 16`)을 초과하면 조용히 자르지 않고 에러를 반환한다.

use crate::geom::{clamp_rect_to_monitor, RawRect, Win32Rect};
use crate::policy::{SWP_NOACTIVATE, WS_MAXIMIZE};
use crate::toplevel::{plan_state_sync, StateSync};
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
pub const SWP_FRAMECHANGED: u32 = 0x0020;
pub const SWP_NOOWNERZORDER: u32 = 0x0200;
pub const SWP_NOSENDCHANGING: u32 = 0x0400;

/// 최대화(전체화면은 아님): 창은 모니터가 아니라 작업 영역에 맞추고, 그 밖으로 나간 프레임은 잘라 낸다.
pub fn fills_work_area(state: u32) -> bool {
    state & (STATE_MAXIMIZED | STATE_FULLSCREEN) == STATE_MAXIMIZED
}

pub const MAX_COMMANDS: usize = 16;

/// configure 한 단계의 내용 (C `struct wayland_rs_config`).
#[repr(C)]
#[derive(Debug, Clone, Copy, Default, PartialEq, Eq)]
pub struct SurfaceConfig {
    pub serial: u32,
    pub state: u32,
    pub width: i32,
    pub height: i32,
    pub processed: u32,
}

/// C 가 읽는 세 단계의 값 (C `struct wayland_rs_configs`).
#[repr(C)]
#[derive(Debug, Clone, Copy, Default, PartialEq, Eq)]
pub struct Configs {
    pub requested: SurfaceConfig,
    pub processing: SurfaceConfig,
    pub current: SurfaceConfig,
}

#[repr(C)]
#[derive(Debug, Clone, Copy, Default, PartialEq, Eq)]
pub struct SurfaceConfigureDecision {
    /// 창 스레드에 `WM_WAYLAND_CONFIGURE` 를 보낸다
    pub post: u32,
    /// 첫 configure: 그동안 못 내보낸 창 내용을 내보낸다
    pub initial: u32,
}

#[repr(C)]
#[derive(Debug, Clone, Copy, Default, PartialEq, Eq)]
pub struct CommitAck {
    /// 지금 크기로 내용을 보여 줄 수 있다
    pub ready: u32,
    /// 0 이 아니면 이 serial 을 `xdg_surface_ack_configure` 한다
    pub ack_serial: u32,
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
    fn valid_scale(&self) -> f64 {
        if self.scale > 0.0 { self.scale } else { 1.0 }
    }

    fn map_from_surface(&self, w: i32, h: i32) -> (i32, i32) {
        let s = self.valid_scale();
        ((w as f64 * s).round() as i32, (h as f64 * s).round() as i32)
    }

    /// C `map_rect_to_surface`와 같게 각 변을 따로 반올림한 뒤 폭·높이를 구한다.
    /// (폭을 한 번에 반올림하면 분수 배율에서 1px 어긋나 `cw == width` 같은 정확 비교가 달라진다)
    fn map_rect_to_surface(&self, r: Win32Rect) -> (i32, i32) {
        let s = self.valid_scale();
        let map = |v: i32| (v as f64 / s).round() as i32;
        (map(r.0.right) - map(r.0.left), map(r.0.bottom) - map(r.0.top))
    }
}

#[derive(Debug, Clone, Copy, Default, PartialEq, Eq)]
pub struct MonitorBounds {
    pub monitor: Win32Rect,
    pub work: Win32Rect,
}

/// surface 하나의 크기·전체화면 상태.
#[derive(Debug, Clone, Default)]
pub struct WinState {
    /// xdg_toplevel.configure 로 받았고 xdg_surface.configure 를 기다리는 값
    pub pending: SurfaceConfig,
    /// 도착했고 창 스레드가 아직 처리하지 않은 값
    pub requested: SurfaceConfig,
    /// 창에 적용 중인 값 (ack 전)
    pub processing: SurfaceConfig,
    /// 마지막으로 ack 한 값
    pub current: SurfaceConfig,

    pub compositor_fullscreen: bool,
    pub unfullscreen_rect: Option<Win32Rect>,
    pub resizing: bool,

    pub min_track: (i32, i32),
    pub min_track_queried: bool,

    // 마지막으로 xdg_toplevel에 보낸 min/max 크기 캐시 (niri configure 루프 방지)
    // `None` = 이 toplevel에 아직 보낸 적 없음
    pub sent_min: Option<(i32, i32)>,
    pub sent_max: Option<(i32, i32)>,

    // SetRawWindowPos 배리어 직전 스냅샷 (AfterSetRawWindowPos에서 크기 불변 ack 판정용)
    pub prev_visible_size: (i32, i32),
}

#[derive(Debug, Clone, Copy)]
pub enum Event {
    /// 창 스레드가 `requested` 를 처리한다 (`wayland_configure_window`).
    /// `monitor`와 `work_moved`는 C 전처리(`wayland_learn_work_area`) 이후의 최신 값.
    Configure {
        /// C `surface->window` 의 지금 값
        window: WindowConfig,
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
    /// `expected_serial`은 이 배리어를 낸 configure의 serial. 앱이 `WM_GETMINMAXINFO` 등을 처리하며
    /// 메시지 루프를 돌아 그사이 다른 configure가 처리됐으면 `processing` 의 serial 이 달라지므로
    /// ack하지 않는다. 여기서는 판정만 한다: 값을 옮기고 ack 하는 것은 `ack_for_commit` 이다.
    AfterSetRawWindowPos {
        expected_serial: u32,
        visible_w: i32,
        visible_h: i32,
        content_w: i32,
        content_h: i32,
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

/// 상태 전이 함수: 이벤트를 받아 상태를 바꾸고, C 가 실행할 명령을 돌려준다.
pub fn step(state: &mut WinState, ev: Event) -> Result<Vec<Command>, StepError> {
    let mut cmds = Vec::new();

    match ev {
        Event::RoleCleared => {
            *state = WinState::default();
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
            window,
            cur_style,
            cur_window_rect,
            cur_client_rect,
            cur_visible_rect,
            monitor,
            work_changed,
            work_moved,
        } => {
            if state.requested.serial == 0 {
                return Ok(cmds);
            }

            state.processing = std::mem::take(&mut state.requested);
            let SurfaceConfig { serial, state: cfg_state, width: raw_w, height: raw_h, .. } = state.processing;

            // 1. 컴포지터 주도 전체화면 진입 감지
            if (cfg_state & STATE_FULLSCREEN) != 0
                && !state.compositor_fullscreen
                && (state.current.state & STATE_FULLSCREEN) == 0
                && (window.state & STATE_FULLSCREEN) == 0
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

            let (surf_w, surf_h) = window.map_rect_to_surface(window.rect);
            let mut refit = false;

            if (cfg_state & STATE_FULLSCREEN) != 0
                && (window.state & STATE_FULLSCREEN) != 0
                && config_is_compatible(&state.processing, surf_w, surf_h, window.state)
            {
                flags |= SWP_NOSIZE;
            } else if fills_work_area(cfg_state)
                && (window.state & STATE_MAXIMIZED) != 0
            {
                let (cw, ch) = window.map_rect_to_surface(cur_client_rect);
                let vis_surf = monitor
                    .map(|m| m.work.0.intersect(cur_window_rect.0))
                    .filter(|v| !v.is_empty())
                    .map(|v| window.map_rect_to_surface(Win32Rect(v)))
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
            let mut restoring = window.rect.0.left <= -32000
                && window.rect.0.top <= -32000
                && window.minimized;
            if !restoring
                && cfg_state == 0
                && width == 0
                && height == 0
                && ((window.state & STATE_MAXIMIZED) != 0
                    || (leaving_fullscreen && (cur_style & WS_MAXIMIZE) != 0))
                && !window.minimized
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
                let (win_w, win_h) = window.map_from_surface(width, height);
                let mut r = Win32Rect::new(0, 0, win_w, win_h);
                if (cfg_state & STATE_FULLSCREEN) != 0
                    && monitor.is_some()
                    && ((flags & SWP_NOSIZE) == 0 || state.compositor_fullscreen)
                {
                    let mon = monitor.unwrap().monitor;
                    r = r.offset(mon.0.left, mon.0.top);
                    move_win = true;
                } else if (cfg_state & STATE_MAXIMIZED) != 0
                    && (window.state & STATE_MAXIMIZED) == 0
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
            let query_min_track = window.resizeable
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
            state.prev_visible_size = (
                cur_visible_rect.0.right - cur_visible_rect.0.left,
                cur_visible_rect.0.bottom - cur_visible_rect.0.top,
            );

            // 배리어 명령은 항상 배치의 마지막!
            push_cmd(&mut cmds, Command::SetRawWindowPos { rect, flags })?;
        }

        Event::AfterSetRawWindowPos {
            expected_serial,
            visible_w,
            visible_h,
            content_w,
            content_h,
        } => {
            let (prev_w, prev_h) = state.prev_visible_size;
            if expected_serial != 0
                && state.processing.serial == expected_serial
                && state.processing.processed != 0
                && visible_w == prev_w
                && visible_h == prev_h
                && content_w == prev_w
                && content_h == prev_h
            {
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
            if geom_w <= 0 || geom_h <= 0 {
                return Ok(cmds);
            }
            let (min_w, min_h) = if resizeable {
                state.min_track
            } else {
                (geom_w, geom_h)
            };
            let (max_w, max_h) = if resizeable {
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

impl WinState {
    /// xdg_toplevel.configure: serial 이 오는 xdg_surface.configure 까지 보관한다.
    pub fn toplevel_configure(&mut self, width: i32, height: i32, state: u32) {
        self.pending.width = width;
        self.pending.height = height;
        self.pending.state = state;
    }

    /// xdg_surface.configure: pending 을 requested 로 넘긴다.
    pub fn surface_configure(&mut self, serial: u32) -> SurfaceConfigureDecision {
        // 앞의 requested 가 처리 전이면 메시지를 이미 보냈다
        let decision = SurfaceConfigureDecision {
            post: u32::from(self.requested.serial == 0),
            initial: u32::from(self.current.serial == 0),
        };
        self.pending.serial = serial;
        self.requested = std::mem::take(&mut self.pending);
        decision
    }

    /// layer surface 는 크기를 우리가 정하므로 처리할 것이 없다. 첫 configure 면 true.
    pub fn layer_configure(&mut self, serial: u32) -> bool {
        let initial = self.current.serial == 0;
        self.current.serial = serial;
        initial
    }

    /// configure 절차가 없는 subsurface: 다시 배치해야 함을 표시한다.
    pub fn mark_updated(&mut self) {
        self.processing.serial = 1;
        self.processing.processed = 1;
    }

    /// 창에 적용을 마쳤고 아직 내보내지 않은 configure 가 있는지.
    pub fn has_update(&self) -> bool {
        self.processing.serial != 0 && self.processing.processed != 0
    }

    pub fn consume_update(&mut self) {
        self.processing = SurfaceConfig::default();
    }

    /// 지금 크기(surface 좌표)의 내용을 내보내기 전에 어느 configure 를 ack 할지 정한다.
    pub fn ack_for_commit(&mut self, surface_w: i32, surface_h: i32, window_state: u32) -> CommitAck {
        let fits = |c: &SurfaceConfig| config_is_compatible(c, surface_w, surface_h, window_state);
        if self.has_update() && fits(&self.processing) {
            self.current = std::mem::take(&mut self.processing);
        } else if self.current.serial == 0 && self.requested.serial != 0 && fits(&self.requested) {
            // 메시지 루프를 거치지 않고 그리는 창(일부 스플래시)은 첫 configure 를 바로 쓴다
            self.current = std::mem::take(&mut self.requested);
        } else {
            let ready = self.current.serial != 0 && fits(&self.current);
            return CommitAck { ready: u32::from(ready), ack_serial: 0 };
        }
        CommitAck { ready: 1, ack_serial: self.current.serial }
    }

    /// 창이 원하는 xdg_toplevel 상태를 컴포지터에 보낼 요청으로 바꾼다.
    /// 처리 중인 configure 가 있으면 요청 대신 처리됨 표시만 한다.
    pub fn plan_state_sync(
        &mut self,
        window_state: u32,
        minimized: bool,
    ) -> Result<(StateSync, SizeLimitsDecision), StepError> {
        let processing_config = self.processing.serial != 0 && self.processing.processed == 0;
        let sync = plan_state_sync(processing_config, window_state, self.current.state, minimized);
        if sync.mark_processed != 0 {
            self.processing.processed = 1;
        }
        let limits = if sync.lift_size_limits != 0 {
            SizeLimitsDecision::from_commands(&step(self, Event::LiftSizeLimits)?)
        } else {
            SizeLimitsDecision::default()
        };
        Ok((sync, limits))
    }
}

#[repr(C)]
#[derive(Debug, Clone, Copy, Default)]
pub struct ConfigureInput {
    pub cur_style: u32,
    pub cur_window_rect: RawRect,
    pub cur_client_rect: RawRect,
    pub cur_visible_rect: RawRect,
    pub has_monitor: u32,
    pub monitor_rect: RawRect,
    pub work_rect: RawRect,
    pub work_changed: u32,
    pub work_moved: RawRect,
    // C `surface->window`
    pub window_rect: RawRect,
    pub window_state: u32,
    pub window_scale: f64,
    pub window_resizeable: u32,
    pub window_minimized: u32,
}

#[repr(C)]
#[derive(Debug, Clone, Copy, Default)]
pub struct ConfigureDecision {
    /// 0 이면 처리할 configure 가 없다 (나머지 필드는 의미 없음)
    pub has_config: u32,
    pub config: SurfaceConfig,
    /// 0 이 아니면 이 serial 을 바로 ack 하고 `SC_RESTORE` 를 보낸다
    pub restore_ack_serial: u32,
    pub query_min_track: u32,
    pub enter_size_move: u32,
    pub exit_size_move: u32,
    pub has_set_pos: u32,
    pub set_pos_rect: RawRect,
    pub set_pos_flags: u32,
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

/// 널이 아니면 상태에 `f` 를 적용한다. 널이거나 패닉이면 `fallback`.
unsafe fn with_state<R: Copy>(ptr: *mut WinState, name: &str, fallback: R, f: impl FnOnce(&mut WinState) -> R) -> R {
    ffi_guard(name, fallback, || ptr.as_mut().map_or(fallback, f))
}

/// `wayland_surface`가 소유하는 불투명 `WinState` 생성/해제.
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
    with_state(ptr, "winewayland_win_state_role_cleared", (), |st| {
        let _ = step(st, Event::RoleCleared);
    })
}

#[no_mangle]
pub unsafe extern "C" fn winewayland_win_state_configs(ptr: *mut WinState, out: *mut Configs) {
    let configs = with_state(ptr, "winewayland_win_state_configs", Configs::default(), |st| Configs {
        requested: st.requested,
        processing: st.processing,
        current: st.current,
    });
    if let Some(out) = out.as_mut() {
        *out = configs;
    }
}

#[no_mangle]
pub unsafe extern "C" fn winewayland_win_state_toplevel_configure(
    ptr: *mut WinState,
    width: i32,
    height: i32,
    state: u32,
) {
    with_state(ptr, "winewayland_win_state_toplevel_configure", (), |st| {
        st.toplevel_configure(width, height, state)
    })
}

#[no_mangle]
pub unsafe extern "C" fn winewayland_win_state_surface_configure(
    ptr: *mut WinState,
    serial: u32,
) -> SurfaceConfigureDecision {
    with_state(ptr, "winewayland_win_state_surface_configure", SurfaceConfigureDecision::default(), |st| {
        st.surface_configure(serial)
    })
}

#[no_mangle]
pub unsafe extern "C" fn winewayland_win_state_layer_configure(ptr: *mut WinState, serial: u32) -> u32 {
    with_state(ptr, "winewayland_win_state_layer_configure", 0, |st| u32::from(st.layer_configure(serial)))
}

#[no_mangle]
pub unsafe extern "C" fn winewayland_win_state_mark_updated(ptr: *mut WinState) {
    with_state(ptr, "winewayland_win_state_mark_updated", (), |st| st.mark_updated())
}

#[no_mangle]
pub unsafe extern "C" fn winewayland_win_state_has_update(ptr: *mut WinState) -> u32 {
    with_state(ptr, "winewayland_win_state_has_update", 0, |st| u32::from(st.has_update()))
}

#[no_mangle]
pub unsafe extern "C" fn winewayland_win_state_consume_update(ptr: *mut WinState) {
    with_state(ptr, "winewayland_win_state_consume_update", (), |st| st.consume_update())
}

#[no_mangle]
pub unsafe extern "C" fn winewayland_win_state_ack_for_commit(
    ptr: *mut WinState,
    surface_width: i32,
    surface_height: i32,
    window_state: u32,
) -> CommitAck {
    with_state(ptr, "winewayland_win_state_ack_for_commit", CommitAck::default(), |st| {
        st.ack_for_commit(surface_width, surface_height, window_state)
    })
}

/// 크기 제한을 풀어야 하면 `limits` 에 min/max (0,0) 전송이 채워진다.
#[no_mangle]
pub unsafe extern "C" fn winewayland_win_state_plan_state_sync(
    ptr: *mut WinState,
    window_state: u32,
    minimized: u32,
    limits: *mut SizeLimitsDecision,
) -> StateSync {
    let none = (StateSync::default(), SizeLimitsDecision::default());
    let (sync, lift) = with_state(ptr, "winewayland_win_state_plan_state_sync", none, |st| {
        st.plan_state_sync(window_state, minimized != 0).unwrap_or(none)
    });
    if let Some(limits) = limits.as_mut() {
        *limits = lift;
    }
    sync
}

/// `WAYLAND_WindowPosChanged`: Win32 창의 전체화면(모니터를 덮음) 여부를 알린다.
#[no_mangle]
pub unsafe extern "C" fn winewayland_win_state_set_win32_fullscreen(ptr: *mut WinState, is_fullscreen: u32) {
    with_state(ptr, "winewayland_win_state_set_win32_fullscreen", (), |st| {
        let _ = step(st, Event::Win32FullscreenChanged { is_fullscreen: is_fullscreen != 0 });
    })
}

/// 컴포지터가 주도한 전체화면인지 (C `wayland_win_data_get_config`가 FULLSCREEN 상태 유지에 쓴다).
#[no_mangle]
pub unsafe extern "C" fn winewayland_win_state_compositor_fullscreen(ptr: *mut WinState) -> u32 {
    with_state(ptr, "winewayland_win_state_compositor_fullscreen", 0, |st| {
        u32::from(st.compositor_fullscreen)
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
        if st.requested.serial == 0 {
            return 0;
        }
        dec.has_config = 1;
        dec.config = st.requested;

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
                window: WindowConfig {
                    rect: Win32Rect(inp.window_rect),
                    state: inp.window_state,
                    scale: inp.window_scale,
                    resizeable: inp.window_resizeable != 0,
                    minimized: inp.window_minimized != 0,
                },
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
                Command::AckAndRestore { serial } => dec.restore_ack_serial = serial,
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

/// `fills_work_area` 의 C 진입점. `state` 는 `enum wayland_surface_config_state`.
#[no_mangle]
pub extern "C" fn winewayland_config_fills_work_area(state: u32) -> i32 {
    i32::from(fills_work_area(state))
}

/// 1 이면 C 는 `wayland_surface_reconfigure` 후 커밋한다.
#[no_mangle]
pub unsafe extern "C" fn winewayland_win_state_on_after_set_pos(
    ptr: *mut WinState,
    expected_serial: u32,
    visible_w: i32,
    visible_h: i32,
    content_w: i32,
    content_h: i32,
) -> i32 {
    with_state(ptr, "winewayland_win_state_on_after_set_pos", 0, |st| {
        let event = Event::AfterSetRawWindowPos { expected_serial, visible_w, visible_h, content_w, content_h };
        i32::from(matches!(step(st, event), Ok(cmds) if cmds.contains(&Command::ReconfigureAndCommit)))
    })
}

/// `WM_GETMINMAXINFO`로 얻은 최소 추적 크기(surface 논리 좌표) 저장.
#[no_mangle]
pub unsafe extern "C" fn winewayland_win_state_set_min_track(ptr: *mut WinState, width: i32, height: i32) {
    with_state(ptr, "winewayland_win_state_set_min_track", (), |st| {
        let _ = step(st, Event::MinTrackUpdated { width, height });
    })
}

/// `wayland_surface_reconfigure_geometry`: 보낼 xdg min/max 크기를 결정한다 (바뀐 값만).
/// 반환: 0 성공, -1 실패 (`out`은 아무것도 보내지 않는 값으로 채워짐).
#[no_mangle]
pub unsafe extern "C" fn winewayland_win_state_size_limits(
    ptr: *mut WinState,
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
        let event = Event::UpdateSizeLimits { geom_w, geom_h, resizeable: resizeable != 0 };
        match step(st, event) {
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

    fn window(rect: Win32Rect, state: u32, resizeable: bool) -> WindowConfig {
        WindowConfig { rect, state, scale: 1.0, resizeable, minimized: false }
    }

    /// 컴포지터의 xdg_toplevel.configure + xdg_surface.configure
    fn request(st: &mut WinState, serial: u32, state: u32, width: i32, height: i32) {
        st.toplevel_configure(width, height, state);
        st.surface_configure(serial);
    }

    /// 창 스레드의 처리. 창의 window/client/visible rect 는 `cur` 로 둔다.
    fn configure(st: &mut WinState, window: WindowConfig, cur_style: u32, cur: Win32Rect) -> Vec<Command> {
        configure_with_client(st, window, cur_style, cur, cur)
    }

    fn configure_with_client(
        st: &mut WinState,
        window: WindowConfig,
        cur_style: u32,
        cur: Win32Rect,
        client: Win32Rect,
    ) -> Vec<Command> {
        step(
            st,
            Event::Configure {
                window,
                cur_style,
                cur_window_rect: cur,
                cur_client_rect: client,
                cur_visible_rect: client,
                monitor: Some(mon_1080p()),
                work_changed: false,
                work_moved: RawRect::default(),
            },
        )
        .unwrap()
    }

    #[test]
    fn scenario_1_fl_studio_borderless_maximize_and_restore() {
        // 테두리 없는 최대화 창이 maximize configure -> unmaximize configure를 거침
        let mut st = WinState::default();
        let normal = Win32Rect::new(100, 100, 1100, 700);

        request(&mut st, 1, STATE_MAXIMIZED, 1920, 1048);
        let cmds = configure(&mut st, window(normal, 0, true), 0, normal);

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

        request(&mut st, 10, STATE_FULLSCREEN, 1920, 1080);
        let cmds_enter = configure(&mut st, window(orig, 0, false), 0, orig);
        assert!(st.compositor_fullscreen);
        assert_eq!(st.unfullscreen_rect, Some(orig));
        assert!(matches!(
            cmds_enter.last(),
            Some(Command::SetRawWindowPos { rect, .. }) if *rect == Win32Rect::new(0, 0, 1920, 1080)
        ));

        // 전체화면 해제 (크기 0x0으로 온 경우 저장된 orig로 복원)
        let full = Win32Rect::new(0, 0, 1920, 1080);
        request(&mut st, 11, 0, 0, 0);
        let cmds_leave = configure(&mut st, window(orig, 0, false), 0, full);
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
        let max_window = window(max_overhang, STATE_MAXIMIZED, false);
        st.current.state = STATE_MAXIMIZED;

        request(&mut st, 20, STATE_FULLSCREEN, 1920, 1080);
        let client = Win32Rect::new(0, 32, 1920, 1080);
        configure_with_client(&mut st, max_window, WS_MAXIMIZE, max_overhang, client);

        request(&mut st, 21, STATE_MAXIMIZED, 1920, 1048);
        let cmds_back = configure(&mut st, max_window, WS_MAXIMIZE, Win32Rect::new(0, 0, 1920, 1080));
        assert!(matches!(
            cmds_back.last(),
            Some(Command::SetRawWindowPos { rect, .. }) if *rect == max_overhang
        ));
    }

    #[test]
    fn scenario_4_unmaximize_without_size_triggers_sc_restore() {
        // 최대화 상태에서 컴포지터가 state=0, 0x0으로 unmaximize하면 SC_RESTORE로 우회
        let mut st = WinState::default();
        st.current.state = STATE_MAXIMIZED;

        request(&mut st, 30, 0, 0, 0);
        let work = Win32Rect::new(0, 32, 1920, 1080);
        let max_window = window(Win32Rect::default(), STATE_MAXIMIZED, false);
        let cmds = configure(&mut st, max_window, WS_MAXIMIZE, work);
        assert_eq!(cmds, vec![Command::AckAndRestore { serial: 30 }]);
        assert_eq!(st.current.serial, 30);
        assert_eq!(st.processing, SurfaceConfig::default());
    }

    #[test]
    fn scenario_5_niri_min_max_cache_prevents_configure_loop() {
        // 동일한 min/max 값은 두 번째 호출에서 xdg_toplevel_set_min/max_size를 다시 보내지 않음
        let mut st = WinState::default();
        st.min_track = (400, 300);

        // 새 toplevel에서는 아직 보낸 적이 없으므로 min과 max(0,0 = 제한 없음)를 모두 보낸다
        let update = |st: &mut WinState, geom_w, geom_h| {
            step(st, Event::UpdateSizeLimits { geom_w, geom_h, resizeable: true }).unwrap()
        };
        assert_eq!(
            update(&mut st, 800, 600),
            vec![
                Command::SetMinSize { width: 400, height: 300 },
                Command::SetMaxSize { width: 0, height: 0 }
            ]
        );
        assert!(update(&mut st, 900, 700).is_empty());
    }

    #[test]
    fn fixed_size_window_limits_and_lift_on_state_change() {
        // 고정 크기 창: min=max=geometry, 상태 전환 시에만 (0,0)으로 풀고 다음 geometry에서 다시 잠금
        let mut st = WinState::default();
        let lock = |st: &mut WinState| {
            step(st, Event::UpdateSizeLimits { geom_w: 640, geom_h: 480, resizeable: false }).unwrap()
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
    fn scenario_6_clamped_min_size_unchanged_acks_immediately() {
        // 리사이즈 중 최소 크기에 걸려 크기가 안 변하면 AfterSetRawWindowPos에서 즉시 ack/commit
        let mut st = WinState::default();
        let cur = Win32Rect::new(100, 100, 500, 400);

        request(&mut st, 40, STATE_RESIZING, 300, 200);
        let cmds = configure(&mut st, window(cur, 0, true), 0, cur);
        assert!(cmds.contains(&Command::QueryMinTrack));
        assert!(cmds.contains(&Command::SendEnterSizeMove));
        assert!(matches!(cmds.last(), Some(Command::SetRawWindowPos { .. })));

        let after = Event::AfterSetRawWindowPos {
            expected_serial: 40,
            visible_w: 400,
            visible_h: 300,
            content_w: 400,
            content_h: 300,
        };
        // WindowPosChanged 를 거치지 않아 아직 처리됨 표시가 없으면 ack하지 않는다
        assert!(step(&mut st.clone(), after).unwrap().is_empty());
        st.plan_state_sync(0, false).unwrap();

        // 그사이 다른 configure가 처리됐으면(processing serial이 바뀜) ack하지 않는다
        let mut nested = st.clone();
        request(&mut nested, 41, STATE_RESIZING, 300, 200);
        configure(&mut nested, window(cur, 0, true), 0, cur);
        nested.plan_state_sync(0, false).unwrap();
        assert!(step(&mut nested, after).unwrap().is_empty());

        // 앱이 최소 크기(400x300)로 막아 visible 크기가 그대로인 경우. 판정만 하고 값은 그대로 둔다
        assert_eq!(step(&mut st, after).unwrap(), vec![Command::ReconfigureAndCommit]);
        assert_eq!((st.processing.serial, st.current.serial), (40, 0));
        assert_eq!(st.ack_for_commit(400, 300, 0), CommitAck { ready: 1, ack_serial: 40 });
        assert_eq!((st.processing.serial, st.current.serial), (0, 40));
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
        // 전체화면 configure는 항상 호환 →
        // 앱이 고집하는 전체화면 크기(컴포지터 크기보다 커도)를 강제로 줄이지 않는다
        let mut st = WinState::default();
        let full = Win32Rect::new(0, 0, 1920, 1080);
        st.current.state = STATE_FULLSCREEN;

        request(&mut st, 50, STATE_FULLSCREEN, 1920, 1048);
        let cmds = configure(&mut st, window(full, STATE_FULLSCREEN, false), 0, full);
        match cmds.last() {
            Some(Command::SetRawWindowPos { flags, .. }) => assert_ne!(flags & SWP_NOSIZE, 0),
            other => panic!("unexpected {other:?}"),
        }
    }

    #[test]
    fn ffi_struct_sizes_match_c_header() {
        // winewayland_rs.h 의 C_ASSERT 와 같은 값
        assert_eq!(std::mem::size_of::<Configs>(), 60);
        assert_eq!(std::mem::size_of::<ConfigureInput>(), 144);
        assert_eq!(std::mem::size_of::<ConfigureDecision>(), 64);
    }

    #[test]
    fn surface_configure_posts_once_until_handled() {
        let mut st = WinState::default();
        // serial 이 오기 전의 xdg_toplevel.configure 는 requested 를 바꾸지 않는다
        st.toplevel_configure(800, 600, STATE_MAXIMIZED);
        assert_eq!(st.requested, SurfaceConfig::default());

        assert_eq!(st.surface_configure(1), SurfaceConfigureDecision { post: 1, initial: 1 });
        assert_eq!(st.pending, SurfaceConfig::default());
        st.toplevel_configure(900, 700, 0);
        assert_eq!(st.surface_configure(2), SurfaceConfigureDecision { post: 0, initial: 1 });
        assert_eq!(
            st.requested,
            SurfaceConfig { serial: 2, state: 0, width: 900, height: 700, processed: 0 }
        );

        st.current.serial = 2;
        st.requested = SurfaceConfig::default();
        assert_eq!(st.surface_configure(3), SurfaceConfigureDecision { post: 1, initial: 0 });
    }

    #[test]
    fn ack_for_commit_picks_processed_then_initial_then_current() {
        let mut st = WinState::default();
        let none = CommitAck { ready: 0, ack_serial: 0 };
        // configure 가 하나도 없으면 내보낼 수 없다
        assert_eq!(st.ack_for_commit(800, 600, 0), none);

        // 첫 configure 는 창 스레드를 기다리지 않는다 (스플래시 창)
        request(&mut st, 1, 0, 800, 600);
        assert_eq!(st.ack_for_commit(800, 600, 0), CommitAck { ready: 1, ack_serial: 1 });
        assert_eq!((st.requested.serial, st.current.serial), (0, 1));
        assert_eq!(st.ack_for_commit(800, 600, 0), CommitAck { ready: 1, ack_serial: 0 });

        // ack 한 뒤의 requested 는 처리될 때까지 기다린다
        request(&mut st, 2, STATE_MAXIMIZED, 1920, 1048);
        assert_eq!(st.ack_for_commit(800, 600, 0), CommitAck { ready: 1, ack_serial: 0 });

        // 처리 중이지만 처리됨 표시 전, 그리고 크기가 모자란 동안은 ack 하지 않는다
        st.processing = std::mem::take(&mut st.requested);
        assert_eq!(st.ack_for_commit(1920, 1048, STATE_MAXIMIZED), none);
        st.processing.processed = 1;
        assert_eq!(st.ack_for_commit(1919, 1048, STATE_MAXIMIZED), none);
        assert_eq!(st.ack_for_commit(1920, 1048, STATE_MAXIMIZED), CommitAck { ready: 1, ack_serial: 2 });
        assert_eq!((st.processing.serial, st.current.serial), (0, 2));
    }

    #[test]
    fn subsurface_update_and_layer_configure() {
        let mut st = WinState::default();
        assert!(!st.has_update());
        st.mark_updated();
        assert!(st.has_update());
        st.consume_update();
        assert!(!st.has_update());

        assert!(st.layer_configure(7));
        assert!(!st.layer_configure(8));
        assert_eq!(st.current.serial, 8);
    }

    #[test]
    fn plan_state_sync_marks_processing_config_instead_of_requesting() {
        let mut st = WinState::default();
        request(&mut st, 1, 0, 800, 600);
        st.processing = std::mem::take(&mut st.requested);

        let (sync, limits) = st.plan_state_sync(STATE_MAXIMIZED, false).unwrap();
        assert_eq!((sync.set_maximized, st.processing.processed), (0, 1));
        assert_eq!(limits, SizeLimitsDecision::default());

        // 처리됨 표시 뒤에는 요청한다. 보낸 제한이 없어도 (0,0) 으로 먼저 푼다
        let (sync, limits) = st.plan_state_sync(STATE_MAXIMIZED, false).unwrap();
        assert_eq!(sync.set_maximized, 1);
        assert_eq!((limits.set_min, limits.set_max, limits.max_width), (1, 1, 0));
    }

    #[test]
    fn only_maximized_without_fullscreen_fills_work_area() {
        assert!(fills_work_area(STATE_MAXIMIZED));
        assert!(fills_work_area(STATE_MAXIMIZED | STATE_RESIZING | STATE_TILED));
        assert!(!fills_work_area(STATE_MAXIMIZED | STATE_FULLSCREEN));
        assert!(!fills_work_area(STATE_FULLSCREEN));
        assert!(!fills_work_area(0));
    }

    #[test]
    fn config_compatibility_rules() {
        // 전체화면은 항상 호환, 최대화는 상태가 같고 configure 크기 이상이어야 함
        let cfg = |state| SurfaceConfig { state, width: 800, height: 600, ..Default::default() };
        assert!(config_is_compatible(&cfg(STATE_FULLSCREEN), 1920, 1080, 0));
        assert!(config_is_compatible(&cfg(STATE_MAXIMIZED), 800, 600, STATE_MAXIMIZED));
        assert!(!config_is_compatible(&cfg(STATE_MAXIMIZED), 799, 600, STATE_MAXIMIZED));
        assert!(!config_is_compatible(&cfg(STATE_MAXIMIZED), 800, 600, 0));
        assert!(!config_is_compatible(&cfg(0), 100, 100, STATE_MAXIMIZED));
        assert!(config_is_compatible(&cfg(0), 100, 100, 0));
    }

    fn configure_input(win: Win32Rect) -> ConfigureInput {
        let mon = mon_1080p();
        ConfigureInput {
            cur_window_rect: win.0,
            cur_client_rect: win.0,
            cur_visible_rect: win.0,
            has_monitor: 1,
            monitor_rect: mon.monitor.0,
            work_rect: mon.work.0,
            window_rect: win.0,
            window_scale: 1.0,
            window_resizeable: 1,
            ..Default::default()
        }
    }

    /// 컴포지터 configure 를 받고 창 스레드가 처리하는 것까지
    unsafe fn ffi_configure(ptr: *mut WinState, serial: u32, state: u32, w: i32, h: i32) -> ConfigureDecision {
        let mut dec = ConfigureDecision::default();
        let inp = configure_input(Win32Rect::new(100, 100, 900, 700));
        winewayland_win_state_toplevel_configure(ptr, w, h, state);
        winewayland_win_state_surface_configure(ptr, serial);
        assert_eq!(winewayland_win_state_on_configure(ptr, &inp, &mut dec), 0);
        dec
    }

    #[test]
    fn on_configure_takes_the_requested_config_once() {
        let ptr = winewayland_win_state_new();
        unsafe {
            let dec = ffi_configure(ptr, 5, STATE_MAXIMIZED, 1920, 1048);
            assert_eq!(dec.has_config, 1);
            assert_eq!(
                dec.config,
                SurfaceConfig { serial: 5, state: STATE_MAXIMIZED, width: 1920, height: 1048, processed: 0 }
            );
            let mut configs = Configs::default();
            winewayland_win_state_configs(ptr, &mut configs);
            assert_eq!((configs.requested.serial, configs.processing.serial), (0, 5));

            let mut again = ConfigureDecision::default();
            let inp = configure_input(Win32Rect::new(100, 100, 900, 700));
            assert_eq!(winewayland_win_state_on_configure(ptr, &inp, &mut again), 0);
            assert_eq!((again.has_config, again.has_set_pos), (0, 0));
            winewayland_win_state_free(ptr);
        }
    }

    #[test]
    fn win32_unfullscreen_clears_compositor_fullscreen() {
        // 앱이 창을 스스로 줄여 더는 모니터를 덮지 않으면 컴포지터 전체화면 표시를 푼다 (이식 전 window.c 동작)
        let ptr = winewayland_win_state_new();
        unsafe {
            ffi_configure(ptr, 2, STATE_FULLSCREEN, 1920, 1080);
            assert_eq!(winewayland_win_state_compositor_fullscreen(ptr), 1);
            winewayland_win_state_set_win32_fullscreen(ptr, 1);
            assert_eq!(winewayland_win_state_compositor_fullscreen(ptr), 1);
            winewayland_win_state_set_win32_fullscreen(ptr, 0);
            assert_eq!(winewayland_win_state_compositor_fullscreen(ptr), 0);
            winewayland_win_state_free(ptr);
        }
    }

    #[test]
    fn role_cleared_resets_everything() {
        // 창을 숨겼다 다시 띄우면(C wayland_surface_clear_role) 설정·전체화면·크기 제한이 모두 처음부터
        let ptr = winewayland_win_state_new();
        let mut limits = SizeLimitsDecision::default();
        unsafe {
            assert_eq!(ffi_configure(ptr, 1, 0, 0, 0).query_min_track, 1);
            ffi_configure(ptr, 2, STATE_FULLSCREEN, 1920, 1080);
            assert_eq!(ffi_configure(ptr, 3, STATE_FULLSCREEN, 1920, 1080).query_min_track, 0);
            winewayland_win_state_set_min_track(ptr, 400, 300);
            assert_eq!(winewayland_win_state_size_limits(ptr, 800, 600, 1, &mut limits), 0);
            assert_eq!((limits.set_min, limits.min_width, limits.set_max), (1, 400, 1));
            assert_eq!(winewayland_win_state_size_limits(ptr, 800, 600, 1, &mut limits), 0);
            assert_eq!(limits, SizeLimitsDecision::default());
            winewayland_win_state_toplevel_configure(ptr, 10, 10, STATE_MAXIMIZED);

            winewayland_win_state_role_cleared(ptr);
            let st = &*ptr;
            assert_eq!(
                (st.pending, st.requested, st.processing, st.current),
                Default::default()
            );
            assert!(st.unfullscreen_rect.is_none());
            assert_eq!(winewayland_win_state_compositor_fullscreen(ptr), 0);

            // 같은 값이라도 새 toplevel 에는 다시 보낸다 (min_track 도 초기화)
            assert_eq!(winewayland_win_state_size_limits(ptr, 800, 600, 1, &mut limits), 0);
            assert_eq!((limits.set_min, limits.min_width, limits.set_max), (1, 0, 1));

            let dec = ffi_configure(ptr, 1, 0, 0, 0);
            assert_eq!((dec.query_min_track, dec.restore_ack_serial, dec.has_set_pos), (1, 0, 1));
            assert_ne!(dec.set_pos_flags & SWP_NOMOVE, 0);
            winewayland_win_state_free(ptr);
        }
    }
}
