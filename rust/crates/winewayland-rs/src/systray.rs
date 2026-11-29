//! `winewayland.drv`의 StatusNotifierItem (SNI) D-Bus 구현 (`org.kde.StatusNotifierItem`).
//!
//! C 어댑터(`dlls/winewayland.drv/wayland_systray.c`)는 Wine/Win32 측 작업
//! (`HICON` → ARGB32 변환, `NtUser*` 클릭 전달·창 생존 확인·데스크톱 속성 기록)만 담당하고,
//! D-Bus 연결·SNI 객체 발행·`StatusNotifierWatcher` 감시/재등록·50ms 중복/더블클릭 판정은
//! 이 모듈이 소유한다.

use std::collections::{HashMap, VecDeque};
use std::ffi::{c_char, CStr};
use std::sync::mpsc::{self, Sender};
use std::sync::{Arc, Condvar, Mutex, OnceLock};
use std::thread;
use std::time::{Duration, Instant};

use wine_ffi::{ffi_guard, wine_trace, wine_warn};
use zbus::blocking::connection::Builder as ConnBuilder;
use zbus::blocking::{Connection, MessageIterator};
use zbus::message::Type as MessageType;
use zbus::object_server::SignalEmitter;
use zbus::{interface, MatchRule};

const WATCHER_NAME: &str = "org.kde.StatusNotifierWatcher";
const WATCHER_PATH: &str = "/StatusNotifierWatcher";
const ITEM_PATH: &str = "/StatusNotifierItem";

const DBUS_SERVICE: &str = "org.freedesktop.DBus";
const DBUS_PATH: &str = "/org/freedesktop/DBus";
const DBUS_IFACE: &str = "org.freedesktop.DBus";

pub const SNI_BUTTON_LEFT: u32 = 1;
pub const SNI_BUTTON_MIDDLE: u32 = 2;
pub const SNI_BUTTON_RIGHT: u32 = 3;

pub const SNI_MOD_STATE: u32 = 0x1;
pub const SNI_MOD_ICON: u32 = 0x2;
pub const SNI_MOD_MESSAGE: u32 = 0x4;
pub const SNI_MOD_TIP: u32 = 0x8;

#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash)]
pub struct IconKey {
    pub owner: u64,
    pub id: u32,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
struct RawClick {
    key: IconKey,
    button: u32,
    x: i32,
    y: i32,
    at_ms: u32,
}

#[repr(C)]
#[derive(Debug, Clone, Copy, Default)]
pub struct SniClickEvent {
    pub has_event: u32,
    pub owner: u64,
    pub id: u32,
    pub callback_message: u32,
    pub version: u32,
    pub button: u32,
    pub is_dblclk: u32,
    pub x: i32,
    pub y: i32,
}

#[derive(Default)]
struct ClickQueue {
    items: Mutex<VecDeque<RawClick>>,
    cvar: Condvar,
}

impl ClickQueue {
    fn push(&self, ev: RawClick) {
        let mut q = self.items.lock().unwrap_or_else(|e| e.into_inner());
        if q.len() >= 64 {
            q.pop_front();
        }
        q.push_back(ev);
        self.cvar.notify_one();
    }

    fn wait_pop(&self, timeout: Duration) -> Option<RawClick> {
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

/// waybar 등 GTK 호스트의 50ms 중복 Activate 필터링 + 더블클릭 판정.
#[derive(Default)]
struct ClickTracker {
    last_key: Option<IconKey>,
    last_button: u32,
    last_was_dblclk: bool,
    last_time_ms: u32,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
enum ClickKind {
    Ignore,
    Single,
    Double,
}

impl ClickTracker {
    fn classify(&mut self, key: IconKey, button: u32, now_ms: u32, dblclk_ms: u32) -> ClickKind {
        let same_target = self.last_key == Some(key) && self.last_button == button;
        let elapsed = now_ms.wrapping_sub(self.last_time_ms);

        // GTK 호스트(waybar)는 두 번째 클릭에서 press와 double-click을 동시에 Activate로 보낸다.
        if same_target && elapsed < 50 {
            return ClickKind::Ignore;
        }
        let kind = if same_target && !self.last_was_dblclk && elapsed <= dblclk_ms {
            ClickKind::Double
        } else {
            ClickKind::Single
        };
        self.last_key = Some(key);
        self.last_button = button;
        self.last_was_dblclk = kind == ClickKind::Double;
        self.last_time_ms = now_ms;
        kind
    }
}

struct IconData {
    callback_message: u32,
    version: u32,
    hidden: bool,
    tip: String,
    pixels: Option<(i32, i32, Vec<u8>)>,
}

struct SniItem {
    key: IconKey,
    number: u32,
    epoch: Instant,
    data: Arc<Mutex<IconData>>,
    clicks: Arc<ClickQueue>,
}

#[interface(name = "org.kde.StatusNotifierItem")]
impl SniItem {
    #[zbus(property)]
    fn category(&self) -> &'static str {
        "ApplicationStatus"
    }

    #[zbus(property)]
    fn id(&self) -> String {
        format!("wine-tray-{}", self.number)
    }

    #[zbus(property)]
    fn title(&self) -> String {
        self.data.lock().unwrap_or_else(|e| e.into_inner()).tip.clone()
    }

    #[zbus(property)]
    fn status(&self) -> &'static str {
        if self.data.lock().unwrap_or_else(|e| e.into_inner()).hidden {
            "Passive"
        } else {
            "Active"
        }
    }

    #[zbus(property)]
    fn window_id(&self) -> i32 {
        0
    }

    #[zbus(property)]
    fn icon_name(&self) -> &'static str {
        ""
    }

    #[zbus(property)]
    fn icon_pixmap(&self) -> Vec<(i32, i32, Vec<u8>)> {
        let guard = self.data.lock().unwrap_or_else(|e| e.into_inner());
        match guard.pixels {
            Some(ref p) => vec![p.clone()],
            None => Vec::new(),
        }
    }

    #[zbus(property)]
    fn overlay_icon_name(&self) -> &'static str {
        ""
    }

    #[zbus(property)]
    fn attention_icon_name(&self) -> &'static str {
        ""
    }

    #[zbus(property)]
    fn attention_movie_name(&self) -> &'static str {
        ""
    }

    #[zbus(property)]
    fn tool_tip(&self) -> (String, Vec<(i32, i32, Vec<u8>)>, String, String) {
        let tip = self.data.lock().unwrap_or_else(|e| e.into_inner()).tip.clone();
        (String::new(), Vec::new(), tip, String::new())
    }

    #[zbus(property)]
    fn item_is_menu(&self) -> bool {
        false
    }

    fn activate(&self, x: i32, y: i32) {
        wine_trace!("Activate key={:?} at ({x},{y})", self.key);
        self.clicks.push(RawClick {
            key: self.key,
            button: SNI_BUTTON_LEFT,
            x,
            y,
            at_ms: self.epoch.elapsed().as_millis() as u32,
        });
    }

    fn secondary_activate(&self, x: i32, y: i32) {
        wine_trace!("SecondaryActivate key={:?} at ({x},{y})", self.key);
        self.clicks.push(RawClick {
            key: self.key,
            button: SNI_BUTTON_MIDDLE,
            x,
            y,
            at_ms: self.epoch.elapsed().as_millis() as u32,
        });
    }

    fn context_menu(&self, x: i32, y: i32) {
        wine_trace!("ContextMenu key={:?} at ({x},{y})", self.key);
        self.clicks.push(RawClick {
            key: self.key,
            button: SNI_BUTTON_RIGHT,
            x,
            y,
            at_ms: self.epoch.elapsed().as_millis() as u32,
        });
    }

    fn scroll(&self, _delta: i32, _orientation: &str) {}

    fn provide_xdg_activation_token(&self, _token: &str) {}

    #[zbus(signal)]
    async fn new_title(emitter: &SignalEmitter<'_>) -> zbus::Result<()>;

    #[zbus(signal)]
    async fn new_icon(emitter: &SignalEmitter<'_>) -> zbus::Result<()>;

    #[zbus(signal)]
    async fn new_tool_tip(emitter: &SignalEmitter<'_>) -> zbus::Result<()>;

    #[zbus(signal)]
    async fn new_status(emitter: &SignalEmitter<'_>, status: &str) -> zbus::Result<()>;
}

struct LiveIcon {
    bus_name: String,
    conn: Connection,
}

enum WorkerCmd {
    Connect {
        key: IconKey,
        number: u32,
        data: Arc<Mutex<IconData>>,
    },
    EmitSignals {
        key: IconKey,
        icon_changed: bool,
        tip_changed: bool,
        status_changed: Option<&'static str>,
    },
    Disconnect(IconKey),
    WatcherChanged(bool),
}

struct SystrayManager {
    icons: Mutex<HashMap<IconKey, Arc<Mutex<IconData>>>>,
    next_number: Mutex<u32>,
    clicks: Arc<ClickQueue>,
    click_tracker: Mutex<ClickTracker>,
    cmd_tx: Sender<WorkerCmd>,
}

static MANAGER: OnceLock<Option<SystrayManager>> = OnceLock::new();

fn register_with_watcher(conn: &Connection, bus_name: &str) {
    wine_trace!("registering {bus_name}");
    if let Err(e) = conn.call_method(
        Some(WATCHER_NAME),
        WATCHER_PATH,
        Some(WATCHER_NAME),
        "RegisterStatusNotifierItem",
        &(bus_name,),
    ) {
        wine_warn!("RegisterStatusNotifierItem({bus_name}) failed: {e}");
    }
}

fn spawn_dbus_worker(
    main_conn: Connection,
    initial_watcher: bool,
    clicks: Arc<ClickQueue>,
) -> Sender<WorkerCmd> {
    let (tx, rx) = mpsc::channel::<WorkerCmd>();

    // StatusNotifierWatcher 소유자 변경 감시 스레드
    let watcher_tx = tx.clone();
    let _ = thread::Builder::new()
        .name("systray-watcher".into())
        .spawn(move || {
            let rule = match MatchRule::builder()
                .msg_type(MessageType::Signal)
                .sender(DBUS_SERVICE)
                .and_then(|b| b.interface(DBUS_IFACE))
                .and_then(|b| b.member("NameOwnerChanged"))
                .and_then(|b| b.arg(0, WATCHER_NAME))
                .map(|b| b.build())
            {
                Ok(r) => r,
                Err(e) => {
                    wine_warn!("watcher MatchRule failed: {e}");
                    return;
                }
            };
            let iter = match MessageIterator::for_match_rule(rule, &main_conn, Some(32)) {
                Ok(it) => it,
                Err(e) => {
                    wine_warn!("watcher MessageIterator failed: {e}");
                    return;
                }
            };
            for msg_res in iter {
                let msg = match msg_res {
                    Ok(m) => m,
                    Err(e) => {
                        wine_warn!("watcher stream error: {e}");
                        break;
                    }
                };
                if let Ok((name, old_owner, new_owner)) =
                    msg.body().deserialize::<(String, String, String)>()
                {
                    if name == WATCHER_NAME {
                        wine_trace!("watcher owner {old_owner:?} -> {new_owner:?}");
                        let _ = watcher_tx.send(WorkerCmd::WatcherChanged(!new_owner.is_empty()));
                    }
                }
            }
        });

    // 아이콘별 D-Bus 커넥션 소유·시그널 발행 스레드
    let _ = thread::Builder::new()
        .name("systray-dbus".into())
        .spawn(move || {
            let mut live: HashMap<IconKey, LiveIcon> = HashMap::new();
            let mut watcher_present = initial_watcher;
            let pid = std::process::id();
            let epoch = Instant::now();

            while let Ok(cmd) = rx.recv() {
                match cmd {
                    WorkerCmd::Connect { key, number, data } => {
                        let bus_name = format!("org.kde.StatusNotifierItem-{pid}-{number}");
                        let item = SniItem {
                            key,
                            number,
                            epoch,
                            data,
                            clicks: Arc::clone(&clicks),
                        };
                        let conn_res = ConnBuilder::session()
                            .and_then(|b| b.name(bus_name.as_str()))
                            .and_then(|b| b.serve_at(ITEM_PATH, item))
                            .and_then(|b| b.build());
                        match conn_res {
                            Ok(conn) => {
                                wine_trace!("icon {key:?} is {bus_name}");
                                if watcher_present {
                                    register_with_watcher(&conn, &bus_name);
                                }
                                live.insert(key, LiveIcon { bus_name, conn });
                            }
                            Err(e) => {
                                wine_warn!("failed to publish {bus_name}: {e}");
                            }
                        }
                    }
                    WorkerCmd::EmitSignals {
                        key,
                        icon_changed,
                        tip_changed,
                        status_changed,
                    } => {
                        let Some(entry) = live.get(&key) else {
                            continue;
                        };
                        let Ok(iface_ref) =
                            entry.conn.object_server().interface::<_, SniItem>(ITEM_PATH)
                        else {
                            continue;
                        };
                        let emitter = iface_ref.signal_emitter();
                        if icon_changed {
                            let _ = zbus::block_on(SniItem::new_icon(emitter));
                        }
                        if tip_changed {
                            let _ = zbus::block_on(SniItem::new_tool_tip(emitter));
                            let _ = zbus::block_on(SniItem::new_title(emitter));
                        }
                        if let Some(status) = status_changed {
                            let _ = zbus::block_on(SniItem::new_status(emitter, status));
                        }
                    }
                    WorkerCmd::Disconnect(key) => {
                        if let Some(entry) = live.remove(&key) {
                            wine_trace!("removing icon {key:?} {}", entry.bus_name);
                            drop(entry.conn);
                        }
                    }
                    WorkerCmd::WatcherChanged(present) => {
                        watcher_present = present;
                        if watcher_present {
                            for entry in live.values() {
                                register_with_watcher(&entry.conn, &entry.bus_name);
                            }
                        }
                    }
                }
            }
        });

    tx
}

fn manager() -> Option<&'static SystrayManager> {
    MANAGER.get().and_then(|o| o.as_ref())
}

unsafe fn cstr_to_string(ptr: *const c_char) -> String {
    if ptr.is_null() {
        return String::new();
    }
    CStr::from_ptr(ptr).to_string_lossy().into_owned()
}

unsafe fn copy_pixels(
    pixels: *const u8,
    width: i32,
    height: i32,
) -> Option<(i32, i32, Vec<u8>)> {
    if pixels.is_null() || width <= 0 || height <= 0 {
        return None;
    }
    let len = (width as usize).checked_mul(height as usize)?.checked_mul(4)?;
    let slice = std::slice::from_raw_parts(pixels, len);
    Some((width, height, slice.to_vec()))
}

/// 세션 D-Bus에 연결하고 SNI 백그라운드 워커를 시작한다.
/// 성공 시 0, 세션 버스가 없으면 -1 (explorer 기본 트레이로 폴백).
#[no_mangle]
pub extern "C" fn winewayland_sni_start() -> i32 {
    ffi_guard("winewayland_sni_start", -1, || {
        let mgr = MANAGER.get_or_init(|| {
            let main_conn = match Connection::session() {
                Ok(c) => c,
                Err(e) => {
                    wine_warn!("no session bus, using explorer's tray: {e}");
                    return None;
                }
            };
            let initial_watcher = main_conn
                .call_method(
                    Some(DBUS_SERVICE),
                    DBUS_PATH,
                    Some(DBUS_IFACE),
                    "NameHasOwner",
                    &(WATCHER_NAME,),
                )
                .ok()
                .and_then(|m| m.body().deserialize::<bool>().ok())
                .unwrap_or(false);
            wine_trace!("connected, watcher present {initial_watcher}");

            let clicks = Arc::new(ClickQueue::default());
            let cmd_tx = spawn_dbus_worker(main_conn, initial_watcher, Arc::clone(&clicks));
            Some(SystrayManager {
                icons: Mutex::new(HashMap::new()),
                next_number: Mutex::new(0),
                clicks,
                click_tracker: Mutex::new(ClickTracker::default()),
                cmd_tx,
            })
        });
        if mgr.is_some() { 0 } else { -1 }
    })
}

/// SNI 워커가 실행 중이면 1, 아니면 0.
#[no_mangle]
pub extern "C" fn winewayland_sni_is_running() -> i32 {
    ffi_guard("winewayland_sni_is_running", 0, || {
        if manager().is_some() { 1 } else { 0 }
    })
}

/// `NIM_ADD`: 새 트레이 아이콘 추가. 성공 1, 이미 존재/실패 0.
#[no_mangle]
pub unsafe extern "C" fn winewayland_sni_add(
    owner: u64,
    id: u32,
    mod_mask: u32,
    hidden: u32,
    callback_message: u32,
    tip: *const c_char,
    pixels: *const u8,
    width: i32,
    height: i32,
) -> i32 {
    ffi_guard("winewayland_sni_add", 0, || {
        let Some(mgr) = manager() else { return 0 };
        let key = IconKey { owner, id };
        let mut icons = mgr.icons.lock().unwrap_or_else(|e| e.into_inner());
        if icons.contains_key(&key) {
            return 0;
        }
        let number = {
            let mut n = mgr.next_number.lock().unwrap_or_else(|e| e.into_inner());
            *n += 1;
            *n
        };
        let data = Arc::new(Mutex::new(IconData {
            callback_message: if (mod_mask & SNI_MOD_MESSAGE) != 0 {
                callback_message
            } else {
                0
            },
            version: 0,
            hidden: (mod_mask & SNI_MOD_STATE) != 0 && hidden != 0,
            tip: if (mod_mask & SNI_MOD_TIP) != 0 {
                cstr_to_string(tip)
            } else {
                String::new()
            },
            pixels: if (mod_mask & SNI_MOD_ICON) != 0 {
                copy_pixels(pixels, width, height)
            } else {
                None
            },
        }));
        icons.insert(key, Arc::clone(&data));
        drop(icons);

        let _ = mgr.cmd_tx.send(WorkerCmd::Connect { key, number, data });
        1
    })
}

/// `NIM_MODIFY`: 기존 트레이 아이콘 수정. 성공 1, 없으면 0.
#[no_mangle]
pub unsafe extern "C" fn winewayland_sni_modify(
    owner: u64,
    id: u32,
    mod_mask: u32,
    hidden: u32,
    callback_message: u32,
    tip: *const c_char,
    pixels: *const u8,
    width: i32,
    height: i32,
) -> i32 {
    ffi_guard("winewayland_sni_modify", 0, || {
        let Some(mgr) = manager() else { return 0 };
        let key = IconKey { owner, id };
        let data = {
            let icons = mgr.icons.lock().unwrap_or_else(|e| e.into_inner());
            match icons.get(&key) {
                Some(d) => Arc::clone(d),
                None => return 0,
            }
        };

        let mut icon_changed = false;
        let mut tip_changed = false;
        let mut status_changed = None;
        {
            let mut d = data.lock().unwrap_or_else(|e| e.into_inner());
            if (mod_mask & SNI_MOD_STATE) != 0 {
                let new_hidden = hidden != 0;
                if new_hidden != d.hidden {
                    d.hidden = new_hidden;
                    status_changed = Some(if new_hidden { "Passive" } else { "Active" });
                }
            }
            if (mod_mask & SNI_MOD_ICON) != 0 {
                d.pixels = copy_pixels(pixels, width, height);
                icon_changed = true;
            }
            if (mod_mask & SNI_MOD_MESSAGE) != 0 {
                d.callback_message = callback_message;
            }
            if (mod_mask & SNI_MOD_TIP) != 0 && !tip.is_null() {
                d.tip = cstr_to_string(tip);
                tip_changed = true;
            }
        }

        if icon_changed || tip_changed || status_changed.is_some() {
            let _ = mgr.cmd_tx.send(WorkerCmd::EmitSignals {
                key,
                icon_changed,
                tip_changed,
                status_changed,
            });
        }
        1
    })
}

/// `NIM_DELETE`: 트레이 아이콘 삭제. 성공 1, 없으면 0.
#[no_mangle]
pub extern "C" fn winewayland_sni_delete(owner: u64, id: u32) -> i32 {
    ffi_guard("winewayland_sni_delete", 0, || {
        let Some(mgr) = manager() else { return 0 };
        let key = IconKey { owner, id };
        let removed = mgr
            .icons
            .lock()
            .unwrap_or_else(|e| e.into_inner())
            .remove(&key)
            .is_some();
        if removed {
            let _ = mgr.cmd_tx.send(WorkerCmd::Disconnect(key));
            1
        } else {
            0
        }
    })
}

/// `NIM_SETVERSION`: 아이콘 버전 설정. 성공 1, 없으면 0.
#[no_mangle]
pub extern "C" fn winewayland_sni_set_version(owner: u64, id: u32, version: u32) -> i32 {
    ffi_guard("winewayland_sni_set_version", 0, || {
        let Some(mgr) = manager() else { return 0 };
        let key = IconKey { owner, id };
        let icons = mgr.icons.lock().unwrap_or_else(|e| e.into_inner());
        let Some(data) = icons.get(&key) else {
            return 0;
        };
        data.lock().unwrap_or_else(|e| e.into_inner()).version = version;
        1
    })
}

/// `NIM_SETFOCUS`: 아이콘 존재 여부 확인. 있으면 1, 없으면 0.
#[no_mangle]
pub extern "C" fn winewayland_sni_has_icon(owner: u64, id: u32) -> i32 {
    ffi_guard("winewayland_sni_has_icon", 0, || {
        let Some(mgr) = manager() else { return 0 };
        let key = IconKey { owner, id };
        if mgr
            .icons
            .lock()
            .unwrap_or_else(|e| e.into_inner())
            .contains_key(&key)
        {
            1
        } else {
            0
        }
    })
}

/// 특정 `owner` 창의 모든 아이콘 제거 (`WAYLAND_CleanupIcons`).
#[no_mangle]
pub extern "C" fn winewayland_sni_cleanup_owner(owner: u64) {
    ffi_guard("winewayland_sni_cleanup_owner", (), || {
        let Some(mgr) = manager() else { return };
        let keys: Vec<IconKey> = {
            let mut icons = mgr.icons.lock().unwrap_or_else(|e| e.into_inner());
            let dead: Vec<IconKey> = icons.keys().copied().filter(|k| k.owner == owner).collect();
            for k in &dead {
                icons.remove(k);
            }
            dead
        };
        for k in keys {
            let _ = mgr.cmd_tx.send(WorkerCmd::Disconnect(k));
        }
    });
}

/// Wine 스레드(`waylanddrv_unix_systray_run`)에서 호출:
/// C가 제공한 `is_alive(owner, user_data)`로 죽은 창의 아이콘을 일괄 정리한다.
pub type OwnerAliveFn = unsafe extern "C" fn(owner: u64, user_data: *mut std::ffi::c_void) -> i32;

#[no_mangle]
pub unsafe extern "C" fn winewayland_sni_prune_dead_owners(
    is_alive: Option<OwnerAliveFn>,
    user_data: *mut std::ffi::c_void,
) {
    ffi_guard("winewayland_sni_prune_dead_owners", (), || {
        let (Some(mgr), Some(check)) = (manager(), is_alive) else {
            return;
        };
        let keys: Vec<IconKey> = mgr
            .icons
            .lock()
            .unwrap_or_else(|e| e.into_inner())
            .keys()
            .copied()
            .collect();
        for key in keys {
            if check(key.owner, user_data) == 0 {
                wine_warn!("window {:#x} was destroyed, removing icon {:#x}", key.owner, key.id);
                let removed = mgr
                    .icons
                    .lock()
                    .unwrap_or_else(|e| e.into_inner())
                    .remove(&key)
                    .is_some();
                if removed {
                    let _ = mgr.cmd_tx.send(WorkerCmd::Disconnect(key));
                }
            }
        }
    });
}

/// Wine 스레드(`waylanddrv_unix_systray_run`)에서 호출:
/// 다음 SNI 클릭 이벤트를 최대 `timeout_ms` 동안 기다린다.
///
/// 주의: Wine 종료 시 `SIGUSR1` -> `pthread_exit` forced-unwind 충돌을 피하기 위해
/// `Condvar::wait_timeout` 구간은 `catch_unwind` 바깥에서 실행한다.
#[no_mangle]
pub unsafe extern "C" fn winewayland_sni_poll_click(
    timeout_ms: u32,
    dblclk_ms: u32,
    out: *mut SniClickEvent,
) -> i32 {
    if !out.is_null() {
        *out = SniClickEvent::default();
    }
    let Some(mgr) = manager() else {
        return -1;
    };

    let raw = match mgr
        .clicks
        .wait_pop(Duration::from_millis(timeout_ms.max(1) as u64))
    {
        Some(ev) => ev,
        None => return 0,
    };

    ffi_guard("winewayland_sni_poll_click_post", 0, || {
        let kind = mgr
            .click_tracker
            .lock()
            .unwrap_or_else(|e| e.into_inner())
            .classify(raw.key, raw.button, raw.at_ms, dblclk_ms);
        if kind == ClickKind::Ignore {
            return 0;
        }
        let (callback_message, version) = {
            let icons = mgr.icons.lock().unwrap_or_else(|e| e.into_inner());
            let Some(data) = icons.get(&raw.key) else {
                return 0;
            };
            let d = data.lock().unwrap_or_else(|e| e.into_inner());
            (d.callback_message, d.version)
        };
        if !out.is_null() {
            *out = SniClickEvent {
                has_event: 1,
                owner: raw.key.owner,
                id: raw.key.id,
                callback_message,
                version,
                button: raw.button,
                is_dblclk: if kind == ClickKind::Double { 1 } else { 0 },
                x: raw.x,
                y: raw.y,
            };
        }
        1
    })
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn click_tracker_ignores_waybar_50ms_duplicate() {
        let mut t = ClickTracker::default();
        let k = IconKey { owner: 1, id: 1 };
        assert_eq!(t.classify(k, SNI_BUTTON_LEFT, 1000, 500), ClickKind::Single);
        // 20ms 뒤 중복 Activate 는 무시
        assert_eq!(t.classify(k, SNI_BUTTON_LEFT, 1020, 500), ClickKind::Ignore);
    }

    #[test]
    fn click_tracker_promotes_double_click_within_window() {
        let mut t = ClickTracker::default();
        let k = IconKey { owner: 1, id: 1 };
        assert_eq!(t.classify(k, SNI_BUTTON_LEFT, 1000, 500), ClickKind::Single);
        // 200ms 뒤 두 번째 클릭은 Double
        assert_eq!(t.classify(k, SNI_BUTTON_LEFT, 1200, 500), ClickKind::Double);
        // Double 직후 10ms 뒤 GTK 중복 Activate 는 무시
        assert_eq!(t.classify(k, SNI_BUTTON_LEFT, 1210, 500), ClickKind::Ignore);
        // 300ms 뒤 세 번째 클릭은 다시 Single (더블클릭 연쇄 방지)
        assert_eq!(t.classify(k, SNI_BUTTON_LEFT, 1500, 500), ClickKind::Single);
    }

    #[test]
    fn click_tracker_resets_on_different_button_or_icon() {
        let mut t = ClickTracker::default();
        let k1 = IconKey { owner: 1, id: 1 };
        let k2 = IconKey { owner: 2, id: 1 };
        assert_eq!(t.classify(k1, SNI_BUTTON_LEFT, 1000, 500), ClickKind::Single);
        assert_eq!(t.classify(k1, SNI_BUTTON_RIGHT, 1100, 500), ClickKind::Single);
        assert_eq!(t.classify(k2, SNI_BUTTON_RIGHT, 1200, 500), ClickKind::Single);
    }
}
