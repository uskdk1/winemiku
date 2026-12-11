//! ICoreWebView2Profile (최신 9 까지). 기본 프로필 하나만 흉내 낸다: 이름·경로·색 구성·자동 완성 값 보관,
//! 쿠키 관리자는 WebView 의 것. 지우기(ClearBrowsingData*)·권한·확장·작업자 관리자는 아직 없음.

use crate::cookies::CookieManager;
use std::cell::{Cell, RefCell};
use wv_com::strings::out_val;
use wv_com::wv2::*;
use wv_com::*;

pub struct Profile {
    webview: ComPtr,
    path: String,
    download_folder: RefCell<String>,
    color_scheme: Cell<COREWEBVIEW2_PREFERRED_COLOR_SCHEME>,
    tracking: Cell<COREWEBVIEW2_TRACKING_PREVENTION_LEVEL>,
    password_autosave: Cell<BOOL>,
    general_autofill: Cell<BOOL>,
    sw_script_apis: Cell<BOOL>,
    events: Events,
}

impl EventSource for Profile {
    fn events(&self) -> &Events {
        &self.events
    }
}

impl Profile {
    pub fn create(webview: ComPtr, user_data_folder: &str) -> *mut c_void {
        let base = user_data_folder.trim_end_matches('\\');
        let downloads = std::env::var("USERPROFILE").map(|p| format!("{p}\\Downloads")).unwrap_or_default();
        Obj::new(Profile {
            webview,
            path: format!("{base}\\EBWebView\\Default"),
            download_folder: RefCell::new(downloads),
            color_scheme: Cell::new(COREWEBVIEW2_PREFERRED_COLOR_SCHEME_AUTO),
            tracking: Cell::new(COREWEBVIEW2_TRACKING_PREVENTION_LEVEL_BALANCED),
            password_autosave: Cell::new(0),
            general_autofill: Cell::new(1),
            sw_script_apis: Cell::new(0),
            events: Default::default(),
        })
    }
}

com_class!(Profile, ICoreWebView2Profile9, |vt| {
    ICoreWebView2Profile9::fill_events::<Profile>(vt);
    str_getter!(vt, ICoreWebView2Profile9, Profile, get_ProfileName, |_me| "");
    getter!(vt, ICoreWebView2Profile9, Profile, get_IsInPrivateModeEnabled: BOOL, |_me| 0);
    str_getter!(vt, ICoreWebView2Profile9, Profile, get_ProfilePath, |me| me.path.clone());
    str_prop!(vt, ICoreWebView2Profile9, Profile, get_DefaultDownloadFolderPath, put_DefaultDownloadFolderPath, download_folder);
    prop!(vt, ICoreWebView2Profile9, Profile, get_PreferredColorScheme, put_PreferredColorScheme, color_scheme: COREWEBVIEW2_PREFERRED_COLOR_SCHEME);
    prop!(vt, ICoreWebView2Profile9, Profile, get_PreferredTrackingPreventionLevel, put_PreferredTrackingPreventionLevel, tracking: COREWEBVIEW2_TRACKING_PREVENTION_LEVEL);
    set!(vt, ICoreWebView2Profile9, get_CookieManager, get_cookie_manager);
    prop!(vt, ICoreWebView2Profile9, Profile, get_IsPasswordAutosaveEnabled, put_IsPasswordAutosaveEnabled, password_autosave: BOOL);
    prop!(vt, ICoreWebView2Profile9, Profile, get_IsGeneralAutofillEnabled, put_IsGeneralAutofillEnabled, general_autofill: BOOL);
    prop!(vt, ICoreWebView2Profile9, Profile, get_AreWebViewScriptApisEnabledForServiceWorkers, put_AreWebViewScriptApisEnabledForServiceWorkers, sw_script_apis: BOOL);
});

unsafe extern "system" fn get_cookie_manager(this: *mut c_void, out: *mut *mut c_void) -> HRESULT {
    let wv = Obj::<Profile>::from_this(this).inner.webview.clone();
    out_val(out, CookieManager::create(wv))
}
