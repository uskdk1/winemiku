//! ICoreWebView2Settings (최신 9 까지). 값을 보관하고, 엔진이 쓰는 값(UA, 스크립트 켜기)은 바뀔 때 호스트에 보낸다.

use crate::host::HostConn;
use std::cell::{Cell, RefCell};
use std::rc::Rc;
use wv_proto::{ToHost, ViewId};
use wv_com::wv2::*;
use wv_com::*;

pub struct Settings {
    pub script: Cell<BOOL>,
    pub web_message: Cell<BOOL>,
    pub script_dialogs: Cell<BOOL>,
    pub status_bar: Cell<BOOL>,
    pub dev_tools: Cell<BOOL>,
    pub context_menus: Cell<BOOL>,
    pub host_objects: Cell<BOOL>,
    pub zoom_control: Cell<BOOL>,
    pub error_page: Cell<BOOL>,
    pub user_agent: RefCell<String>,
    pub accelerator_keys: Cell<BOOL>,
    pub password_autosave: Cell<BOOL>,
    pub general_autofill: Cell<BOOL>,
    pub pinch_zoom: Cell<BOOL>,
    pub swipe_navigation: Cell<BOOL>,
    pub hidden_pdf_toolbar: Cell<COREWEBVIEW2_PDF_TOOLBAR_ITEMS>,
    pub reputation_checking: Cell<BOOL>,
    pub non_client_region: Cell<BOOL>,
    /// 이 설정의 WebView 가 쓰는 호스트 연결과 엔진 뷰 번호 (엔진 없이 돌 때는 None)
    link: Option<(Rc<HostConn>, Rc<Cell<ViewId>>)>,
}

/// Edge WebView2 와 같은 기본 UA (사이트가 Chromium/Edge 로 판정하게). 값은 wv_proto::identity 한 곳에서
pub const DEFAULT_USER_AGENT: &str = wv_proto::identity::USER_AGENT;

impl Settings {
    pub fn create(link: Option<(Rc<HostConn>, Rc<Cell<ViewId>>)>) -> ComPtr {
        let s = Settings {
            script: Cell::new(1),
            web_message: Cell::new(1),
            script_dialogs: Cell::new(1),
            status_bar: Cell::new(1),
            dev_tools: Cell::new(1),
            context_menus: Cell::new(1),
            host_objects: Cell::new(1),
            zoom_control: Cell::new(1),
            error_page: Cell::new(1),
            user_agent: RefCell::new(DEFAULT_USER_AGENT.to_string()),
            accelerator_keys: Cell::new(1),
            password_autosave: Cell::new(0),
            general_autofill: Cell::new(1),
            pinch_zoom: Cell::new(1),
            swipe_navigation: Cell::new(1),
            hidden_pdf_toolbar: Cell::new(0),
            reputation_checking: Cell::new(1),
            non_client_region: Cell::new(0),
            link,
        };
        unsafe { ComPtr::from_owned(Obj::new(s)).unwrap() }
    }
}

com_class!(Settings, ICoreWebView2Settings9, |vt| {
    getter!(vt, ICoreWebView2Settings9, Settings, get_IsScriptEnabled: BOOL, |me| me.script.get());
    set!(vt, ICoreWebView2Settings9, put_IsScriptEnabled, put_script);
    prop!(vt, ICoreWebView2Settings9, Settings, get_IsWebMessageEnabled, put_IsWebMessageEnabled, web_message: BOOL);
    prop!(vt, ICoreWebView2Settings9, Settings, get_AreDefaultScriptDialogsEnabled, put_AreDefaultScriptDialogsEnabled, script_dialogs: BOOL);
    prop!(vt, ICoreWebView2Settings9, Settings, get_IsStatusBarEnabled, put_IsStatusBarEnabled, status_bar: BOOL);
    prop!(vt, ICoreWebView2Settings9, Settings, get_AreDevToolsEnabled, put_AreDevToolsEnabled, dev_tools: BOOL);
    prop!(vt, ICoreWebView2Settings9, Settings, get_AreDefaultContextMenusEnabled, put_AreDefaultContextMenusEnabled, context_menus: BOOL);
    prop!(vt, ICoreWebView2Settings9, Settings, get_AreHostObjectsAllowed, put_AreHostObjectsAllowed, host_objects: BOOL);
    prop!(vt, ICoreWebView2Settings9, Settings, get_IsZoomControlEnabled, put_IsZoomControlEnabled, zoom_control: BOOL);
    prop!(vt, ICoreWebView2Settings9, Settings, get_IsBuiltInErrorPageEnabled, put_IsBuiltInErrorPageEnabled, error_page: BOOL);
    set!(vt, ICoreWebView2Settings9, get_UserAgent, get_user_agent);
    set!(vt, ICoreWebView2Settings9, put_UserAgent, put_user_agent);
    prop!(vt, ICoreWebView2Settings9, Settings, get_AreBrowserAcceleratorKeysEnabled, put_AreBrowserAcceleratorKeysEnabled, accelerator_keys: BOOL);
    prop!(vt, ICoreWebView2Settings9, Settings, get_IsPasswordAutosaveEnabled, put_IsPasswordAutosaveEnabled, password_autosave: BOOL);
    prop!(vt, ICoreWebView2Settings9, Settings, get_IsGeneralAutofillEnabled, put_IsGeneralAutofillEnabled, general_autofill: BOOL);
    prop!(vt, ICoreWebView2Settings9, Settings, get_IsPinchZoomEnabled, put_IsPinchZoomEnabled, pinch_zoom: BOOL);
    prop!(vt, ICoreWebView2Settings9, Settings, get_IsSwipeNavigationEnabled, put_IsSwipeNavigationEnabled, swipe_navigation: BOOL);
    prop!(vt, ICoreWebView2Settings9, Settings, get_HiddenPdfToolbarItems, put_HiddenPdfToolbarItems, hidden_pdf_toolbar: COREWEBVIEW2_PDF_TOOLBAR_ITEMS);
    prop!(vt, ICoreWebView2Settings9, Settings, get_IsReputationCheckingRequired, put_IsReputationCheckingRequired, reputation_checking: BOOL);
    prop!(vt, ICoreWebView2Settings9, Settings, get_IsNonClientRegionSupportEnabled, put_IsNonClientRegionSupportEnabled, non_client_region: BOOL);
});

impl Settings {
    fn send(&self, f: impl FnOnce(ViewId) -> ToHost) {
        if let Some((conn, view)) = &self.link {
            conn.send(f(view.get()));
        }
    }

    fn push_user_agent(&self) {
        let ua = self.user_agent.borrow().clone();
        self.send(|view| ToHost::SetUserAgent { view, user_agent: ua });
    }

    fn push_script(&self) {
        let enabled = self.script.get() != 0;
        self.send(|view| ToHost::SetScriptEnabled { view, enabled });
    }

    /// 엔진 뷰가 바뀌었을 때(새 창에 붙음) 기본값과 다른 것을 다시 보낸다
    pub fn push_all(&self) {
        if *self.user_agent.borrow() != DEFAULT_USER_AGENT {
            self.push_user_agent();
        }
        if self.script.get() == 0 {
            self.push_script();
        }
    }
}

unsafe extern "system" fn get_user_agent(this: *mut c_void, v: *mut LPWSTR) -> HRESULT {
    wv_com::strings::out_str(v, &Obj::<Settings>::from_this(this).inner.user_agent.borrow())
}

/// 앱이 UA 를 바꾼다 (예: 교보는 "...; Android" 를 붙여 모바일 로그인 화면을 받는다). 빈 문자열은 기본값으로
unsafe extern "system" fn put_user_agent(this: *mut c_void, v: LPCWSTR) -> HRESULT {
    let me = &Obj::<Settings>::from_this(this).inner;
    let ua = wv_com::strings::from_wide(v);
    let ua = if ua.is_empty() { DEFAULT_USER_AGENT.to_string() } else { ua };
    wvlog!("Settings::put_UserAgent({ua})");
    if *me.user_agent.borrow() != ua {
        *me.user_agent.borrow_mut() = ua;
        me.push_user_agent();
    }
    S_OK
}

unsafe extern "system" fn put_script(this: *mut c_void, v: BOOL) -> HRESULT {
    let me = &Obj::<Settings>::from_this(this).inner;
    let v = (v != 0) as BOOL;
    if me.script.get() != v {
        me.script.set(v);
        me.push_script();
    }
    S_OK
}
