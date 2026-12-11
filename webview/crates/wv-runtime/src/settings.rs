//! ICoreWebView2Settings (최신 9 까지). 값만 보관하고, 엔진이 붙으면 호스트에 전달한다.

use std::cell::{Cell, RefCell};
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
}

/// Edge WebView2 158 과 같은 모양의 기본 UA (사이트가 Chromium/Edge 로 판정하게)
pub const DEFAULT_USER_AGENT: &str = "Mozilla/5.0 (Windows NT 10.0; Win64; x64) AppleWebKit/537.36 (KHTML, like Gecko) Chrome/158.0.0.0 Safari/537.36 Edg/158.0.0.0";

impl Settings {
    pub fn create() -> ComPtr {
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
        };
        unsafe { ComPtr::from_owned(Obj::new(s)).unwrap() }
    }
}

com_class!(Settings, ICoreWebView2Settings9, |vt| {
    prop!(vt, ICoreWebView2Settings9, Settings, get_IsScriptEnabled, put_IsScriptEnabled, script: BOOL);
    prop!(vt, ICoreWebView2Settings9, Settings, get_IsWebMessageEnabled, put_IsWebMessageEnabled, web_message: BOOL);
    prop!(vt, ICoreWebView2Settings9, Settings, get_AreDefaultScriptDialogsEnabled, put_AreDefaultScriptDialogsEnabled, script_dialogs: BOOL);
    prop!(vt, ICoreWebView2Settings9, Settings, get_IsStatusBarEnabled, put_IsStatusBarEnabled, status_bar: BOOL);
    prop!(vt, ICoreWebView2Settings9, Settings, get_AreDevToolsEnabled, put_AreDevToolsEnabled, dev_tools: BOOL);
    prop!(vt, ICoreWebView2Settings9, Settings, get_AreDefaultContextMenusEnabled, put_AreDefaultContextMenusEnabled, context_menus: BOOL);
    prop!(vt, ICoreWebView2Settings9, Settings, get_AreHostObjectsAllowed, put_AreHostObjectsAllowed, host_objects: BOOL);
    prop!(vt, ICoreWebView2Settings9, Settings, get_IsZoomControlEnabled, put_IsZoomControlEnabled, zoom_control: BOOL);
    prop!(vt, ICoreWebView2Settings9, Settings, get_IsBuiltInErrorPageEnabled, put_IsBuiltInErrorPageEnabled, error_page: BOOL);
    str_prop!(vt, ICoreWebView2Settings9, Settings, get_UserAgent, put_UserAgent, user_agent);
    prop!(vt, ICoreWebView2Settings9, Settings, get_AreBrowserAcceleratorKeysEnabled, put_AreBrowserAcceleratorKeysEnabled, accelerator_keys: BOOL);
    prop!(vt, ICoreWebView2Settings9, Settings, get_IsPasswordAutosaveEnabled, put_IsPasswordAutosaveEnabled, password_autosave: BOOL);
    prop!(vt, ICoreWebView2Settings9, Settings, get_IsGeneralAutofillEnabled, put_IsGeneralAutofillEnabled, general_autofill: BOOL);
    prop!(vt, ICoreWebView2Settings9, Settings, get_IsPinchZoomEnabled, put_IsPinchZoomEnabled, pinch_zoom: BOOL);
    prop!(vt, ICoreWebView2Settings9, Settings, get_IsSwipeNavigationEnabled, put_IsSwipeNavigationEnabled, swipe_navigation: BOOL);
    prop!(vt, ICoreWebView2Settings9, Settings, get_HiddenPdfToolbarItems, put_HiddenPdfToolbarItems, hidden_pdf_toolbar: COREWEBVIEW2_PDF_TOOLBAR_ITEMS);
    prop!(vt, ICoreWebView2Settings9, Settings, get_IsReputationCheckingRequired, put_IsReputationCheckingRequired, reputation_checking: BOOL);
    prop!(vt, ICoreWebView2Settings9, Settings, get_IsNonClientRegionSupportEnabled, put_IsNonClientRegionSupportEnabled, non_client_region: BOOL);
});
