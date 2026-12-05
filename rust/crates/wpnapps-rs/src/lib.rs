//! `wpnapps.so`의 Freedesktop Notifications (`org.freedesktop.Notifications`) D-Bus 구현.
//!
//! C 어댑터(`dlls/wpnapps/unixlib.c`)는 Wine Unixlib 진입점과 문자열/정수 전달만 담당하고,
//! D-Bus 연결·메서드 호출·시그널 구독·이벤트 큐는 이 크레이트가 소유한다.

use std::collections::{HashMap, VecDeque};
use std::ffi::{c_char, CStr};
use std::path::Path;
use std::sync::atomic::{AtomicU64, Ordering};
use std::sync::{Arc, Condvar, Mutex, OnceLock};
use std::thread;
use std::time::Duration;

use wine_ffi::{ffi_guard, wine_trace, wine_warn};
use zbus::blocking::Connection;
use zbus::blocking::MessageIterator;
use zbus::message::Type as MessageType;
use zbus::zvariant::Value;
use zbus::MatchRule;

const NOTIF_BUS_NAME: &str = "org.freedesktop.Notifications";
const NOTIF_OBJ_PATH: &str = "/org/freedesktop/Notifications";
const NOTIF_IFACE: &str = "org.freedesktop.Notifications";

const EVENT_QUEUE_CAP: usize = 64;

pub const NOTIF_EVENT_NONE: u32 = 0;
pub const NOTIF_EVENT_ACTIVATED: u32 = 1;
pub const NOTIF_EVENT_DISMISSED: u32 = 2;

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
struct NotifEvent {
    ev_type: u32,
    id: u32,
    reason: u32,
}

#[derive(Default)]
struct EventQueue {
    items: Mutex<VecDeque<NotifEvent>>,
    cvar: Condvar,
}

impl EventQueue {
    fn push(&self, ev: NotifEvent) {
        let mut q = self.items.lock().unwrap_or_else(|e| e.into_inner());
        if q.len() >= EVENT_QUEUE_CAP {
            q.pop_front();
        }
        q.push_back(ev);
        self.cvar.notify_one();
    }

    fn wait_pop(&self, timeout: Duration) -> Option<NotifEvent> {
        let mut q = self.items.lock().unwrap_or_else(|e| e.into_inner());
        if let Some(ev) = q.pop_front() {
            return Some(ev);
        }
        let (mut q, _) = self
            .cvar
            .wait_timeout(q, timeout)
            .unwrap_or_else(|e| e.into_inner());
        q.pop_front()
    }
}

/// 세대 번호가 붙은 세션 버스 연결. 리스너 스레드는 자기 세대가 최신일 때만 이벤트를 넣는다.
struct LiveConn {
    generation: u64,
    conn: Connection,
}

struct State {
    conn: Mutex<Option<LiveConn>>,
    generation: AtomicU64,
    events: Arc<EventQueue>,
}

impl State {
    fn new() -> Self {
        Self {
            conn: Mutex::new(None),
            generation: AtomicU64::new(0),
            events: Arc::new(EventQueue::default()),
        }
    }

    /// 세션 D-Bus 연결을 확보하고, 새로 연결됐으면 시그널 리스너 스레드를 띄운다.
    fn ensure_connection(&self) -> Result<Connection, zbus::Error> {
        let mut guard = self.conn.lock().unwrap_or_else(|e| e.into_inner());
        if let Some(ref live) = *guard {
            return Ok(live.conn.clone());
        }

        let conn = Connection::session()?;
        let generation = self.generation.fetch_add(1, Ordering::AcqRel) + 1;
        spawn_signal_listener(conn.clone(), Arc::clone(&self.events), generation);
        *guard = Some(LiveConn {
            generation,
            conn: conn.clone(),
        });
        Ok(conn)
    }

    fn is_current(&self, generation: u64) -> bool {
        self.generation.load(Ordering::Acquire) == generation
    }

    /// `generation` 세대의 연결이 아직 현재 연결이면 버린다 (다음 호출 때 재연결).
    /// 이미 새 연결로 바뀌었으면 그대로 둔다.
    fn reset_connection(&self, generation: u64) {
        let mut guard = self.conn.lock().unwrap_or_else(|e| e.into_inner());
        if guard.as_ref().is_some_and(|live| live.generation == generation) {
            *guard = None;
            // 옛 리스너가 남아 있어도 더는 이벤트를 넣지 못하게 세대를 올린다
            self.generation.fetch_add(1, Ordering::AcqRel);
        }
    }

    fn current_generation(&self) -> Option<u64> {
        let guard = self.conn.lock().unwrap_or_else(|e| e.into_inner());
        guard.as_ref().map(|live| live.generation)
    }
}

/// 연결 자체가 끊긴 오류인지. 알림 데몬이 없거나(`ServiceUnknown`) 메서드가 오류를 돌려준 경우는
/// 버스 연결은 멀쩡하므로 재연결하지 않는다 (재연결하면 시그널 리스너가 중복된다).
fn is_connection_error(e: &zbus::Error) -> bool {
    !matches!(e, zbus::Error::MethodError(..) | zbus::Error::FDO(_))
}

fn state() -> &'static State {
    static STATE: OnceLock<State> = OnceLock::new();
    STATE.get_or_init(State::new)
}

fn spawn_signal_listener(conn: Connection, events: Arc<EventQueue>, generation: u64) {
    let rule = match MatchRule::builder()
        .msg_type(MessageType::Signal)
        .interface(NOTIF_IFACE)
        .and_then(|b| b.path(NOTIF_OBJ_PATH))
        .map(|b| b.build())
    {
        Ok(r) => r,
        Err(e) => {
            wine_warn!("failed to build D-Bus match rule: {e}");
            return;
        }
    };

    let iter = match MessageIterator::for_match_rule(rule, &conn, Some(64)) {
        Ok(it) => it,
        Err(e) => {
            wine_warn!("failed to subscribe to notification signals: {e}");
            return;
        }
    };

    let _ = thread::Builder::new()
        .name("wpnapps-dbus".into())
        .spawn(move || {
            for msg_res in iter {
                // 연결이 교체됐으면 이 리스너는 은퇴 (같은 시그널을 두 번 넣지 않도록)
                if !state().is_current(generation) {
                    break;
                }
                let msg = match msg_res {
                    Ok(m) => m,
                    Err(e) => {
                        wine_warn!("D-Bus signal stream error: {e}");
                        break;
                    }
                };
                let header = msg.header();
                let member = match header.member() {
                    Some(m) => m.as_str(),
                    None => continue,
                };
                match member {
                    "ActionInvoked" => {
                        if let Ok((id, action)) = msg.body().deserialize::<(u32, String)>() {
                            wine_trace!("ActionInvoked id={id} action={action:?}");
                            events.push(NotifEvent {
                                ev_type: NOTIF_EVENT_ACTIVATED,
                                id,
                                reason: 0,
                            });
                        }
                    }
                    "NotificationClosed" => {
                        if let Ok((id, reason)) = msg.body().deserialize::<(u32, u32)>() {
                            wine_trace!("NotificationClosed id={id} reason={reason}");
                            events.push(NotifEvent {
                                ev_type: NOTIF_EVENT_DISMISSED,
                                id,
                                reason,
                            });
                        }
                    }
                    _ => {}
                }
            }
            // 스트림이 끊어지면 다음 호출 때 재연결되도록 초기화 (이미 교체된 새 연결은 건드리지 않음)
            state().reset_connection(generation);
        });
}

unsafe fn cstr_to_str<'a>(ptr: *const c_char) -> &'a str {
    if ptr.is_null() {
        return "";
    }
    CStr::from_ptr(ptr).to_str().unwrap_or("")
}

fn is_readable_file(path: &str) -> bool {
    !path.is_empty() && Path::new(path).is_file() && std::fs::File::open(path).is_ok()
}

/// Freedesktop `Notify` 메서드를 호출한다.
/// 성공 시 0을 반환하고 `out_id`에 알림 ID를 기록한다. 실패 시 음수 반환.
#[no_mangle]
pub unsafe extern "C" fn wpnapps_rs_notify(
    app_name: *const c_char,
    summary: *const c_char,
    body: *const c_char,
    image_path: *const c_char,
    replaces_id: u32,
    out_id: *mut u32,
) -> i32 {
    ffi_guard("wpnapps_rs_notify", -1, || {
        let app_name = cstr_to_str(app_name);
        let summary = cstr_to_str(summary);
        let body = cstr_to_str(body);
        let image_path = cstr_to_str(image_path);

        let conn = match state().ensure_connection() {
            Ok(c) => c,
            Err(e) => {
                wine_warn!("failed to connect to session D-Bus: {e}");
                return -1;
            }
        };

        let actions: Vec<&str> = vec!["default", "Open"];
        let mut hints: HashMap<&str, Value<'_>> = HashMap::new();
        if is_readable_file(image_path) {
            hints.insert("image-path", Value::from(image_path));
        }
        let expire_timeout: i32 = -1;

        let reply = conn.call_method(
            Some(NOTIF_BUS_NAME),
            NOTIF_OBJ_PATH,
            Some(NOTIF_IFACE),
            "Notify",
            &(
                app_name,
                replaces_id,
                "",
                summary,
                body,
                actions,
                hints,
                expire_timeout,
            ),
        );

        match reply {
            Ok(msg) => {
                let id: u32 = msg.body().deserialize().unwrap_or(0);
                if !out_id.is_null() {
                    *out_id = id;
                }
                wine_trace!("Notify app={app_name:?} summary={summary:?} id={id}");
                0
            }
            Err(e) => {
                wine_warn!("Notify call failed: {e}");
                if is_connection_error(&e) {
                    if let Some(generation) = state().current_generation() {
                        state().reset_connection(generation);
                    }
                }
                -1
            }
        }
    })
}

/// Freedesktop `CloseNotification` 메서드를 호출한다.
#[no_mangle]
pub extern "C" fn wpnapps_rs_close(id: u32) -> i32 {
    ffi_guard("wpnapps_rs_close", -1, || {
        if id == 0 {
            return 0;
        }
        let conn = match state().ensure_connection() {
            Ok(c) => c,
            Err(e) => {
                wine_warn!("failed to connect to session D-Bus: {e}");
                return -1;
            }
        };
        if let Err(e) = conn.call_method(
            Some(NOTIF_BUS_NAME),
            NOTIF_OBJ_PATH,
            Some(NOTIF_IFACE),
            "CloseNotification",
            &(id,),
        ) {
            wine_warn!("CloseNotification({id}) failed: {e}");
            return -1;
        }
        0
    })
}

/// 다음 알림 이벤트(`ActionInvoked` / `NotificationClosed`)를 최대 `timeout_ms` 동안 기다린다.
///
/// 주의: Wine이 프로세스 종료 시 `SIGUSR1` -> `pthread_exit` (forced unwind)로
/// 이 블로킹 대기 중인 스레드를 종료할 수 있으므로, `Condvar::wait_timeout` 구간은
/// `catch_unwind` 바깥에서 실행해 glibc forced-unwind가 정상 전파되도록 한다.
#[no_mangle]
pub unsafe extern "C" fn wpnapps_rs_wait_event(
    timeout_ms: u32,
    out_type: *mut u32,
    out_id: *mut u32,
    out_reason: *mut u32,
) -> i32 {
    if !out_type.is_null() {
        *out_type = NOTIF_EVENT_NONE;
    }
    if !out_id.is_null() {
        *out_id = 0;
    }
    if !out_reason.is_null() {
        *out_reason = 0;
    }

    // 연결 초기화만 ffi_guard 안에서 수행
    ffi_guard("wpnapps_rs_wait_event_init", (), || {
        let _ = state().ensure_connection();
    });

    let ms = if timeout_ms == 0 { 200 } else { timeout_ms };
    if let Some(ev) = state().events.wait_pop(Duration::from_millis(ms as u64)) {
        if !out_type.is_null() {
            *out_type = ev.ev_type;
        }
        if !out_id.is_null() {
            *out_id = ev.id;
        }
        if !out_reason.is_null() {
            *out_reason = ev.reason;
        }
    }
    0
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn event_queue_fifo_and_bounded() {
        let q = EventQueue::default();
        for i in 0..(EVENT_QUEUE_CAP as u32 + 5) {
            q.push(NotifEvent {
                ev_type: NOTIF_EVENT_ACTIVATED,
                id: i,
                reason: 0,
            });
        }
        // 가장 오래된 5개는 버려지고 id=5부터 남아야 함
        let first = q.wait_pop(Duration::from_millis(1)).unwrap();
        assert_eq!(first.id, 5);
    }

    #[test]
    fn only_transport_errors_trigger_reconnect() {
        // 알림 데몬이 없을 때(ServiceUnknown)는 버스 연결이 살아 있으므로 재연결(=리스너 중복) 금지
        let no_daemon = zbus::Error::FDO(Box::new(zbus::fdo::Error::ServiceUnknown(
            "org.freedesktop.Notifications".into(),
        )));
        assert!(!is_connection_error(&no_daemon));

        let broken = zbus::Error::InputOutput(Arc::new(std::io::Error::from(
            std::io::ErrorKind::BrokenPipe,
        )));
        assert!(is_connection_error(&broken));
    }

    #[test]
    fn event_queue_timeout_returns_none() {
        let q = EventQueue::default();
        assert!(q.wait_pop(Duration::from_millis(5)).is_none());
    }
}
