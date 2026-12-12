//! wm-webview-host: WPE WebKit 으로 웹 콘텐츠를 그리고 wv-runtime(Wine 안 DLL)과 통신한다.
//!
//! 사용: `wm-webview-host <소켓 경로> <데이터 폴더> [앱의 리눅스 PID]` (앱 PID 는 보통 연결의 SO_PEERCRED 로 안다. 앱이 끝나면 같이 끝난다)
//! 소켓을 열고 DLL 하나의 연결을 기다린다. 연결이 끊기면 끝난다. 규약은 wv-proto 참고.
//!
//! 스레드: 메인 스레드가 GLib 메인 루프와 WebKit 을 돌린다. 소켓 읽기 스레드는 메시지를
//! `g_main_context_invoke` 로 메인 스레드에 넘기기만 한다. 소켓 쓰기는 메인 스레드에서만.

mod ffi;

use ffi::*;
use std::cell::RefCell;
use std::collections::HashMap;
use std::ffi::{c_char, c_int, c_void};
use std::io::Write;
use std::os::unix::fs::FileExt;
use std::os::unix::net::{UnixListener, UnixStream};
use wv_proto::{MouseKind, ToClient, ToHost, ViewId, VERSION};

macro_rules! log {
    ($($t:tt)*) => { eprintln!("wm-webview-host[{}]: {}", std::process::id(), format_args!($($t)*)) };
}

mod cookies;
mod dialog;
mod download;
mod menu;
mod perm;
mod hostcall;
mod resource;
mod ua;

/// `window.chrome.webview` 흉내 (문서 시작 때 모든 프레임에)
const POLYFILL: &str = r#"(function () {
  if (window.chrome && window.chrome.webview) return;
  const listeners = new Set();
  const webview = {
    postMessage(m) { window.webkit.messageHandlers.wmWebView.postMessage(JSON.stringify(m)); },
    addEventListener(t, f) { if (t === 'message') listeners.add(f); },
    removeEventListener(t, f) { if (t === 'message') listeners.delete(f); },
    hostObjects: {},
  };
  if (!window.chrome) window.chrome = {};
  window.chrome.webview = webview;
  window.__wmWebViewDispatch = function (data) {
    const ev = new MessageEvent('message', { data });
    listeners.forEach(f => { try { f(ev); } catch (e) { console.error(e); } });
  };
})();"#;

struct Shm {
    file: std::fs::File,
    path: String,
    width: i32,
    height: i32,
}

struct View {
    wv: Ptr,
    wpe: Ptr,
    ucm: Ptr,
    scripts: HashMap<String, Ptr>,
    /// DLL 이 시작한 탐색의 번호 (다음 NavigationStarting 에 붙인다)
    pending_nav: Option<u64>,
    nav: u64,
    failed: bool,
    shm: Option<Shm>,
    shm_n: u32,
    seq: u64,
    /// DLL 이 아직 FrameDone 을 안 보낸 프레임이 있음
    busy: bool,
    /// busy 동안 들어온 최신 프레임
    pending_frame: Option<(Vec<u8>, i32, i32)>,
    /// WebResourceRequested 필터 (줄 단위)
    filters: String,
    /// 앱 응답으로 띄우는 문서 주소 (그 탐색 결정은 다시 가로채지 않는다)
    alt_uri: Option<String>,
    /// WebKit 이 거부한 앱 UA (있으면 웹 확장·스크립트로 적용, ua.rs)
    ua_override: Option<String>,
    /// 그 navigator 스크립트 (WebKitUserScript)
    ua_script: Ptr,
}

struct Host {
    out: UnixStream,
    display: Ptr,
    session: Ptr,
    user_agent: String,
    views: HashMap<ViewId, View>,
    by_wpe: HashMap<usize, ViewId>,
    /// WebKitWebView 포인터 → 뷰 (wm-host 스킴 요청이 어느 뷰에서 왔는지)
    by_wv: HashMap<usize, ViewId>,
    /// DLL 의 HostReply 를 기다리는 wm-host 스킴 요청 (g_object_ref 한 WebKitURISchemeRequest)
    host_calls: HashMap<u64, Ptr>,
    next_host_call: u64,
    /// window.open 으로 생기는 새 엔진 뷰 번호 (POPUP_VIEW_BASE 부터)
    next_popup_view: ViewId,
    /// 앱의 결정을 기다리는 탐색: 결정 번호 → (WebKitPolicyDecision, 뷰, 주소, 메인 프레임으로 볼지)
    decisions: HashMap<u64, (Ptr, ViewId, String, bool)>,
    res: resource::State,
    dialogs: dialog::State,
    downloads: download::State,
    perms: perm::State,
    next_decision: u64,
    next_engine_nav: u64,
    main_loop: Ptr,
}

thread_local! {
    static HOST: RefCell<Option<Host>> = const { RefCell::new(None) };
}

fn with<R>(f: impl FnOnce(&mut Host) -> R) -> Option<R> {
    HOST.with(|h| h.borrow_mut().as_mut().map(f))
}

impl Host {
    fn send(&mut self, m: ToClient) {
        if let Err(e) = m.write_to(&mut self.out) {
            log!("보내기 실패: {e}");
            unsafe { g_main_loop_quit(self.main_loop) };
        }
    }
}

fn send(m: ToClient) {
    with(|h| h.send(m));
}

fn main() {
    let args: Vec<String> = std::env::args().collect();
    if args.len() < 3 {
        eprintln!("사용법: wm-webview-host <소켓 경로> <데이터 폴더>");
        std::process::exit(2);
    }
    let (sock, data_dir) = (&args[1], &args[2]);
    // GIO 가 초기화되기 전에 TLS 모듈 경로를 앞에 붙인다 (시스템이 gvfs·dconf 경로로 이미 채워 두는 경우가 많다)
    if let Some(p) = option_env!("WM_GIO_MODULES") {
        let v = match std::env::var("GIO_EXTRA_MODULES") {
            Ok(old) if !old.is_empty() => format!("{p}:{old}"),
            _ => p.to_string(),
        };
        std::env::set_var("GIO_EXTRA_MODULES", v);
    }
    let _ = std::fs::remove_file(sock);
    let listener = UnixListener::bind(sock).unwrap_or_else(|e| {
        log!("소켓 {sock} 열기 실패: {e}");
        std::process::exit(1)
    });
    // 앱 찾기용 표시 파일: DLL 이 연결 직후 매핑한다 (find_mapper)
    let marker = format!("{sock}.app");
    let _ = std::fs::write(&marker, [0u8; 4096]);
    log!("연결 대기 {sock}");
    let (mut stream, _) = listener.accept().expect("accept");
    let _ = std::fs::remove_file(sock);

    let (user_agent, language) = match ToHost::read_from(&mut stream) {
        Ok(ToHost::Hello { version, user_agent, language, args }) => {
            log!("Hello v{version} lang={language:?} args={args:?}");
            (user_agent, language)
        }
        other => {
            log!("첫 메시지가 Hello 가 아님: {other:?}");
            std::process::exit(1);
        }
    };
    let _ = language; // TODO: Accept-Language

    unsafe {
        wm_glue_install();
        let display = wpe_display_headless_new();
        let mut err: *mut GError = std::ptr::null_mut();
        if wpe_display_connect(display, &mut err) == 0 {
            log!("WPE 디스플레이 연결 실패: {}", if err.is_null() { String::new() } else { cstr((*err).message) });
            std::process::exit(1);
        }
        setup_web_process_extension();
        hostcall::register();
        resource::register();
        let data = c(&format!("{data_dir}/data"));
        let cache = c(&format!("{data_dir}/cache"));
        let session = webkit_network_session_new(data.as_ptr(), cache.as_ptr());
        cookies::setup(session, &format!("{data_dir}/data"));
        download::register(session);
        let main_loop = g_main_loop_new(std::ptr::null_mut(), 0);
        let out = stream.try_clone().expect("소켓 복제");
        HOST.with(|h| {
            *h.borrow_mut() = Some(Host {
                out,
                display,
                session,
                user_agent,
                views: HashMap::new(),
                by_wpe: HashMap::new(),
                by_wv: HashMap::new(),
                host_calls: HashMap::new(),
                next_host_call: 1,
                next_popup_view: POPUP_VIEW_BASE,
                decisions: HashMap::new(),
                res: resource::State::default(),
                dialogs: dialog::State::default(),
                downloads: download::State::default(),
                perms: perm::State::default(),
                next_decision: 1,
                next_engine_nav: 1 << 48,
                main_loop,
            })
        });
        send(ToClient::Ready { version: VERSION, engine: "WPE WebKit".into() });

        // 앱(Wine 프로세스)이 끝나면 같이 끝난다: Wine 은 소켓을 wineserver 도 쥐고 있어서, 앱이 죽어도
        // 같은 prefix 의 다른 프로그램이 wineserver 를 살려 두면 연결이 끊기지 않는다 (호스트가 계속 남았음)
        // 앱의 리눅스 PID: 앱 안에서 /proc/self 를 읽거나 소켓의 SO_PEERCRED 를 보면 wineserver 가 나온다 (파일 열기·연결을
        // wineserver 가 대신 함). 매핑은 앱 주소 공간에 생기므로, DLL 이 매핑한 표시 파일을 /proc/*/maps 에서 찾는다
        if let Some(pid) = args.get(3).and_then(|p| p.parse::<u32>().ok()).or_else(|| find_mapper(&marker)) {
            watch_app(pid);
        }

        // 읽기 스레드 → 메인 루프
        std::thread::spawn(move || loop {
            match ToHost::read_from(&mut stream) {
                Ok(m) => g_main_context_invoke(std::ptr::null_mut(), on_message, Box::into_raw(Box::new(Some(m))) as Ptr),
                Err(e) => {
                    log!("연결 끝: {e}");
                    g_main_context_invoke(std::ptr::null_mut(), on_message, Box::into_raw(Box::new(None::<ToHost>)) as Ptr);
                    return;
                }
            }
        });
        g_main_loop_run(main_loop);
    }
    // 프레임 파일 정리
    with(|h| {
        for v in h.views.values() {
            if let Some(s) = &v.shm {
                let _ = std::fs::remove_file(&s.path);
            }
        }
    });
    log!("끝");
}

/// 웹 프로세스 확장(wv-webext) 폴더: WM_WEBVIEW_WEBEXT_DIR, 없으면 <실행 파일>/../lib/wm-webview/webext
fn web_process_extension_dir() -> Option<String> {
    if let Ok(d) = std::env::var("WM_WEBVIEW_WEBEXT_DIR") {
        return Some(d);
    }
    let exe = std::env::current_exe().ok()?;
    let d = exe.parent()?.parent()?.join("lib/wm-webview/webext");
    d.is_dir().then(|| d.to_string_lossy().into_owned())
}

/// 확장 폴더와 붙일 헤더(Client Hints)를 정한다. 뷰(=웹 프로세스)를 만들기 전에 불러야 한다.
/// `initialize-web-process-extensions` 시그널 안에서 지정하면 그 웹 프로세스의 샌드박스 바인드 목록이 이미 정해진 뒤라
/// 폴더가 샌드박스 안에서 보이지 않는다 (확장이 아예 로드되지 않았음). 그래서 시작할 때 바로 지정한다.
unsafe fn setup_web_process_extension() {
    let Some(dir) = web_process_extension_dir() else {
        log!("웹 프로세스 확장 폴더 없음 → Client Hints 헤더 없이 동작");
        return;
    };
    let ctx = webkit_web_context_get_default();
    let d = c(&dir);
    webkit_web_context_set_web_process_extensions_directory(ctx, d.as_ptr());
    ua::set_init_data(None);
    log!("웹 프로세스 확장 {dir}");
}

unsafe extern "C" fn on_message(p: Ptr) -> gboolean {
    let m = *Box::from_raw(p as *mut Option<ToHost>);
    match m {
        Some(m) => handle(m),
        None => {
            with(|h| g_main_loop_quit(h.main_loop));
        }
    }
    0
}

pub(crate) fn view_ptrs(id: ViewId) -> Option<(Ptr, Ptr)> {
    with(|h| h.views.get(&id).map(|v| (v.wv, v.wpe))).flatten()
}

fn handle(m: ToHost) {
    unsafe {
        match m {
            ToHost::Hello { .. } => log!("Hello 가 두 번 옴"),
            ToHost::CreateView { view, width, height, scale } => create_view(view, width, height, scale),
            ToHost::DestroyView { view } => destroy_view(view),
            ToHost::Resize { view, width, height, .. } => {
                if let Some((_, wpe)) = view_ptrs(view) {
                    let t = wpe_view_get_toplevel(wpe);
                    if !t.is_null() {
                        wpe_toplevel_resize(t, width.max(1) as c_int, height.max(1) as c_int);
                    }
                }
            }
            ToHost::SetVisible { view, visible } => {
                if let Some((_, wpe)) = view_ptrs(view) {
                    wpe_view_set_visible(wpe, visible as gboolean);
                }
            }
            ToHost::Focus { view, focused } => {
                if let Some((_, wpe)) = view_ptrs(view) {
                    if focused {
                        wpe_view_focus_in(wpe)
                    } else {
                        wpe_view_focus_out(wpe)
                    }
                }
            }
            ToHost::Navigate { view, nav, uri } => {
                if let Some((wv, _)) = view_ptrs(view) {
                    with(|h| h.views.get_mut(&view).map(|v| v.pending_nav = Some(nav)));
                    let u = c(&uri);
                    webkit_web_view_load_uri(wv, u.as_ptr());
                }
            }
            ToHost::LoadHtml { view, nav, html } => {
                if let Some((wv, _)) = view_ptrs(view) {
                    with(|h| h.views.get_mut(&view).map(|v| v.pending_nav = Some(nav)));
                    let s = c(&html);
                    webkit_web_view_load_html(wv, s.as_ptr(), std::ptr::null());
                }
            }
            ToHost::Reload { view } => view_call(view, webkit_web_view_reload),
            ToHost::Stop { view } => view_call(view, webkit_web_view_stop_loading),
            ToHost::GoBack { view } => view_call(view, webkit_web_view_go_back),
            ToHost::GoForward { view } => view_call(view, webkit_web_view_go_forward),
            ToHost::Decide { decision, allow, .. } => {
                if let Some((d, view, uri, main)) = with(|h| h.decisions.remove(&decision)).flatten() {
                    let filtered = main
                        && allow
                        && with(|h| h.views.get(&view).is_some_and(|v| resource::matches(&v.filters, &uri))).unwrap_or(false);
                    if filtered {
                        // 문서 요청을 앱(WebResourceRequested)에 묻는다: 결정은 답이 올 때까지 붙잡아 둔다
                        resource::start_main(view, uri, d);
                    } else {
                        if allow {
                            webkit_policy_decision_use(d)
                        } else {
                            webkit_policy_decision_ignore(d)
                        }
                        g_object_unref(d);
                    }
                }
            }
            ToHost::ExecuteScript { view, req, script } => {
                if let Some((wv, _)) = view_ptrs(view) {
                    let s = c(&script);
                    let data = Box::into_raw(Box::new((view, req))) as Ptr;
                    webkit_web_view_evaluate_javascript(
                        wv,
                        s.as_ptr(),
                        -1,
                        std::ptr::null(),
                        std::ptr::null(),
                        std::ptr::null_mut(),
                        Some(on_script_done),
                        data,
                    );
                }
            }
            ToHost::AddUserScript { view, id, script } => {
                with(|h| {
                    if let Some(v) = h.views.get_mut(&view) {
                        let s = c(&script);
                        let us = webkit_user_script_new(
                            s.as_ptr(),
                            WEBKIT_USER_CONTENT_INJECT_ALL_FRAMES,
                            WEBKIT_USER_SCRIPT_INJECT_AT_DOCUMENT_START,
                            std::ptr::null(),
                            std::ptr::null(),
                        );
                        webkit_user_content_manager_add_script(v.ucm, us);
                        v.scripts.insert(id, us);
                    }
                });
            }
            ToHost::RemoveUserScript { view, id } => {
                with(|h| {
                    if let Some(v) = h.views.get_mut(&view) {
                        if let Some(us) = v.scripts.remove(&id) {
                            webkit_user_content_manager_remove_script(v.ucm, us);
                            webkit_user_script_unref(us);
                        }
                    }
                });
            }
            ToHost::PostWebMessage { view, json } => {
                if let Some((wv, _)) = view_ptrs(view) {
                    // json 은 그대로 JS 식이 된다 (DLL 이 문자열 메시지는 JSON 문자열로 바꿔 보낸다)
                    let s = c(&format!("window.__wmWebViewDispatch && window.__wmWebViewDispatch({json});"));
                    webkit_web_view_evaluate_javascript(
                        wv,
                        s.as_ptr(),
                        -1,
                        std::ptr::null(),
                        std::ptr::null(),
                        std::ptr::null_mut(),
                        None,
                        std::ptr::null_mut(),
                    );
                }
            }
            ToHost::SetUserAgent { view, user_agent } => {
                ua::set(view, &user_agent);
            }
            ToHost::SetScriptEnabled { view, enabled } => {
                if let Some((wv, _)) = view_ptrs(view) {
                    webkit_settings_set_enable_javascript(webkit_web_view_get_settings(wv), enabled as gboolean);
                }
            }
            ToHost::SetZoom { view, zoom } => {
                if let Some((wv, _)) = view_ptrs(view) {
                    webkit_web_view_set_zoom_level(wv, zoom);
                }
            }
            ToHost::Mouse { view, kind, button, x, y, modifiers, time } => mouse(view, kind, button, x, y, modifiers, time),
            ToHost::Wheel { view, x, y, dx, dy, modifiers, time } => {
                if let Some((_, wpe)) = view_ptrs(view) {
                    let e = wpe_event_scroll_new(wpe, WPE_INPUT_SOURCE_MOUSE, time, modifiers, dx, dy, 0, 0, x, y);
                    dispatch(wpe, e);
                }
            }
            ToHost::Key { view, down, keyval, keycode, modifiers, time } => {
                if let Some((_, wpe)) = view_ptrs(view) {
                    let ty = if down { WPE_EVENT_KEYBOARD_KEY_DOWN } else { WPE_EVENT_KEYBOARD_KEY_UP };
                    let e = wpe_event_keyboard_new(ty, wpe, WPE_INPUT_SOURCE_KEYBOARD, time, modifiers, keycode, keyval);
                    dispatch(wpe, e);
                }
            }
            ToHost::ImePreedit { view, text, cursor } => {
                if let Some((_, wpe)) = view_ptrs(view) {
                    let s = c(&text);
                    wm_im_set_preedit(wpe, s.as_ptr(), cursor);
                }
            }
            ToHost::ScriptDialogReply { req, accept, text, .. } => dialog::reply(req, accept, &text),
            ToHost::FileChooserReply { req, files, .. } => dialog::file_chooser_reply(req, &files),
            ToHost::DownloadDecide { id, path } => download::decide(id, &path),
            ToHost::DownloadCancel { id } => download::cancel(id),
            ToHost::ContextCommand { view, cmd } => menu::command(view, &cmd),
            ToHost::PermissionReply { req, allow } => perm::reply(req, allow),
            ToHost::ClipboardText { text } => {
                if let Some(display) = with(|h| h.display) {
                    let s = c(&text);
                    wm_clipboard_set_text(display, s.as_ptr());
                }
            }
            ToHost::ImeCommit { view, text } => {
                if let Some((_, wpe)) = view_ptrs(view) {
                    let s = c(&text);
                    wm_im_commit(wpe, s.as_ptr());
                }
            }
            ToHost::FrameDone { view, seq } => frame_done(view, seq),
            ToHost::GetCookies { view, req, uri } => cookies::get(view, req, &uri),
            ToHost::SetCookie { cookie, .. } => cookies::set(&cookie),
            ToHost::DeleteCookies { name, uri, domain, path, .. } => cookies::delete(name, &uri, domain, path),
            ToHost::DeleteAllCookies { .. } => cookies::delete(String::new(), "", String::new(), String::new()),
            ToHost::HostReply { view, req, json } => hostcall::reply(view, req, &json),
            ToHost::SetResourceFilters { view, filters } => {
                log!("뷰 {view:#x} 리소스 필터 {:?}", filters.lines().collect::<Vec<_>>());
                let wv = with(|h| {
                    h.views.get_mut(&view).map(|v| {
                        v.filters = filters.clone();
                        v.wv
                    })
                })
                .flatten();
                if let Some(wv) = wv {
                    resource::push_filters(wv, &filters);
                }
            }
            ToHost::ResourceResponse { req, status, reason, headers, body, .. } => {
                resource::response(req, status, &reason, &headers, &body)
            }
            ToHost::ResourceContinue { req, uri, method, headers, body, .. } => {
                resource::continue_(req, uri, method, headers, body)
            }
        }
    }
}

unsafe fn view_call(view: ViewId, f: unsafe extern "C" fn(Ptr)) {
    if let Some((wv, _)) = view_ptrs(view) {
        f(wv);
    }
}

unsafe fn mouse(view: ViewId, kind: MouseKind, button: u32, x: f64, y: f64, mods: u32, time: u32) {
    let Some((_, wpe)) = view_ptrs(view) else { return };
    let e = match kind {
        MouseKind::Move => wpe_event_pointer_move_new(WPE_EVENT_POINTER_MOVE, wpe, WPE_INPUT_SOURCE_MOUSE, time, mods, x, y, 0.0, 0.0),
        MouseKind::Leave => wpe_event_pointer_move_new(WPE_EVENT_POINTER_LEAVE, wpe, WPE_INPUT_SOURCE_MOUSE, time, mods, x, y, 0.0, 0.0),
        MouseKind::Down => {
            let n = wpe_view_compute_press_count(wpe, x, y, button, time);
            wpe_event_pointer_button_new(WPE_EVENT_POINTER_DOWN, wpe, WPE_INPUT_SOURCE_MOUSE, time, mods, button, x, y, n)
        }
        // WPE 는 UP 에 press_count 를 받지 않는다 (0 이 아니면 이벤트 생성이 실패해 널)
        MouseKind::Up => wpe_event_pointer_button_new(WPE_EVENT_POINTER_UP, wpe, WPE_INPUT_SOURCE_MOUSE, time, mods, button, x, y, 0),
    };
    dispatch(wpe, e);
}

/// 이벤트 전달. 생성이 실패하면(널) 버린다
unsafe fn dispatch(wpe: Ptr, e: Ptr) {
    if e.is_null() {
        log!("입력 이벤트 생성 실패");
        return;
    }
    wpe_view_event(wpe, e);
    wpe_event_unref(e);
}

unsafe fn create_view(id: ViewId, width: u32, height: u32, _scale: f64) {
    new_engine_view(id, std::ptr::null_mut(), width, height);
}

/// 새 창(팝업)용 뷰 번호: DLL 이 매기는 번호(1부터)와 겹치지 않게 위쪽 절반
const POPUP_VIEW_BASE: ViewId = 0x8000_0000;

/// 엔진 뷰 하나 만들기. `related` 가 있으면 그 뷰와 같은 웹 프로세스·세션을 쓰는 새 창(window.open 대상)
unsafe fn new_engine_view(id: ViewId, related: Ptr, width: u32, height: u32) -> Ptr {
    let Some((display, session, ua)) = with(|h| (h.display, h.session, h.user_agent.clone())) else {
        return std::ptr::null_mut();
    };
    let settings = webkit_settings_new();
    if !ua.is_empty() {
        let s = c(&ua);
        webkit_settings_set_user_agent(settings, s.as_ptr());
    }
    let ucm = webkit_user_content_manager_new();
    webkit_user_content_manager_register_script_message_handler(ucm, c"wmWebView".as_ptr(), std::ptr::null());
    // chrome.webview + navigator.userAgentData (Chromium 전용 API, WebView2 와 같은 brands)
    let poly = c(&format!("{}\n{POLYFILL}\n{}", wv_proto::identity::user_agent_data_js(), wv_proto::hostobj::JS));
    let us = webkit_user_script_new(
        poly.as_ptr(),
        WEBKIT_USER_CONTENT_INJECT_ALL_FRAMES,
        WEBKIT_USER_SCRIPT_INJECT_AT_DOCUMENT_START,
        std::ptr::null(),
        std::ptr::null(),
    );
    webkit_user_content_manager_add_script(ucm, us);
    webkit_user_script_unref(us);

    let wv = if related.is_null() {
        g_object_new(
            webkit_web_view_get_type(),
            c"display".as_ptr(),
            display,
            c"network-session".as_ptr(),
            session,
            c"settings".as_ptr(),
            settings,
            c"user-content-manager".as_ptr(),
            ucm,
            std::ptr::null::<c_char>(),
        )
    } else {
        // 디스플레이·세션은 related 의 것을 쓴다 (같이 주면 WebKit 이 경고하고 무시)
        g_object_new(
            webkit_web_view_get_type(),
            c"related-view".as_ptr(),
            related,
            c"settings".as_ptr(),
            settings,
            c"user-content-manager".as_ptr(),
            ucm,
            std::ptr::null::<c_char>(),
        )
    };
    g_object_unref(settings);
    let wpe = webkit_web_view_get_wpe_view(wv);
    let data = id as usize as Ptr;
    connect(wv, c"load-changed", on_load_changed as *const c_void, data);
    connect(wv, c"load-failed", on_load_failed as *const c_void, data);
    connect(wv, c"script-dialog", dialog::on_script_dialog as *const c_void, data);
    connect(wv, c"run-file-chooser", dialog::on_file_chooser as *const c_void, data);
    connect(wv, c"context-menu", menu::on_context_menu as *const c_void, data);
    connect(wv, c"permission-request", perm::on_permission as *const c_void, data);
    connect(wv, c"decide-policy", on_decide_policy as *const c_void, data);
    connect(wv, c"notify::title", on_notify_title as *const c_void, data);
    connect(wv, c"notify::uri", on_notify_uri as *const c_void, data);
    connect(wv, c"web-process-terminated", on_process_terminated as *const c_void, data);
    connect(wv, c"notify::is-web-process-responsive", on_responsive_changed as *const c_void, data);
    connect(wv, c"close", on_close as *const c_void, data);
    connect(wv, c"create", on_create as *const c_void, data);
    connect(ucm, c"script-message-received::wmWebView", on_script_message as *const c_void, data);

    let t = wpe_view_get_toplevel(wpe);
    if t.is_null() {
        log!("뷰 {id}: toplevel 없음");
    } else {
        wpe_toplevel_resize(t, width.max(1) as c_int, height.max(1) as c_int);
    }
    with(|h| {
        h.by_wpe.insert(wpe as usize, id);
        h.by_wv.insert(wv as usize, id);
        h.views.insert(
            id,
            View {
                wv,
                wpe,
                ucm,
                scripts: HashMap::new(),
                pending_nav: None,
                nav: 0,
                failed: false,
                shm: None,
                shm_n: 0,
                seq: 0,
                busy: false,
                pending_frame: None,
                filters: String::new(),
                alt_uri: None,
                ua_override: None,
                ua_script: std::ptr::null_mut(),
            },
        );
    });
    log!("뷰 {id:#x} 생성 {width}x{height}{}", if related.is_null() { "" } else { " (새 창)" });
    wv
}

unsafe fn destroy_view(id: ViewId) {
    if let Some(v) = with(|h| {
        let v = h.views.remove(&id);
        if let Some(v) = &v {
            h.by_wpe.remove(&(v.wpe as usize));
            h.by_wv.remove(&(v.wv as usize));
        }
        v
    })
    .flatten()
    {
        if !v.ua_script.is_null() {
            webkit_user_script_unref(v.ua_script);
        }
        for (_, us) in v.scripts {
            webkit_user_script_unref(us);
        }
        g_object_unref(v.wv);
        g_object_unref(v.ucm);
        if let Some(s) = v.shm {
            let _ = std::fs::remove_file(s.path);
        }
        resource::drop_view(id);
        dialog::drop_view(id);
        perm::drop_view(id);
        log!("뷰 {id} 닫음");
    }
}

fn id_of(data: Ptr) -> ViewId {
    data as usize as ViewId
}

unsafe extern "C" fn on_load_changed(wv: Ptr, event: c_int, data: Ptr) {
    let id = id_of(data);
    let nav = with(|h| h.views.get(&id).map(|v| v.nav)).flatten().unwrap_or(0);
    match event {
        WEBKIT_LOAD_STARTED => {
            let (filters, ua) = with(|h| {
                h.views.get_mut(&id).map(|v| {
                    v.failed = false;
                    (v.filters.clone(), v.ua_override.clone())
                })
            })
            .flatten()
            .unwrap_or_default();
            // 새 웹 프로세스일 수 있으니 필터를 다시 보낸다 (하위 리소스 요청보다 먼저 도착)
            if !filters.is_empty() {
                resource::push_filters(wv, &filters);
            }
            if let Some(ua) = ua {
                ua::push(wv, &ua);
            }
        }
        WEBKIT_LOAD_COMMITTED => {
            send(ToClient::SourceChanged { view: id, uri: cstr(webkit_web_view_get_uri(wv)), new_document: true });
            send(ToClient::ContentLoading { view: id, nav });
            send(ToClient::HistoryChanged {
                view: id,
                can_go_back: webkit_web_view_can_go_back(wv) != 0,
                can_go_forward: webkit_web_view_can_go_forward(wv) != 0,
            });
        }
        WEBKIT_LOAD_FINISHED => {
            let failed = with(|h| h.views.get(&id).map(|v| v.failed)).flatten().unwrap_or(false);
            if !failed {
                probe(wv);
                send(ToClient::DomContentLoaded { view: id, nav });
                send(ToClient::NavigationCompleted { view: id, nav, success: true, http_status: 200, error: 0 });
            }
        }
        _ => {}
    }
}

/// 시험용: WM_WEBVIEW_PROBE=<JS 식> 이면 로드가 끝날 때마다 실행해 결과를 기록
unsafe fn probe(wv: Ptr) {
    let Ok(js) = std::env::var("WM_WEBVIEW_PROBE") else { return };
    unsafe extern "C" fn done(wv: Ptr, res: Ptr, _data: Ptr) {
        let mut err: *mut GError = std::ptr::null_mut();
        let v = webkit_web_view_evaluate_javascript_finish(wv, res, &mut err);
        if v.is_null() {
            log!("PROBE 실패 {}", if err.is_null() { String::new() } else { cstr((*err).message) });
        } else {
            log!("PROBE {} → {}", cstr(webkit_web_view_get_uri(wv)), cstr_free(jsc_value_to_json(v, 0)));
            g_object_unref(v);
        }
    }
    let s = c(&js);
    webkit_web_view_evaluate_javascript(wv, s.as_ptr(), -1, std::ptr::null(), std::ptr::null(), std::ptr::null_mut(), Some(done), std::ptr::null_mut());
}

unsafe extern "C" fn on_load_failed(_wv: Ptr, _event: c_int, uri: *const c_char, err: *mut GError, data: Ptr) -> gboolean {
    let id = id_of(data);
    let nav = with(|h| {
        h.views.get_mut(&id).map(|v| {
            v.failed = true;
            v.nav
        })
    })
    .flatten()
    .unwrap_or(0);
    let (code, msg) = if err.is_null() { (0, String::new()) } else { ((*err).code, cstr((*err).message)) };
    let dom = if err.is_null() { String::new() } else { cstr(g_quark_to_string((*err).domain)) };
    log!("뷰 {id} 로드 실패 {} ({dom} {code}: {msg})", cstr(uri));
    send(ToClient::NavigationCompleted { view: id, nav, success: false, http_status: 0, error: code });
    1 // WebKit 오류 페이지를 띄우지 않는다 (그 로드의 완료가 성공으로 한 번 더 가지 않게)
}

unsafe extern "C" fn on_decide_policy(_wv: Ptr, decision: Ptr, ty: c_int, data: Ptr) -> gboolean {
    let id = id_of(data);
    if ty != WEBKIT_POLICY_DECISION_TYPE_NAVIGATION_ACTION {
        return 0; // 기본 처리 (새 창은 "create" 에서)
    }
    // TODO: 하위 프레임 탐색은 FrameNavigationStarting 으로 나눠야 한다 (웹 프로세스 확장 필요)
    let action = webkit_navigation_policy_decision_get_navigation_action(decision);
    let uri = cstr(webkit_uri_request_get_uri(webkit_navigation_action_get_request(action)));
    let user = webkit_navigation_action_is_user_gesture(action) != 0;
    let redirect = webkit_navigation_action_is_redirect(action) != 0;
    let nav_type = webkit_navigation_action_get_navigation_type(action);
    // 앱 응답(WebResourceRequested)으로 띄우는 문서: 이미 NavigationStarting 을 냈으니 그대로 진행
    let alt = with(|h| h.views.get_mut(&id).is_some_and(|v| v.alt_uri.as_deref() == Some(uri.as_str()) && v.alt_uri.take().is_some()));
    if alt == Some(true) {
        return 0;
    }
    let Some((nav, dec)) = with(|h| {
        let dec = h.next_decision;
        h.next_decision += 1;
        let engine_nav = h.next_engine_nav;
        let v = h.views.get_mut(&id)?;
        // 메인 프레임 추정: WebKit 이 프레임을 알려 주지 않는다. 앱의 Navigate 이거나 링크·폼·앞뒤·새로고침이면 메인으로 본다
        // (iframe src·스크립트 location 변경은 OTHER: 그 경우 리소스 필터는 웹 프로세스 확장 쪽에서 처리)
        let main = v.pending_nav.is_some() || nav_type != WEBKIT_NAVIGATION_TYPE_OTHER;
        let nav = match v.pending_nav.take() {
            Some(n) => n,
            None => {
                h.next_engine_nav += 1;
                engine_nav
            }
        };
        v.nav = nav;
        h.decisions.insert(dec, (g_object_ref(decision), id, uri.clone(), main));
        Some((nav, dec))
    })
    .flatten() else {
        return 0;
    };
    send(ToClient::NavigationStarting { view: id, nav, decision: dec, uri, user_initiated: user, redirected: redirect });
    1 // DLL 의 Decide 를 기다린다
}

unsafe extern "C" fn on_notify_title(wv: Ptr, _pspec: Ptr, data: Ptr) {
    send(ToClient::TitleChanged { view: id_of(data), title: cstr(webkit_web_view_get_title(wv)) });
}

unsafe extern "C" fn on_notify_uri(wv: Ptr, _pspec: Ptr, data: Ptr) {
    // 같은 문서 안 이동 (pushState, #해시). 새 문서는 COMMITTED 에서 보낸다
    if webkit_web_view_is_loading(wv) == 0 {
        let id = id_of(data);
        send(ToClient::SourceChanged { view: id, uri: cstr(webkit_web_view_get_uri(wv)), new_document: false });
        send(ToClient::HistoryChanged {
            view: id,
            can_go_back: webkit_web_view_can_go_back(wv) != 0,
            can_go_forward: webkit_web_view_can_go_forward(wv) != 0,
        });
    }
}

unsafe extern "C" fn on_process_terminated(_wv: Ptr, reason: c_int, data: Ptr) {
    log!("웹 프로세스 끝남 ({reason})");
    send(ToClient::ProcessFailed { view: id_of(data), reason: format!("{reason}") });
}

/// 웹 프로세스가 응답하지 않음 (WebKit 이 판단) → RENDER_PROCESS_UNRESPONSIVE
unsafe extern "C" fn on_responsive_changed(wv: Ptr, _pspec: Ptr, data: Ptr) {
    extern "C" {
        fn webkit_web_view_get_is_web_process_responsive(wv: Ptr) -> gboolean;
    }
    if webkit_web_view_get_is_web_process_responsive(wv) == 0 {
        log!("웹 프로세스 응답 없음");
        send(ToClient::ProcessFailed { view: id_of(data), reason: "unresponsive".into() });
    }
}

unsafe extern "C" fn on_close(_wv: Ptr, data: Ptr) {
    send(ToClient::WindowCloseRequested { view: id_of(data) });
}

/// window.open / target=_blank: 원래 뷰와 연결된 새 엔진 뷰를 바로 만들어 돌려주고 DLL 에 알린다.
/// DLL 은 앱의 결정(NewWindow 지정 / Handled / 기본 팝업)에 따라 이 뷰를 WebView 에 붙이거나 DestroyView 한다.
/// 결정 전에 이 뷰에서 나는 이벤트는 DLL 이 모아 둔다.
unsafe extern "C" fn on_create(wv: Ptr, action: Ptr, data: Ptr) -> Ptr {
    let uri = cstr(webkit_uri_request_get_uri(webkit_navigation_action_get_request(action)));
    let user = webkit_navigation_action_is_user_gesture(action) != 0;
    let Some(new_id) = with(|h| {
        let id = h.next_popup_view;
        h.next_popup_view += 1;
        id
    }) else {
        return std::ptr::null_mut();
    };
    let nw = new_engine_view(new_id, wv, 1, 1);
    if nw.is_null() {
        return std::ptr::null_mut();
    }
    send(ToClient::NewWindowRequested { view: id_of(data), decision: new_id as u64, uri, user_initiated: user });
    // WebKit 이 참조 하나를 가져간다 (transfer full). 우리 View 도 하나 쥔다
    g_object_ref(nw)
}

unsafe extern "C" fn on_script_message(_ucm: Ptr, value: Ptr, data: Ptr) {
    let id = id_of(data);
    let json = cstr_free(jsc_value_to_string(value));
    let source = view_ptrs(id).map(|(wv, _)| cstr(webkit_web_view_get_uri(wv))).unwrap_or_default();
    send(ToClient::WebMessage { view: id, source, json });
}

unsafe extern "C" fn on_script_done(wv: Ptr, res: Ptr, data: Ptr) {
    let (view, req) = *Box::from_raw(data as *mut (ViewId, u64));
    let mut err: *mut GError = std::ptr::null_mut();
    let v = webkit_web_view_evaluate_javascript_finish(wv, res, &mut err);
    let (ok, json) = if v.is_null() {
        let m = if err.is_null() { String::new() } else { cstr((*err).message) };
        if !err.is_null() {
            g_error_free(err);
        }
        (false, m)
    } else {
        let j = if jsc_value_is_undefined(v) != 0 { "null".to_string() } else { cstr_free(jsc_value_to_json(v, 0)) };
        g_object_unref(v);
        (true, if j.is_empty() { "null".into() } else { j })
    };
    send(ToClient::ScriptResult { view, req, ok, json });
}

// ---- 프레임 ----

#[no_mangle]
pub unsafe extern "C" fn wm_rs_frame(wpe: Ptr, data: *const u8, size: usize, width: c_int, height: c_int) {
    let Some(id) = with(|h| h.by_wpe.get(&(wpe as usize)).copied()).flatten() else { return };
    let px = std::slice::from_raw_parts(data, size);
    dump_frame(px, width, height);
    let busy = with(|h| h.views.get(&id).map(|v| v.busy)).flatten().unwrap_or(true);
    if busy {
        with(|h| h.views.get_mut(&id).map(|v| v.pending_frame = Some((px.to_vec(), width, height))));
    } else {
        write_frame(id, px, width, height);
    }
}

/// 시험용: WM_WEBVIEW_DUMP=<경로> 면 프레임마다 PPM(RGB)으로 덮어써 저장 (BGRA 가정).
/// 프레임 수도 같이 센다 (<경로>.count 파일)
fn dump_frame(px: &[u8], width: i32, height: i32) {
    use std::sync::atomic::{AtomicU64, Ordering};
    static COUNT: AtomicU64 = AtomicU64::new(0);
    let Some(path) = std::env::var_os("WM_WEBVIEW_DUMP") else { return };
    let n = COUNT.fetch_add(1, Ordering::Relaxed) + 1;
    if width <= 0 || height <= 0 {
        return;
    }
    let _ =std::fs::write(format!("{}.count", path.to_string_lossy()), format!("{n} {width}x{height}\n"));
    let mut out = format!("P6\n{width} {height}\n255\n").into_bytes();
    let stride = px.len() / height as usize;
    for y in 0..height as usize {
        for x in 0..width as usize {
            let p = &px[y * stride + x * 4..];
            out.extend_from_slice(&[p[2], p[1], p[0]]);
        }
    }
    match std::fs::write(&path, out) {
        Ok(()) => {}
        Err(e) => log!("프레임 저장 실패: {e}"),
    }
}

fn write_frame(id: ViewId, px: &[u8], width: i32, height: i32) {
    let msg = with(|h| {
        let pid = std::process::id();
        let v = h.views.get_mut(&id)?;
        let need_new = v.shm.as_ref().is_none_or(|s| s.width != width || s.height != height);
        if need_new {
            v.shm_n += 1;
            let path = format!("/dev/shm/wm-webview-{pid}-{id}-{}", v.shm_n);
            let file = match std::fs::OpenOptions::new().create(true).truncate(true).read(true).write(true).open(&path) {
                Ok(f) => f,
                Err(e) => {
                    log!("프레임 파일 {path}: {e}");
                    return None;
                }
            };
            let _ = file.set_len(px.len() as u64);
            if let Some(old) = v.shm.replace(Shm { file, path, width, height }) {
                let _ = std::fs::remove_file(old.path);
            }
        }
        let s = v.shm.as_ref()?;
        if let Err(e) = s.file.write_all_at(px, 0) {
            log!("프레임 쓰기: {e}");
            return None;
        }
        v.seq += 1;
        v.busy = true;
        let stride = if height > 0 { (px.len() / height as usize) as u32 } else { 0 };
        Some(ToClient::Frame { view: id, seq: v.seq, shm: s.path.clone(), width: width as u32, height: height as u32, stride })
    })
    .flatten();
    if let Some(m) = msg {
        send(m);
    }
}

fn frame_done(id: ViewId, _seq: u64) {
    let pending = with(|h| {
        let v = h.views.get_mut(&id)?;
        v.busy = false;
        v.pending_frame.take()
    })
    .flatten();
    if let Some((px, w, h)) = pending {
        write_frame(id, &px, w, h);
    }
}

/// glue.c 입력기 컨텍스트: 입력 중인 곳의 사각형
#[no_mangle]
pub unsafe extern "C" fn wm_rs_im_cursor_area(wpe: Ptr, x: c_int, y: c_int, width: c_int, height: c_int) {
    if let Some(id) = with(|h| h.by_wpe.get(&(wpe as usize)).copied()).flatten() {
        send(ToClient::ImeCursorArea { view: id, x, y, width, height });
    }
}

#[no_mangle]
pub unsafe extern "C" fn wm_rs_cursor(wpe: Ptr, name: *const c_char) {
    if let Some(id) = with(|h| h.by_wpe.get(&(wpe as usize)).copied()).flatten() {
        send(ToClient::Cursor { view: id, name: cstr(name) });
    }
}

#[allow(dead_code)]
fn flush() {
    with(|h| {
        let _ = h.out.flush();
    });
}

/// glue.c 클립보드: 페이지가 복사한 텍스트 → DLL (Windows 클립보드)
#[no_mangle]
pub unsafe extern "C" fn wm_rs_clipboard_copied(text: *const c_char) {
    send(ToClient::ClipboardText { text: cstr(text) });
}

/// 앱 프로세스를 1초마다 확인하다 없어지면(또는 PID 가 다른 프로세스로 재사용되면) 메인 루프를 끝낸다
fn watch_app(pid: u32) {
    /// /proc/<pid>/stat 의 시작 시각 (22번째 칸. 2번째 칸 이름에 공백이 있을 수 있어 ')' 뒤부터 센다)
    fn start_time(pid: u32) -> Option<String> {
        let s = std::fs::read_to_string(format!("/proc/{pid}/stat")).ok()?;
        s.rsplit_once(')')?.1.split_whitespace().nth(19).map(str::to_string)
    }
    let Some(started) = start_time(pid) else {
        log!("앱 프로세스 {pid} 를 찾을 수 없음 (감시 안 함)");
        return;
    };
    log!("앱 프로세스 {pid} 감시");
    std::thread::spawn(move || loop {
        std::thread::sleep(std::time::Duration::from_secs(1));
        if start_time(pid).as_deref() != Some(started.as_str()) {
            log!("앱 프로세스 {pid} 끝남 → 호스트도 끝냄");
            unsafe { g_main_context_invoke(std::ptr::null_mut(), on_message, Box::into_raw(Box::new(None::<ToHost>)) as Ptr) };
            return;
        }
    });
}

/// 표시 파일을 매핑한 프로세스 (= DLL 이 든 앱). DLL 은 Hello 전에 매핑하므로 Hello 뒤에 부른다
fn find_mapper(marker: &str) -> Option<u32> {
    let me = std::process::id();
    let found = std::fs::read_dir("/proc").ok()?.filter_map(|e| e.ok()?.file_name().to_str()?.parse::<u32>().ok()).find(|&pid| {
        pid != me && std::fs::read_to_string(format!("/proc/{pid}/maps")).is_ok_and(|m| m.lines().any(|l| l.ends_with(marker)))
    });
    let _ = std::fs::remove_file(marker);
    if found.is_none() {
        log!("표시 파일을 매핑한 앱 프로세스를 못 찾음 (앱 감시 안 함)");
    }
    found
}
