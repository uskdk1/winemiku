//! 탐색 이벤트 인자 객체.

use std::cell::Cell;
use wv_com::wv2::*;
use wv_com::*;

pub struct NavigationStarting {
    pub uri: String,
    pub id: u64,
    pub user_initiated: BOOL,
    pub redirected: BOOL,
    pub cancel: Cell<BOOL>,
    pub kind: COREWEBVIEW2_NAVIGATION_KIND,
}

com_class!(NavigationStarting, ICoreWebView2NavigationStartingEventArgs3, |vt| {
    str_getter!(vt, ICoreWebView2NavigationStartingEventArgs3, NavigationStarting, get_Uri, |me| me.uri.clone());
    getter!(vt, ICoreWebView2NavigationStartingEventArgs3, NavigationStarting, get_IsUserInitiated: BOOL, |me| me.user_initiated);
    getter!(vt, ICoreWebView2NavigationStartingEventArgs3, NavigationStarting, get_IsRedirected: BOOL, |me| me.redirected);
    prop!(vt, ICoreWebView2NavigationStartingEventArgs3, NavigationStarting, get_Cancel, put_Cancel, cancel: BOOL);
    getter!(vt, ICoreWebView2NavigationStartingEventArgs3, NavigationStarting, get_NavigationId: u64, |me| me.id);
    getter!(vt, ICoreWebView2NavigationStartingEventArgs3, NavigationStarting, get_NavigationKind: COREWEBVIEW2_NAVIGATION_KIND, |me| me.kind);
});

pub struct SourceChanged {
    pub new_document: BOOL,
}

com_class!(SourceChanged, ICoreWebView2SourceChangedEventArgs, |vt| {
    getter!(vt, ICoreWebView2SourceChangedEventArgs, SourceChanged, get_IsNewDocument: BOOL, |me| me.new_document);
});

pub struct ContentLoading {
    pub error_page: BOOL,
    pub id: u64,
}

com_class!(ContentLoading, ICoreWebView2ContentLoadingEventArgs, |vt| {
    getter!(vt, ICoreWebView2ContentLoadingEventArgs, ContentLoading, get_IsErrorPage: BOOL, |me| me.error_page);
    getter!(vt, ICoreWebView2ContentLoadingEventArgs, ContentLoading, get_NavigationId: u64, |me| me.id);
});

pub struct NavigationCompleted {
    pub success: BOOL,
    pub status: COREWEBVIEW2_WEB_ERROR_STATUS,
    pub id: u64,
    pub http_status: i32,
}

com_class!(NavigationCompleted, ICoreWebView2NavigationCompletedEventArgs2, |vt| {
    getter!(vt, ICoreWebView2NavigationCompletedEventArgs2, NavigationCompleted, get_IsSuccess: BOOL, |me| me.success);
    getter!(vt, ICoreWebView2NavigationCompletedEventArgs2, NavigationCompleted, get_WebErrorStatus: COREWEBVIEW2_WEB_ERROR_STATUS, |me| me.status);
    getter!(vt, ICoreWebView2NavigationCompletedEventArgs2, NavigationCompleted, get_NavigationId: u64, |me| me.id);
    getter!(vt, ICoreWebView2NavigationCompletedEventArgs2, NavigationCompleted, get_HttpStatusCode: i32, |me| me.http_status);
});

/// 인자 객체 하나를 만들어 쓰고 버리기
pub fn with<T: Class>(v: T, f: impl FnOnce(*mut c_void)) {
    let p = Obj::new(v);
    f(p);
    drop(unsafe { ComPtr::from_owned(p) });
}
