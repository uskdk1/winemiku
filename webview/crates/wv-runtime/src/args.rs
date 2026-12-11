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

pub struct DomContentLoaded {
    pub id: u64,
}

com_class!(DomContentLoaded, ICoreWebView2DOMContentLoadedEventArgs, |vt| {
    getter!(vt, ICoreWebView2DOMContentLoadedEventArgs, DomContentLoaded, get_NavigationId: u64, |me| me.id);
});

/// 페이지가 chrome.webview.postMessage 로 보낸 것. json 은 메시지의 JSON 표현
pub struct WebMessage {
    pub source: String,
    pub json: String,
}

com_class!(WebMessage, ICoreWebView2WebMessageReceivedEventArgs, |vt| {
    str_getter!(vt, ICoreWebView2WebMessageReceivedEventArgs, WebMessage, get_Source, |me| me.source.clone());
    str_getter!(vt, ICoreWebView2WebMessageReceivedEventArgs, WebMessage, get_WebMessageAsJson, |me| me.json.clone());
    set!(vt, ICoreWebView2WebMessageReceivedEventArgs, TryGetWebMessageAsString, web_message_as_string);
});

unsafe extern "system" fn web_message_as_string(this: *mut c_void, out: *mut LPWSTR) -> HRESULT {
    match wv_proto::conv::json_string_value(&Obj::<WebMessage>::from_this(this).inner.json) {
        Some(s) => wv_com::strings::out_str(out, &s),
        None => {
            if !out.is_null() {
                *out = std::ptr::null_mut();
            }
            E_INVALIDARG
        }
    }
}

/// 인자 객체 하나를 만들어 쓰고 버리기
pub fn with<T: Class>(v: T, f: impl FnOnce(*mut c_void)) {
    let p = Obj::new(v);
    f(p);
    drop(unsafe { ComPtr::from_owned(p) });
}
