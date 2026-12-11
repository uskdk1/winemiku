//! ICoreWebView2 (최신 _29 까지 한 vtable).
//!
//! 엔진이 붙기 전 단계: 탐색은 이벤트 순서만 흉내 낸다 (Starting → SourceChanged → ContentLoading →
//! HistoryChanged → NavigationCompleted). 스크립트 실행은 "null" 을 돌려준다.

use crate::{args, settings, ui};
use std::cell::{Cell, RefCell};
use windows_sys::Win32::Graphics::Gdi::InvalidateRect;
use windows_sys::Win32::UI::WindowsAndMessaging::SetWindowTextW;
use wv_com::strings::{from_wide, out_val, wide};
use wv_com::wv2::*;
use wv_com::*;

pub struct WebView {
    env: ComPtr,
    settings: ComPtr,
    content: Cell<HWND>,
    source: RefCell<String>,
    title: RefCell<String>,
    next_nav: Cell<u64>,
    next_script: Cell<u64>,
    scripts: RefCell<Vec<(String, String)>>,
    host_objects: RefCell<Vec<String>>,
    resource_filters: RefCell<Vec<(String, COREWEBVIEW2_WEB_RESOURCE_CONTEXT)>>,
    virtual_hosts: RefCell<Vec<(String, String, COREWEBVIEW2_HOST_RESOURCE_ACCESS_KIND)>>,
    events: Events,
}

impl EventSource for WebView {
    fn events(&self) -> &Events {
        &self.events
    }
}

impl WebView {
    pub fn create(env: ComPtr, content: HWND) -> ComPtr {
        let wv = WebView {
            env,
            settings: settings::Settings::create(),
            content: Cell::new(content),
            source: RefCell::new("about:blank".into()),
            title: RefCell::new(String::new()),
            next_nav: Cell::new(1),
            next_script: Cell::new(1),
            scripts: Default::default(),
            host_objects: Default::default(),
            resource_filters: Default::default(),
            virtual_hosts: Default::default(),
            events: Default::default(),
        };
        unsafe { ComPtr::from_owned(Obj::new(wv)).unwrap() }
    }

    /// 컨트롤러가 닫힘: 콘텐츠 창은 이미 없다
    pub fn closed(this: *mut c_void) {
        me(this).content.set(std::ptr::null_mut());
    }

    fn show_source(&self) {
        let h = self.content.get();
        if !h.is_null() {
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
    getter!(vt, ICoreWebView2_29, WebView, get_CanGoBack: BOOL, |_me| 0);
    getter!(vt, ICoreWebView2_29, WebView, get_CanGoForward: BOOL, |_me| 0);
    set!(vt, ICoreWebView2_29, GoBack, ok0);
    set!(vt, ICoreWebView2_29, GoForward, ok0);
    set!(vt, ICoreWebView2_29, Stop, ok0);
    str_getter!(vt, ICoreWebView2_29, WebView, get_DocumentTitle, |me| me.title.borrow().clone());
    set!(vt, ICoreWebView2_29, AddHostObjectToScript, add_host_object);
    set!(vt, ICoreWebView2_29, RemoveHostObjectFromScript, remove_host_object);
    set!(vt, ICoreWebView2_29, OpenDevToolsWindow, ok0);
    getter!(vt, ICoreWebView2_29, WebView, get_ContainsFullScreenElement: BOOL, |_me| 0);
    set!(vt, ICoreWebView2_29, AddWebResourceRequestedFilter, add_resource_filter);
    set!(vt, ICoreWebView2_29, RemoveWebResourceRequestedFilter, remove_resource_filter);
    set!(vt, ICoreWebView2_29, get_Environment, get_environment);
    set!(vt, ICoreWebView2_29, SetVirtualHostNameToFolderMapping, set_virtual_host);
    set!(vt, ICoreWebView2_29, ClearVirtualHostNameToFolderMapping, clear_virtual_host);
});

unsafe extern "system" fn ok0(_this: *mut c_void) -> HRESULT {
    S_OK
}

unsafe extern "system" fn get_settings(this: *mut c_void, out: *mut *mut c_void) -> HRESULT {
    out_val(out, me(this).settings.clone().into_raw())
}

unsafe extern "system" fn get_environment(this: *mut c_void, out: *mut *mut c_void) -> HRESULT {
    out_val(out, me(this).env.clone().into_raw())
}

unsafe extern "system" fn navigate(this: *mut c_void, uri: LPCWSTR) -> HRESULT {
    let uri = from_wide(uri);
    wvlog!("Navigate({uri})");
    start_navigation(this, uri);
    S_OK
}

unsafe extern "system" fn navigate_to_string(this: *mut c_void, html: LPCWSTR) -> HRESULT {
    let html = from_wide(html);
    wvlog!("NavigateToString({}자)", html.chars().count());
    start_navigation(this, "about:blank".into());
    S_OK
}

unsafe extern "system" fn reload(this: *mut c_void) -> HRESULT {
    let uri = me(this).source.borrow().clone();
    start_navigation(this, uri);
    S_OK
}

/// 탐색 이벤트를 차례로 비동기 발생
fn start_navigation(this: *mut c_void, uri: String) {
    let w = me(this);
    let id = w.next_nav.get();
    w.next_nav.set(id + 1);
    let keep = unsafe { ComPtr::from_borrowed(this).unwrap() };
    ui::post(move || {
        let this = keep.as_ptr();
        let w = me(this);
        let mut cancelled = false;
        args::with(
            args::NavigationStarting {
                uri: uri.clone(),
                id,
                user_initiated: 0,
                redirected: 0,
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
            args::with(
                args::NavigationCompleted {
                    success: 0,
                    status: COREWEBVIEW2_WEB_ERROR_STATUS_OPERATION_CANCELED,
                    id,
                    http_status: 0,
                },
                |a| fire!(w.events, "NavigationCompleted", ICoreWebView2NavigationCompletedEventHandler, this, a),
            );
            return;
        }
        *w.source.borrow_mut() = uri.clone();
        w.show_source();
        args::with(args::SourceChanged { new_document: 1 }, |a| {
            fire!(w.events, "SourceChanged", ICoreWebView2SourceChangedEventHandler, this, a)
        });
        args::with(args::ContentLoading { error_page: 0, id }, |a| {
            fire!(w.events, "ContentLoading", ICoreWebView2ContentLoadingEventHandler, this, a)
        });
        fire!(w.events, "HistoryChanged", ICoreWebView2HistoryChangedEventHandler, this, std::ptr::null_mut());
        args::with(
            args::NavigationCompleted { success: 1, status: COREWEBVIEW2_WEB_ERROR_STATUS_UNKNOWN, id, http_status: 200 },
            |a| fire!(w.events, "NavigationCompleted", ICoreWebView2NavigationCompletedEventHandler, this, a),
        );
    });
}

unsafe extern "system" fn add_script(this: *mut c_void, js: LPCWSTR, handler: *mut c_void) -> HRESULT {
    let w = me(this);
    let n = w.next_script.get();
    w.next_script.set(n + 1);
    let id = n.to_string();
    let js = from_wide(js);
    wvlog!("AddScriptToExecuteOnDocumentCreated #{id} ({}자)", js.chars().count());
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
    let id = from_wide(id);
    me(this).scripts.borrow_mut().retain(|(i, _)| *i != id);
    S_OK
}

unsafe extern "system" fn execute_script(_this: *mut c_void, js: LPCWSTR, handler: *mut c_void) -> HRESULT {
    let js = from_wide(js);
    wvlog!("ExecuteScript({:?})", js.chars().take(120).collect::<String>());
    if let Some(h) = ComPtr::from_borrowed(handler) {
        ui::post(move || {
            let s = wide("null");
            com_call!(h.as_ptr(), ICoreWebView2ExecuteScriptCompletedHandler, Invoke, S_OK, s.as_ptr());
        });
    }
    S_OK
}

unsafe extern "system" fn post_json(_this: *mut c_void, json: LPCWSTR) -> HRESULT {
    wvlog!("PostWebMessageAsJson({})", from_wide(json).chars().take(120).collect::<String>());
    S_OK
}

unsafe extern "system" fn post_string(_this: *mut c_void, s: LPCWSTR) -> HRESULT {
    wvlog!("PostWebMessageAsString({})", from_wide(s).chars().take(120).collect::<String>());
    S_OK
}

unsafe extern "system" fn add_host_object(this: *mut c_void, name: LPCWSTR, _obj: *mut VARIANT) -> HRESULT {
    let name = from_wide(name);
    wvlog!("AddHostObjectToScript({name}) — 아직 스크립트에 노출 안 함");
    me(this).host_objects.borrow_mut().push(name);
    S_OK
}

unsafe extern "system" fn remove_host_object(this: *mut c_void, name: LPCWSTR) -> HRESULT {
    let name = from_wide(name);
    me(this).host_objects.borrow_mut().retain(|n| *n != name);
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
    S_OK
}

unsafe extern "system" fn remove_resource_filter(
    this: *mut c_void,
    uri: LPCWSTR,
    ctx: COREWEBVIEW2_WEB_RESOURCE_CONTEXT,
) -> HRESULT {
    let uri = from_wide(uri);
    me(this).resource_filters.borrow_mut().retain(|(u, c)| !(*u == uri && *c == ctx));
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
    S_OK
}

unsafe extern "system" fn clear_virtual_host(this: *mut c_void, host: LPCWSTR) -> HRESULT {
    let host = from_wide(host);
    me(this).virtual_hosts.borrow_mut().retain(|(h, _, _)| *h != host);
    S_OK
}
