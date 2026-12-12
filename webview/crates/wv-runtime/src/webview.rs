//! ICoreWebView2 (최신 _29 까지 한 vtable).
//!
//! 호스트(wm-webview-host)가 연결돼 있으면 요청을 보내고, 호스트 이벤트([`on_host`])를 WebView2 이벤트로 바꾼다.
//! 호스트가 없으면 탐색 이벤트 순서만 흉내 내고 스크립트는 "null" 을 돌려준다 (시험용).

use crate::host::{uri_to_app, uri_to_engine, HostConn};
use crate::surface::Surface;
use crate::{args, env, settings, ui};
use std::cell::{Cell, RefCell};
use std::collections::HashMap;
use std::rc::Rc;
use windows_sys::Win32::Graphics::Gdi::InvalidateRect;
use windows_sys::Win32::UI::WindowsAndMessaging::SetWindowTextW;
use wv_com::strings::{from_wide, out_val, wide};
use wv_com::wv2::*;
use wv_com::*;
use wv_proto::{conv, ToClient, ToHost, ViewId};

thread_local! {
    /// (연결, 뷰) → WebView COM 포인터 (참조를 갖지 않는다. WebView 가 없어질 때 지운다)
    static VIEWS: RefCell<HashMap<(u32, ViewId), usize>> = RefCell::new(HashMap::new());
    /// 새 창(window.open)으로 호스트가 만든 엔진 뷰 중 아직 WebView 에 안 붙은 것 → 그동안 온 메시지
    static PENDING: RefCell<HashMap<(u32, ViewId), Vec<ToClient>>> = RefCell::new(HashMap::new());
}

pub struct WebView {
    env: ComPtr,
    settings: ComPtr,
    content: Cell<HWND>,
    surface: Box<Surface>,
    conn: Option<Rc<HostConn>>,
    /// 엔진 뷰 번호 (새 창에 붙으면 바뀐다. 설정 객체도 같은 것을 본다)
    view: Rc<Cell<ViewId>>,
    source: RefCell<String>,
    title: RefCell<String>,
    can_go_back: Cell<BOOL>,
    can_go_forward: Cell<BOOL>,
    next_nav: Cell<u64>,
    next_script: Cell<u64>,
    next_req: Cell<u64>,
    script_handlers: RefCell<HashMap<u64, ComPtr>>,
    cookie_handlers: RefCell<HashMap<u64, ComPtr>>,
    scripts: RefCell<Vec<(String, String)>>,
    host_objects: crate::dispatch::HostObjects,
    resource_filters: RefCell<Vec<(String, COREWEBVIEW2_WEB_RESOURCE_CONTEXT)>>,
    virtual_hosts: RefCell<Vec<(String, String, COREWEBVIEW2_HOST_RESOURCE_ACCESS_KIND)>>,
    events: Events,
    /// 엔진 뷰를 바꿔 붙일 때(새 창) 다시 보낼 상태
    size: Cell<(u32, u32)>,
    visible: Cell<bool>,
    zoom: Cell<f64>,
    /// WindowCloseRequested 때 우리 쪽에서 할 일 (기본 팝업 창 닫기)
    pub on_close: RefCell<Option<Box<dyn Fn()>>>,
}

impl EventSource for WebView {
    fn events(&self) -> &Events {
        &self.events
    }
}

impl Drop for WebView {
    fn drop(&mut self) {
        self.surface.detach();
        if let Some(c) = &self.conn {
            VIEWS.with(|v| v.borrow_mut().remove(&(c.id, self.view.get())));
            c.send(ToHost::DestroyView { view: self.view.get() });
        }
    }
}

impl WebView {
    /// `existing`: 호스트가 이미 만든 엔진 뷰(새 창)를 쓸 때. 없으면 새로 만들어 달라고 한다
    pub fn create(env: ComPtr, content: HWND, existing: Option<ViewId>) -> ComPtr {
        let conn = unsafe { Obj::<env::Environment>::from_this(env.as_ptr()) }.inner.conn.clone();
        let view = existing.unwrap_or_else(|| conn.as_ref().map_or(0, |c| c.new_view_id()));
        let surface = Surface::new(conn.clone(), view);
        let view_cell = Rc::new(Cell::new(view));
        surface.attach(content);
        let wv = WebView {
            env,
            settings: settings::Settings::create(conn.clone().map(|c| (c, view_cell.clone()))),
            content: Cell::new(content),
            surface,
            conn,
            view: view_cell,
            source: RefCell::new("about:blank".into()),
            title: RefCell::new(String::new()),
            can_go_back: Cell::new(0),
            can_go_forward: Cell::new(0),
            next_nav: Cell::new(1),
            next_script: Cell::new(1),
            next_req: Cell::new(1),
            script_handlers: Default::default(),
            cookie_handlers: Default::default(),
            scripts: Default::default(),
            host_objects: Default::default(),
            resource_filters: Default::default(),
            virtual_hosts: Default::default(),
            events: Default::default(),
            size: Cell::new((1, 1)),
            visible: Cell::new(true),
            zoom: Cell::new(1.0),
            on_close: Default::default(),
        };
        let p = Obj::new(wv);
        let w = me(p);
        let r = unsafe { ComPtr::from_owned(p).unwrap() };
        if let Some(c) = &w.conn {
            VIEWS.with(|v| v.borrow_mut().insert((c.id, view), p as usize));
            if existing.is_some() {
                replay_pending(c.id, view);
            } else {
                c.send(ToHost::CreateView { view, width: 1, height: 1, scale: 1.0 });
            }
        }
        r
    }

    /// 앱이 NewWindow 로 지정한 이 WebView 를 새 창 엔진 뷰(`pending`)에 다시 붙인다.
    /// 원래 엔진 뷰는 버리고, 크기·표시·확대·사용자 스크립트를 새 뷰에 다시 보낸 뒤 모아 둔 메시지를 재생한다.
    /// 다른 연결(다른 환경)의 WebView 면 붙일 수 없어 false
    pub fn adopt(this: *mut c_void, conn_id: u32, pending: ViewId) -> bool {
        let w = me(this);
        let Some(c) = w.conn.clone().filter(|c| c.id == conn_id) else { return false };
        let old = w.view.get();
        VIEWS.with(|v| {
            let mut v = v.borrow_mut();
            v.remove(&(c.id, old));
            v.insert((c.id, pending), this as usize);
        });
        c.send(ToHost::DestroyView { view: old });
        w.view.set(pending);
        w.surface.view.set(pending);
        let (width, height) = w.size.get();
        c.send(ToHost::Resize { view: pending, width, height, scale: 1.0 });
        c.send(ToHost::SetVisible { view: pending, visible: w.visible.get() });
        unsafe { Obj::<settings::Settings>::from_this(w.settings.as_ptr()) }.inner.push_all();
        if w.zoom.get() != 1.0 {
            c.send(ToHost::SetZoom { view: pending, zoom: w.zoom.get() });
        }
        for (id, script) in w.scripts.borrow().iter() {
            c.send(ToHost::AddUserScript { view: pending, id: id.clone(), script: script.clone() });
        }
        w.push_filters();
        wvlog!("새 창 뷰 {pending:#x} 를 WebView(뷰 {old}) 에 붙임");
        replay_pending(c.id, pending);
        true
    }

    /// 컨트롤러가 닫힘: 콘텐츠 창은 이미 없다
    pub fn closed(this: *mut c_void) {
        let w = me(this);
        w.content.set(std::ptr::null_mut());
        w.surface.detach();
    }

    pub fn resize(this: *mut c_void, width: i32, height: i32) {
        let w = me(this);
        let s = (width.max(1) as u32, height.max(1) as u32);
        w.size.set(s);
        w.send(ToHost::Resize { view: w.view.get(), width: s.0, height: s.1, scale: 1.0 });
    }

    pub fn set_visible(this: *mut c_void, visible: bool) {
        let w = me(this);
        w.visible.set(visible);
        w.send(ToHost::SetVisible { view: w.view.get(), visible });
    }

    pub fn set_zoom(this: *mut c_void, zoom: f64) {
        let w = me(this);
        w.zoom.set(zoom);
        w.send(ToHost::SetZoom { view: w.view.get(), zoom });
    }

    /// 키·마우스 앞뒤 버튼을 엔진보다 먼저 받을 함수 (컨트롤러가 정한다, None 이면 뗀다)
    pub fn set_input_hook(this: *mut c_void, f: Option<Box<dyn Fn(crate::surface::Input) -> bool>>) {
        *me(this).surface.on_input.borrow_mut() = f;
    }

    /// 쿠키 관리자 등 다른 객체가 이 WebView 의 연결로 보낼 때
    pub fn host_send(this: *mut c_void, f: impl FnOnce(ViewId) -> ToHost) {
        let w = me(this);
        if w.conn.is_some() {
            w.send(f(w.view.get()));
        }
    }

    /// 쿠키 조회. 결과(ToClient::Cookies)가 오면 처리기에 CookieList 를 넘긴다. 엔진이 없으면 빈 목록
    pub fn get_cookies(this: *mut c_void, uri: String, handler: ComPtr) {
        let w = me(this);
        if w.conn.is_none() {
            ui::post(move || unsafe {
                let l = crate::cookies::CookieList::create(Vec::new());
                com_call!(handler.as_ptr(), ICoreWebView2GetCookiesCompletedHandler, Invoke, S_OK, l);
                drop(ComPtr::from_owned(l));
            });
            return;
        }
        let req = w.next_req.get();
        w.next_req.set(req + 1);
        w.cookie_handlers.borrow_mut().insert(req, handler);
        w.send(ToHost::GetCookies { view: w.view.get(), req, uri });
    }

    fn send(&self, m: ToHost) {
        if let Some(c) = &self.conn {
            c.send(m);
        }
    }

    /// 앱 리소스 필터 + 가상 호스트(http/https 둘 다)를 호스트에 보낸다
    fn push_filters(&self) {
        let mut lines: Vec<String> = self.resource_filters.borrow().iter().map(|(u, _)| u.clone()).collect();
        for (host, _, _) in self.virtual_hosts.borrow().iter() {
            lines.push(format!("http://{host}/*"));
            lines.push(format!("https://{host}/*"));
        }
        self.send(ToHost::SetResourceFilters { view: self.view.get(), filters: lines.join("\n") });
    }

    fn next_nav_id(&self) -> u64 {
        let id = self.next_nav.get();
        self.next_nav.set(id + 1);
        id
    }

    fn show_source(&self) {
        let h = self.content.get();
        if !h.is_null() && self.conn.is_none() {
            let t = wide(&self.source.borrow());
            unsafe {
                SetWindowTextW(h, t.as_ptr());
                InvalidateRect(h, std::ptr::null(), 1);
            }
        }
    }
}

fn me<'a>(this: *mut c_void) -> &'a WebView {
    unsafe { &Obj::<WebView>::from_this(this).inner }
}

com_class!(WebView, ICoreWebView2_29, |vt| {
    ICoreWebView2_29::fill_events::<WebView>(vt);
    set!(vt, ICoreWebView2_29, get_Settings, get_settings);
    str_getter!(vt, ICoreWebView2_29, WebView, get_Source, |me| me.source.borrow().clone());
    set!(vt, ICoreWebView2_29, Navigate, navigate);
    set!(vt, ICoreWebView2_29, NavigateToString, navigate_to_string);
    set!(vt, ICoreWebView2_29, AddScriptToExecuteOnDocumentCreated, add_script);
    set!(vt, ICoreWebView2_29, RemoveScriptToExecuteOnDocumentCreated, remove_script);
    set!(vt, ICoreWebView2_29, ExecuteScript, execute_script);
    set!(vt, ICoreWebView2_29, Reload, reload);
    set!(vt, ICoreWebView2_29, PostWebMessageAsJson, post_json);
    set!(vt, ICoreWebView2_29, PostWebMessageAsString, post_string);
    getter!(vt, ICoreWebView2_29, WebView, get_BrowserProcessId: u32, |_me| std::process::id());
    getter!(vt, ICoreWebView2_29, WebView, get_CanGoBack: BOOL, |me| me.can_go_back.get());
    getter!(vt, ICoreWebView2_29, WebView, get_CanGoForward: BOOL, |me| me.can_go_forward.get());
    set!(vt, ICoreWebView2_29, GoBack, go_back);
    set!(vt, ICoreWebView2_29, GoForward, go_forward);
    set!(vt, ICoreWebView2_29, Stop, stop);
    str_getter!(vt, ICoreWebView2_29, WebView, get_DocumentTitle, |me| me.title.borrow().clone());
    set!(vt, ICoreWebView2_29, AddHostObjectToScript, add_host_object);
    set!(vt, ICoreWebView2_29, RemoveHostObjectFromScript, remove_host_object);
    set!(vt, ICoreWebView2_29, OpenDevToolsWindow, ok0);
    getter!(vt, ICoreWebView2_29, WebView, get_ContainsFullScreenElement: BOOL, |_me| 0);
    set!(vt, ICoreWebView2_29, AddWebResourceRequestedFilter, add_resource_filter);
    set!(vt, ICoreWebView2_29, RemoveWebResourceRequestedFilter, remove_resource_filter);
    set!(vt, ICoreWebView2_29, get_Environment, get_environment);
    set!(vt, ICoreWebView2_29, get_CookieManager, get_cookie_manager);
    set!(vt, ICoreWebView2_29, get_Profile, get_profile);
    set!(vt, ICoreWebView2_29, SetVirtualHostNameToFolderMapping, set_virtual_host);
    set!(vt, ICoreWebView2_29, ClearVirtualHostNameToFolderMapping, clear_virtual_host);
});

unsafe extern "system" fn ok0(_this: *mut c_void) -> HRESULT {
    S_OK
}

unsafe extern "system" fn get_settings(this: *mut c_void, out: *mut *mut c_void) -> HRESULT {
    out_val(out, me(this).settings.clone().into_raw())
}

unsafe extern "system" fn get_profile(this: *mut c_void, out: *mut *mut c_void) -> HRESULT {
    let env = me(this).env.as_ptr();
    let udf = Obj::<env::Environment>::from_this(env).inner.user_data_folder.borrow().clone();
    out_val(out, crate::profile::Profile::create(ComPtr::from_borrowed(this).unwrap(), &udf))
}

unsafe extern "system" fn get_cookie_manager(this: *mut c_void, out: *mut *mut c_void) -> HRESULT {
    out_val(out, crate::cookies::CookieManager::create(ComPtr::from_borrowed(this).unwrap()))
}

unsafe extern "system" fn get_environment(this: *mut c_void, out: *mut *mut c_void) -> HRESULT {
    out_val(out, me(this).env.clone().into_raw())
}

unsafe extern "system" fn navigate(this: *mut c_void, uri: LPCWSTR) -> HRESULT {
    let uri = from_wide(uri);
    wvlog!("Navigate({uri})");
    let w = me(this);
    let nav = w.next_nav_id();
    if w.conn.is_some() {
        w.send(ToHost::Navigate { view: w.view.get(), nav, uri: uri_to_engine(&uri) });
    } else {
        fake_navigation(this, nav, uri);
    }
    S_OK
}

unsafe extern "system" fn navigate_to_string(this: *mut c_void, html: LPCWSTR) -> HRESULT {
    let html = from_wide(html);
    wvlog!("NavigateToString({}자)", html.chars().count());
    let w = me(this);
    let nav = w.next_nav_id();
    if w.conn.is_some() {
        w.send(ToHost::LoadHtml { view: w.view.get(), nav, html });
    } else {
        fake_navigation(this, nav, "about:blank".into());
    }
    S_OK
}

unsafe extern "system" fn reload(this: *mut c_void) -> HRESULT {
    let w = me(this);
    if w.conn.is_some() {
        w.send(ToHost::Reload { view: w.view.get() });
    } else {
        let uri = w.source.borrow().clone();
        fake_navigation(this, w.next_nav_id(), uri);
    }
    S_OK
}

unsafe extern "system" fn stop(this: *mut c_void) -> HRESULT {
    let w = me(this);
    w.send(ToHost::Stop { view: w.view.get() });
    S_OK
}

unsafe extern "system" fn go_back(this: *mut c_void) -> HRESULT {
    let w = me(this);
    w.send(ToHost::GoBack { view: w.view.get() });
    S_OK
}

unsafe extern "system" fn go_forward(this: *mut c_void) -> HRESULT {
    let w = me(this);
    w.send(ToHost::GoForward { view: w.view.get() });
    S_OK
}

/// 엔진 없이: 탐색 이벤트를 차례로 비동기 발생
fn fake_navigation(this: *mut c_void, id: u64, uri: String) {
    let keep = unsafe { ComPtr::from_borrowed(this).unwrap() };
    ui::post(move || {
        let this = keep.as_ptr();
        if !navigation_starting(this, id, &uri, false, false) {
            return;
        }
        *me(this).source.borrow_mut() = uri.clone();
        me(this).show_source();
        source_changed(this, true);
        content_loading(this, id);
        fire!(me(this).events, "HistoryChanged", ICoreWebView2HistoryChangedEventHandler, this, std::ptr::null_mut());
        navigation_completed(this, id, true, 200, COREWEBVIEW2_WEB_ERROR_STATUS_UNKNOWN);
    });
}

/// NavigationStarting 을 발생시키고 앱이 취소했는지 돌려준다 (취소면 NavigationCompleted 까지 처리)
fn navigation_starting(this: *mut c_void, id: u64, uri: &str, user: bool, redirect: bool) -> bool {
    let w = me(this);
    let mut cancelled = false;
    args::with(
        args::NavigationStarting {
            uri: uri.into(),
            id,
            user_initiated: user as BOOL,
            redirected: redirect as BOOL,
            cancel: Cell::new(0),
            kind: COREWEBVIEW2_NAVIGATION_KIND_NEW_DOCUMENT,
        },
        |a| {
            fire!(w.events, "NavigationStarting", ICoreWebView2NavigationStartingEventHandler, this, a);
            cancelled = unsafe { Obj::<args::NavigationStarting>::from_this(a) }.inner.cancel.get() != 0;
        },
    );
    if cancelled {
        wvlog!("탐색 취소됨 {uri}");
        navigation_completed(this, id, false, 0, COREWEBVIEW2_WEB_ERROR_STATUS_OPERATION_CANCELED);
    }
    !cancelled
}

fn source_changed(this: *mut c_void, new_document: bool) {
    args::with(args::SourceChanged { new_document: new_document as BOOL }, |a| {
        fire!(me(this).events, "SourceChanged", ICoreWebView2SourceChangedEventHandler, this, a)
    });
}

fn content_loading(this: *mut c_void, id: u64) {
    args::with(args::ContentLoading { error_page: 0, id }, |a| {
        fire!(me(this).events, "ContentLoading", ICoreWebView2ContentLoadingEventHandler, this, a)
    });
}

fn navigation_completed(this: *mut c_void, id: u64, success: bool, http_status: i32, status: COREWEBVIEW2_WEB_ERROR_STATUS) {
    args::with(args::NavigationCompleted { success: success as BOOL, status, id, http_status }, |a| {
        fire!(me(this).events, "NavigationCompleted", ICoreWebView2NavigationCompletedEventHandler, this, a)
    });
}

/// 호스트 메시지 (UI 스레드)
pub fn on_host(conn: u32, m: ToClient) {
    let view = match &m {
        ToClient::Ready { .. } => return,
        ToClient::ClipboardText { text } => return crate::clipboard::copied(conn, &text),
        ToClient::DownloadProgress { id, received, total } => return crate::download::progress(conn, *id, *received, *total),
        ToClient::DownloadDone { id, ok, reason } => return crate::download::done(conn, *id, *ok, *reason),
        ToClient::Frame { view, .. }
        | ToClient::NavigationStarting { view, .. }
        | ToClient::SourceChanged { view, .. }
        | ToClient::ContentLoading { view, .. }
        | ToClient::DomContentLoaded { view, .. }
        | ToClient::NavigationCompleted { view, .. }
        | ToClient::TitleChanged { view, .. }
        | ToClient::HistoryChanged { view, .. }
        | ToClient::ScriptResult { view, .. }
        | ToClient::WebMessage { view, .. }
        | ToClient::NewWindowRequested { view, .. }
        | ToClient::WindowCloseRequested { view }
        | ToClient::Cursor { view, .. }
        | ToClient::ProcessFailed { view, .. }
        | ToClient::Cookies { view, .. }
        | ToClient::HostCall { view, .. }
        | ToClient::ImeCursorArea { view, .. }
        | ToClient::ResourceRequest { view, .. }
        | ToClient::ScriptDialog { view, .. }
        | ToClient::FileChooser { view, .. }
        | ToClient::DownloadStarting { view, .. }
        | ToClient::ContextMenu { view, .. }
        | ToClient::PermissionRequest { view, .. } => *view,
    };
    let Some(p) = VIEWS.with(|v| v.borrow().get(&(conn, view)).copied()) else {
        // 아직 WebView 에 안 붙은 새 창 뷰: 붙일 때까지 모아 둔다 (프레임은 마지막 것만)
        PENDING.with(|p| {
            if let Some(q) = p.borrow_mut().get_mut(&(conn, view)) {
                if matches!(m, ToClient::Frame { .. }) {
                    q.retain(|x| !matches!(x, ToClient::Frame { .. }));
                }
                q.push(m);
            }
        });
        return;
    };
    let this = p as *mut c_void;
    // 처리기 안에서 앱이 마지막 참조를 놓아도 끝까지 살아 있게
    let _keep = unsafe { ComPtr::from_borrowed(this) };
    let w = me(this);
    match m {
        ToClient::Frame { seq, shm, width, height, stride, .. } => w.surface.show_frame(seq, &shm, width, height, stride),
        ToClient::NavigationStarting { nav, decision, uri, user_initiated, redirected, .. } => {
            let allow = navigation_starting(this, nav, &uri_to_app(&uri), user_initiated, redirected);
            w.send(ToHost::Decide { view, decision, allow });
        }
        ToClient::SourceChanged { uri, new_document, .. } => {
            *w.source.borrow_mut() = uri_to_app(&uri);
            source_changed(this, new_document);
        }
        ToClient::ContentLoading { nav, .. } => content_loading(this, nav),
        ToClient::DomContentLoaded { nav, .. } => args::with(args::DomContentLoaded { id: nav }, |a| {
            fire!(w.events, "DOMContentLoaded", ICoreWebView2DOMContentLoadedEventHandler, this, a)
        }),
        ToClient::NavigationCompleted { nav, success, http_status, error, .. } => {
            if !success {
                wvlog!("탐색 실패 nav={nav} error={error}");
            }
            let status = if success {
                COREWEBVIEW2_WEB_ERROR_STATUS_UNKNOWN
            } else {
                COREWEBVIEW2_WEB_ERROR_STATUS_CONNECTION_ABORTED
            };
            navigation_completed(this, nav, success, http_status, status);
        }
        ToClient::TitleChanged { title, .. } => {
            wvlog!("제목: {title}");
            *w.title.borrow_mut() = title;
            fire!(w.events, "DocumentTitleChanged", ICoreWebView2DocumentTitleChangedEventHandler, this, std::ptr::null_mut());
        }
        ToClient::HistoryChanged { can_go_back, can_go_forward, .. } => {
            w.can_go_back.set(can_go_back as BOOL);
            w.can_go_forward.set(can_go_forward as BOOL);
            fire!(w.events, "HistoryChanged", ICoreWebView2HistoryChangedEventHandler, this, std::ptr::null_mut());
        }
        ToClient::ScriptResult { req, ok, json, .. } => {
            if let Some(h) = w.script_handlers.borrow_mut().remove(&req) {
                if !ok {
                    wvlog!("ExecuteScript 실패: {json}");
                }
                let s = wide(if ok { &json } else { "null" });
                unsafe { com_call!(h.as_ptr(), ICoreWebView2ExecuteScriptCompletedHandler, Invoke, S_OK, s.as_ptr()) };
            }
        }
        ToClient::WebMessage { source, json, .. } => args::with(args::WebMessage { source: uri_to_app(&source), json }, |a| {
            fire!(w.events, "WebMessageReceived", ICoreWebView2WebMessageReceivedEventHandler, this, a)
        }),
        ToClient::NewWindowRequested { decision, uri, user_initiated, .. } => {
            new_window_requested(this, conn, decision as ViewId, uri_to_app(&uri), user_initiated)
        }
        ToClient::WindowCloseRequested { .. } => {
            fire!(w.events, "WindowCloseRequested", ICoreWebView2WindowCloseRequestedEventHandler, this, std::ptr::null_mut());
            if let Some(f) = w.on_close.borrow().as_ref() {
                f();
            }
        }
        ToClient::Cursor { name, .. } => w.surface.set_cursor(&name),
        ToClient::ImeCursorArea { x, y, width, height, .. } => w.surface.set_ime_area(x, y, width, height),
        ToClient::PermissionRequest { req, kinds, uri, .. } => {
            let Some(conn) = w.conn.clone() else { return };
            let keep = unsafe { ComPtr::from_borrowed(this).unwrap() };
            let fire = Box::new(move |args: *mut c_void| {
                let w = me(keep.as_ptr());
                fire!(w.events, "PermissionRequested", ICoreWebView2PermissionRequestedEventHandler, keep.as_ptr(), args);
            });
            let owner = unsafe { windows_sys::Win32::UI::WindowsAndMessaging::GetAncestor(w.content.get(), windows_sys::Win32::UI::WindowsAndMessaging::GA_ROOT) };
            let kinds = kinds.split(',').filter_map(|k| k.parse().ok()).collect();
            crate::perm::ask(Rc::new(crate::perm::Request { fire, owner, conn, req, uri: uri_to_app(&uri), kinds }), 0);
        }
        ToClient::ContextMenu { context, link, image, can_back, can_forward, .. } => {
            let enabled = unsafe { Obj::<settings::Settings>::from_this(w.settings.as_ptr()) }.inner.context_menus.get() != 0;
            if enabled {
                use crate::ctxmenu::Choice;
                match crate::ctxmenu::show(w.content.get(), context, &uri_to_app(&link), &uri_to_app(&image), can_back, can_forward) {
                    Some(Choice::Engine(cmd)) => {
                        if cmd == "paste" {
                            if let Some(c) = &w.conn {
                                crate::clipboard::sync_to_host(c);
                            }
                        }
                        w.send(ToHost::ContextCommand { view: w.view.get(), cmd: cmd.into() });
                    }
                    Some(Choice::CopyText(t)) => {
                        crate::clipboard::write_text(ui::dispatch_hwnd(), &t);
                    }
                    None => {}
                }
            }
        }
        ToClient::DownloadStarting { id, uri, mime, disposition, suggested, total, .. } => {
            if let Some(c) = w.conn.clone() {
                crate::download::starting(this, &w.events, c, id, uri_to_app(&uri), mime, disposition, suggested, total);
            }
        }
        ToClient::FileChooser { req, multiple, accept, .. } => {
            let owner = unsafe { windows_sys::Win32::UI::WindowsAndMessaging::GetAncestor(w.content.get(), windows_sys::Win32::UI::WindowsAndMessaging::GA_ROOT) };
            let (conn, cur) = (w.conn.clone(), w.view.clone());
            wvlog!("파일 선택 (여러 개={multiple}, 형식 {:?})", accept.lines().collect::<Vec<_>>());
            let files = crate::filechooser::choose(owner, multiple, &accept);
            if let Some(c) = conn {
                c.send(ToHost::FileChooserReply { view: cur.get(), req, files: files.join("\n") });
            }
        }
        ToClient::ScriptDialog { req, kind, uri, message, default_text, .. } => {
            script_dialog(this, req, kind as COREWEBVIEW2_SCRIPT_DIALOG_KIND, uri_to_app(&uri), message, default_text)
        }
        ToClient::ResourceRequest { req, uri, method, headers, main, body, .. } => {
            resource_requested(this, req, crate::resource::RawRequest { uri: uri_to_app(&uri), method, headers, body }, main)
        }
        ToClient::ProcessFailed { reason, .. } => {
            // 웹 프로세스(우리의 렌더 프로세스). 호스트의 web-process-terminated 이유: 0 크래시, 1 메모리 초과, 2 API 로 끝냄
            let (kind, why) = match reason.as_str() {
                "unresponsive" => (COREWEBVIEW2_PROCESS_FAILED_KIND_RENDER_PROCESS_UNRESPONSIVE, COREWEBVIEW2_PROCESS_FAILED_REASON_UNRESPONSIVE),
                "1" => (COREWEBVIEW2_PROCESS_FAILED_KIND_RENDER_PROCESS_EXITED, COREWEBVIEW2_PROCESS_FAILED_REASON_OUT_OF_MEMORY),
                "2" => (COREWEBVIEW2_PROCESS_FAILED_KIND_RENDER_PROCESS_EXITED, COREWEBVIEW2_PROCESS_FAILED_REASON_TERMINATED),
                _ => (COREWEBVIEW2_PROCESS_FAILED_KIND_RENDER_PROCESS_EXITED, COREWEBVIEW2_PROCESS_FAILED_REASON_CRASHED),
            };
            process_failed(this, kind, why, 0, "WPE 웹 프로세스");
        }
        ToClient::HostCall { req, json, .. } => {
            let reply = w.host_objects.handle(&json);
            w.send(ToHost::HostReply { view, req, json: reply });
        }
        ToClient::Cookies { req, cookies, .. } => {
            wvlog!("쿠키 {}개 받음", cookies.len());
            if let Some(h) = w.cookie_handlers.borrow_mut().remove(&req) {
                let l = crate::cookies::CookieList::create(cookies);
                unsafe {
                    com_call!(h.as_ptr(), ICoreWebView2GetCookiesCompletedHandler, Invoke, S_OK, l);
                    drop(ComPtr::from_owned(l));
                }
            }
        }
        ToClient::Ready { .. } | ToClient::ClipboardText { .. } | ToClient::DownloadProgress { .. } | ToClient::DownloadDone { .. } => {}
    }
}

/// 필터에 걸린 요청: 가상 호스트면 폴더에서 바로, 앱 필터면 WebResourceRequested (지연이면 Complete 때) 뒤 답한다.
/// 앱이 응답을 안 주면 앱이 고쳤을 수 있는 요청으로 ResourceContinue (호스트가 원래대로 받는다)
fn resource_requested(this: *mut c_void, req: u64, raw: crate::resource::RawRequest, main: bool) {
    wvlog!("리소스 요청 #{req} {} {} (문서={main}, 본문 {}B)", raw.method, raw.uri, raw.body.len());
    use crate::resource;
    let w = me(this);
    let reply = move |w: &WebView, (status, reason, headers, body): (i32, String, String, Vec<u8>)| {
        w.send(ToHost::ResourceResponse { view: w.view.get(), req, status, reason, headers, body });
    };
    let go_on = move |w: &WebView, r: resource::RawRequest| {
        w.send(ToHost::ResourceContinue { view: w.view.get(), req, uri: uri_to_engine(&r.uri), method: r.method, headers: r.headers, body: r.body });
    };
    let vh = w.virtual_hosts.borrow().iter().find_map(|(h, f, _)| conv::virtual_host_path(h, &raw.uri).map(|rel| (f.clone(), rel)));
    if let Some((folder, rel)) = vh {
        reply(w, resource::virtual_host_file(&folder, &rel));
        return;
    }
    if !w.resource_filters.borrow().iter().any(|(f, _)| conv::uri_matches(f, &raw.uri)) {
        go_on(w, raw);
        return;
    }
    let request = Obj::new(resource::Request::from_raw(raw));
    let a = Obj::new(resource::RequestedArgs {
        request: unsafe { ComPtr::from_owned(request).unwrap() },
        response: RefCell::new(None),
        deferral: RefCell::new(None),
        context: if main { COREWEBVIEW2_WEB_RESOURCE_CONTEXT_DOCUMENT } else { COREWEBVIEW2_WEB_RESOURCE_CONTEXT_OTHER },
    });
    let args = unsafe { ComPtr::from_owned(a).unwrap() };
    fire!(w.events, "WebResourceRequested", ICoreWebView2WebResourceRequestedEventHandler, this, args.as_ptr());
    let finish = move |this: *mut c_void, args: &ComPtr| {
        let a = unsafe { &Obj::<resource::RequestedArgs>::from_this(args.as_ptr()).inner };
        let resp = a.response.borrow().clone();
        match resp {
            Some(r) => reply(me(this), unsafe { resource::response_parts(&r) }),
            None => go_on(me(this), unsafe { resource::Request::to_raw(&a.request) }),
        }
    };
    let deferral = unsafe { Obj::<resource::RequestedArgs>::from_this(args.as_ptr()) }.inner.deferral.borrow().clone();
    match deferral {
        Some(d) => {
            let keep = unsafe { ComPtr::from_borrowed(this).unwrap() };
            let a2 = args.clone();
            let slot = &unsafe { Obj::<args::Deferral>::from_this(d.as_ptr()) }.inner.on_complete;
            *slot.borrow_mut() = Some(Box::new(move || finish(keep.as_ptr(), &a2)));
        }
        None => finish(this, &args),
    }
}

/// 모아 둔 새 창 메시지 재생 (이제 VIEWS 에 붙어 있다)
fn replay_pending(conn: u32, view: ViewId) {
    if let Some(q) = PENDING.with(|p| p.borrow_mut().remove(&(conn, view))) {
        for m in q {
            on_host(conn, m);
        }
    }
}

/// window.open: 앱에 NewWindowRequested 를 알리고, 결정(지연이면 Complete 때)에 따라
/// NewWindow 로 지정된 WebView 에 붙이거나 / Handled 면 버리거나 / 아니면 기본 팝업 창을 연다
fn new_window_requested(this: *mut c_void, conn: u32, pending: ViewId, uri: String, user: bool) {
    wvlog!("NewWindowRequested {uri} (새 뷰 {pending:#x})");
    PENDING.with(|p| p.borrow_mut().insert((conn, pending), Vec::new()));
    let a = Obj::new(args::NewWindowRequested {
        uri: uri.clone(),
        user_initiated: user as BOOL,
        handled: Cell::new(0),
        new_window: Default::default(),
        deferral: Default::default(),
    });
    let args = unsafe { ComPtr::from_owned(a).unwrap() };
    let w = me(this);
    fire!(w.events, "NewWindowRequested", ICoreWebView2NewWindowRequestedEventHandler, this, args.as_ptr());
    let opener = unsafe { ComPtr::from_borrowed(this).unwrap() };
    let deferral = unsafe { Obj::<args::NewWindowRequested>::from_this(args.as_ptr()) }.inner.deferral.borrow().clone();
    match deferral {
        Some(d) => {
            let a2 = args.clone();
            let slot = &unsafe { Obj::<args::Deferral>::from_this(d.as_ptr()) }.inner.on_complete;
            *slot.borrow_mut() = Some(Box::new(move || decide_new_window(opener.as_ptr(), conn, pending, &uri, a2.as_ptr())));
        }
        None => decide_new_window(opener.as_ptr(), conn, pending, &uri, args.as_ptr()),
    }
}

fn decide_new_window(opener: *mut c_void, conn: u32, pending: ViewId, uri: &str, args: *mut c_void) {
    let a = unsafe { &Obj::<args::NewWindowRequested>::from_this(args).inner };
    let target = a.new_window.borrow().clone();
    if let Some(t) = target {
        if WebView::adopt(t.as_ptr(), conn, pending) {
            return;
        }
        // 다른 환경의 WebView: 엔진 뷰를 옮길 수 없으니 그쪽에서 주소를 연다
        wvlog!("NewWindow 가 다른 환경의 WebView → 그쪽에서 {uri} 탐색");
        drop_pending(opener, conn, pending);
        let u = wide(uri);
        unsafe { com_call!(t.as_ptr(), ICoreWebView2, Navigate, u.as_ptr()) };
        return;
    }
    if a.handled.get() != 0 {
        wvlog!("NewWindowRequested 처리됨 (창 안 염)");
        drop_pending(opener, conn, pending);
        return;
    }
    // 기본: 우리가 팝업 창을 연다
    let env = me(opener).env.clone();
    if crate::popup::open(env, pending, uri).is_none() {
        drop_pending(opener, conn, pending);
    }
}

fn drop_pending(opener: *mut c_void, conn: u32, pending: ViewId) {
    PENDING.with(|p| p.borrow_mut().remove(&(conn, pending)));
    me(opener).send(ToHost::DestroyView { view: pending });
}

pub fn on_host_lost(conn: u32) {
    let views: Vec<usize> = VIEWS.with(|v| v.borrow().iter().filter(|((c, _), _)| *c == conn).map(|(_, p)| *p).collect());
    // 종료 코드·PID 는 연결이 들고 있다 (어느 WebView 의 것이든 같은 연결)
    let info = views.first().and_then(|p| me(*p as *mut c_void).conn.clone()).map(|c| {
        c.mark_dead();
        (c.exit_code(), c.pid)
    });
    let (code, pid) = info.unwrap_or((None, 0));
    let failed = code != Some(0);
    wvlog!("호스트 연결 {conn} 끊김 (뷰 {}개, 종료 코드 {code:?})", views.len());
    for p in views {
        // 앱이 처리기 안에서 WebView 를 놓을 수 있으니 붙잡고 부른다
        let keep = unsafe { ComPtr::from_borrowed(p as *mut c_void).unwrap() };
        fail_pending(keep.as_ptr());
        let why = if failed { COREWEBVIEW2_PROCESS_FAILED_REASON_CRASHED } else { COREWEBVIEW2_PROCESS_FAILED_REASON_NORMAL_EXIT };
        process_failed(keep.as_ptr(), COREWEBVIEW2_PROCESS_FAILED_KIND_BROWSER_PROCESS_EXITED, why, code.unwrap_or(0) as i32, "wm-webview-host");
    }
    crate::env::browser_exited(conn, failed, pid);
}

/// ProcessFailed 이벤트
fn process_failed(this: *mut c_void, kind: COREWEBVIEW2_PROCESS_FAILED_KIND, reason: COREWEBVIEW2_PROCESS_FAILED_REASON, exit_code: i32, desc: &str) {
    let w = me(this);
    wvlog!("ProcessFailed 종류={kind} 이유={reason}");
    let a = Obj::new(args::ProcessFailed { kind, reason, exit_code, description: desc.into() });
    let a = unsafe { ComPtr::from_owned(a).unwrap() };
    fire!(w.events, "ProcessFailed", ICoreWebView2ProcessFailedEventHandler, this, a.as_ptr());
}

/// 호스트가 죽음: 답을 기다리던 처리기를 실패로 끝낸다 (앱이 영원히 기다리지 않게)
fn fail_pending(this: *mut c_void) {
    let w = me(this);
    const E_ABORT: HRESULT = 0x8000_4004u32 as HRESULT;
    let scripts: Vec<ComPtr> = w.script_handlers.borrow_mut().drain().map(|(_, h)| h).collect();
    let null = wide("null");
    for h in scripts {
        unsafe { com_call!(h.as_ptr(), ICoreWebView2ExecuteScriptCompletedHandler, Invoke, E_ABORT, null.as_ptr()) };
    }
    let cookies: Vec<ComPtr> = w.cookie_handlers.borrow_mut().drain().map(|(_, h)| h).collect();
    for h in cookies {
        unsafe { com_call!(h.as_ptr(), ICoreWebView2GetCookiesCompletedHandler, Invoke, E_ABORT, std::ptr::null_mut()) };
    }
}

unsafe extern "system" fn add_script(this: *mut c_void, js: LPCWSTR, handler: *mut c_void) -> HRESULT {
    let w = me(this);
    let n = w.next_script.get();
    w.next_script.set(n + 1);
    let id = n.to_string();
    let js = from_wide(js);
    wvlog!("AddScriptToExecuteOnDocumentCreated #{id} ({}자)", js.chars().count());
    w.send(ToHost::AddUserScript { view: w.view.get(), id: id.clone(), script: js.clone() });
    w.scripts.borrow_mut().push((id.clone(), js));
    if let Some(h) = ComPtr::from_borrowed(handler) {
        ui::post(move || {
            let s = wide(&id);
            com_call!(h.as_ptr(), ICoreWebView2AddScriptToExecuteOnDocumentCreatedCompletedHandler, Invoke, S_OK, s.as_ptr());
        });
    }
    S_OK
}

unsafe extern "system" fn remove_script(this: *mut c_void, id: LPCWSTR) -> HRESULT {
    let w = me(this);
    let id = from_wide(id);
    w.send(ToHost::RemoveUserScript { view: w.view.get(), id: id.clone() });
    w.scripts.borrow_mut().retain(|(i, _)| *i != id);
    S_OK
}

unsafe extern "system" fn execute_script(this: *mut c_void, js: LPCWSTR, handler: *mut c_void) -> HRESULT {
    let w = me(this);
    let js = from_wide(js);
    wvlog!("ExecuteScript({:?})", js.chars().take(120).collect::<String>());
    let h = ComPtr::from_borrowed(handler);
    if w.conn.is_some() {
        let req = w.next_req.get();
        w.next_req.set(req + 1);
        if let Some(h) = h {
            w.script_handlers.borrow_mut().insert(req, h);
        }
        w.send(ToHost::ExecuteScript { view: w.view.get(), req, script: js });
    } else if let Some(h) = h {
        ui::post(move || {
            let s = wide("null");
            com_call!(h.as_ptr(), ICoreWebView2ExecuteScriptCompletedHandler, Invoke, S_OK, s.as_ptr());
        });
    }
    S_OK
}

unsafe extern "system" fn post_json(this: *mut c_void, json: LPCWSTR) -> HRESULT {
    let w = me(this);
    w.send(ToHost::PostWebMessage { view: w.view.get(), json: from_wide(json) });
    S_OK
}

unsafe extern "system" fn post_string(this: *mut c_void, s: LPCWSTR) -> HRESULT {
    let w = me(this);
    w.send(ToHost::PostWebMessage { view: w.view.get(), json: conv::json_string(&from_wide(s)) });
    S_OK
}

unsafe extern "system" fn add_host_object(this: *mut c_void, name: LPCWSTR, obj: *mut VARIANT) -> HRESULT {
    let name = from_wide(name);
    let hr = me(this).host_objects.add(name.clone(), obj);
    wvlog!("AddHostObjectToScript({name}) → {hr:#x}");
    hr
}

unsafe extern "system" fn remove_host_object(this: *mut c_void, name: LPCWSTR) -> HRESULT {
    me(this).host_objects.remove(&from_wide(name));
    S_OK
}

unsafe extern "system" fn add_resource_filter(
    this: *mut c_void,
    uri: LPCWSTR,
    ctx: COREWEBVIEW2_WEB_RESOURCE_CONTEXT,
) -> HRESULT {
    let uri = from_wide(uri);
    wvlog!("AddWebResourceRequestedFilter({uri}, {ctx})");
    me(this).resource_filters.borrow_mut().push((uri, ctx));
    me(this).push_filters();
    S_OK
}

unsafe extern "system" fn remove_resource_filter(
    this: *mut c_void,
    uri: LPCWSTR,
    ctx: COREWEBVIEW2_WEB_RESOURCE_CONTEXT,
) -> HRESULT {
    let uri = from_wide(uri);
    me(this).resource_filters.borrow_mut().retain(|(u, c)| !(*u == uri && *c == ctx));
    me(this).push_filters();
    S_OK
}

unsafe extern "system" fn set_virtual_host(
    this: *mut c_void,
    host: LPCWSTR,
    folder: LPCWSTR,
    access: COREWEBVIEW2_HOST_RESOURCE_ACCESS_KIND,
) -> HRESULT {
    let (host, folder) = (from_wide(host), from_wide(folder));
    wvlog!("SetVirtualHostNameToFolderMapping({host} → {folder}, {access})");
    me(this).virtual_hosts.borrow_mut().push((host, folder, access));
    me(this).push_filters();
    S_OK
}

unsafe extern "system" fn clear_virtual_host(this: *mut c_void, host: LPCWSTR) -> HRESULT {
    let host = from_wide(host);
    me(this).virtual_hosts.borrow_mut().retain(|(h, _, _)| *h != host);
    me(this).push_filters();
    S_OK
}

/// JS 대화 상자: 기본 대화 상자가 켜져 있으면(기본값) 우리가 띄우고, 꺼져 있으면 ScriptDialogOpening 으로 앱에 넘긴다.
/// 답은 연결·뷰 번호로 보낸다 (대화 상자가 떠 있는 동안 WebView 가 없어질 수 있다)
fn script_dialog(this: *mut c_void, req: u64, kind: COREWEBVIEW2_SCRIPT_DIALOG_KIND, uri: String, message: String, default_text: String) {
    let w = me(this);
    let Some(conn) = w.conn.clone() else { return };
    let view = w.view.clone();
    let reply = move |accept: bool, text: String| conn.send(ToHost::ScriptDialogReply { view: view.get(), req, accept, text });
    let defaults = unsafe { Obj::<settings::Settings>::from_this(w.settings.as_ptr()) }.inner.script_dialogs.get() != 0;
    wvlog!("JS 대화 상자 {kind} (기본={defaults}) {uri}");
    if defaults {
        let owner = unsafe { windows_sys::Win32::UI::WindowsAndMessaging::GetAncestor(w.content.get(), windows_sys::Win32::UI::WindowsAndMessaging::GA_ROOT) };
        let (accept, text) = crate::jsdialog::show(owner, kind, &uri, &message, &default_text);
        reply(accept, text);
        return;
    }
    let a = Obj::new(args::ScriptDialogOpening {
        uri,
        kind,
        message,
        default_text: default_text.clone(),
        accepted: Cell::new(false),
        result_text: RefCell::new(default_text),
        deferral: RefCell::new(None),
    });
    let args = unsafe { ComPtr::from_owned(a).unwrap() };
    fire!(w.events, "ScriptDialogOpening", ICoreWebView2ScriptDialogOpeningEventHandler, this, args.as_ptr());
    let finish = move |args: &ComPtr| {
        let a = unsafe { &Obj::<args::ScriptDialogOpening>::from_this(args.as_ptr()).inner };
        reply(a.accepted.get(), a.result_text.borrow().clone());
    };
    let deferral = unsafe { Obj::<args::ScriptDialogOpening>::from_this(args.as_ptr()) }.inner.deferral.borrow().clone();
    match deferral {
        Some(d) => {
            let a2 = args.clone();
            let slot = &unsafe { Obj::<args::Deferral>::from_this(d.as_ptr()) }.inner.on_complete;
            *slot.borrow_mut() = Some(Box::new(move || finish(&a2)));
        }
        None => finish(&args),
    }
}
