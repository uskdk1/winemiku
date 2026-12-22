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

/// 지연 처리: 앱이 Complete 를 부르면 맡겨 둔 일을 한 번 실행한다 (UI 스레드)
pub struct Deferral {
    pub on_complete: std::cell::RefCell<Option<Box<dyn FnOnce()>>>,
}

com_class!(Deferral, ICoreWebView2Deferral, |vt| {
    set!(vt, ICoreWebView2Deferral, Complete, deferral_complete);
});

unsafe extern "system" fn deferral_complete(this: *mut c_void) -> HRESULT {
    let f = Obj::<Deferral>::from_this(this).inner.on_complete.borrow_mut().take();
    match f {
        Some(f) => {
            f();
            S_OK
        }
        None => E_UNEXPECTED, // 두 번 Complete
    }
}

/// 이벤트 인자의 GetDeferral. 앱이 받아 갔으면 결정은 Complete 때, 아니면 이벤트가 끝난 뒤 바로 한다
#[derive(Default)]
pub struct DeferralSlot(std::cell::RefCell<Option<ComPtr>>);

impl DeferralSlot {
    /// GetDeferral: 처음 부를 때 만들고 그 뒤로는 같은 객체를 준다
    pub unsafe fn get(&self, out: *mut *mut c_void) -> HRESULT {
        let mut d = self.0.borrow_mut();
        if d.is_none() {
            *d = ComPtr::from_owned(Obj::new(Deferral { on_complete: Default::default() }));
        }
        wv_com::strings::out_val(out, d.as_ref().unwrap().clone().into_raw())
    }

    /// 이벤트를 다 부른 뒤: 앱의 결정을 읽어 처리하는 `finish` 를 지금 또는 Complete 때 부른다
    pub fn run(&self, finish: impl FnOnce() + 'static) {
        let deferral = self.0.borrow().clone();
        match deferral {
            Some(d) => {
                let slot = &unsafe { Obj::<Deferral>::from_this(d.as_ptr()) }.inner.on_complete;
                *slot.borrow_mut() = Some(Box::new(finish));
            }
            None => finish(),
        }
    }
}

/// window.open 의 창 기능 (아직 위치·크기를 받지 않으므로 "지정 없음")
pub struct WindowFeatures;

com_class!(WindowFeatures, ICoreWebView2WindowFeatures, |vt| {
    getter!(vt, ICoreWebView2WindowFeatures, WindowFeatures, get_HasPosition: BOOL, |_me| 0);
    getter!(vt, ICoreWebView2WindowFeatures, WindowFeatures, get_HasSize: BOOL, |_me| 0);
    getter!(vt, ICoreWebView2WindowFeatures, WindowFeatures, get_Left: u32, |_me| 0);
    getter!(vt, ICoreWebView2WindowFeatures, WindowFeatures, get_Top: u32, |_me| 0);
    getter!(vt, ICoreWebView2WindowFeatures, WindowFeatures, get_Height: u32, |_me| 0);
    getter!(vt, ICoreWebView2WindowFeatures, WindowFeatures, get_Width: u32, |_me| 0);
    getter!(vt, ICoreWebView2WindowFeatures, WindowFeatures, get_ShouldDisplayMenuBar: BOOL, |_me| 1);
    getter!(vt, ICoreWebView2WindowFeatures, WindowFeatures, get_ShouldDisplayStatus: BOOL, |_me| 1);
    getter!(vt, ICoreWebView2WindowFeatures, WindowFeatures, get_ShouldDisplayToolbar: BOOL, |_me| 1);
    getter!(vt, ICoreWebView2WindowFeatures, WindowFeatures, get_ShouldDisplayScrollBars: BOOL, |_me| 1);
});

/// NewWindowRequested 인자. 앱의 결정(NewWindow / Handled / 지연)을 담는다
pub struct NewWindowRequested {
    pub uri: String,
    pub user_initiated: BOOL,
    pub handled: Cell<BOOL>,
    pub new_window: std::cell::RefCell<Option<ComPtr>>,
    pub deferral: DeferralSlot,
}

com_class!(NewWindowRequested, ICoreWebView2NewWindowRequestedEventArgs3, |vt| {
    str_getter!(vt, ICoreWebView2NewWindowRequestedEventArgs3, NewWindowRequested, get_Uri, |me| me.uri.clone());
    set!(vt, ICoreWebView2NewWindowRequestedEventArgs3, put_NewWindow, nwr_put_new_window);
    set!(vt, ICoreWebView2NewWindowRequestedEventArgs3, get_NewWindow, nwr_get_new_window);
    prop!(vt, ICoreWebView2NewWindowRequestedEventArgs3, NewWindowRequested, get_Handled, put_Handled, handled: BOOL);
    getter!(vt, ICoreWebView2NewWindowRequestedEventArgs3, NewWindowRequested, get_IsUserInitiated: BOOL, |me| me.user_initiated);
    set!(vt, ICoreWebView2NewWindowRequestedEventArgs3, GetDeferral, nwr_get_deferral);
    set!(vt, ICoreWebView2NewWindowRequestedEventArgs3, get_WindowFeatures, nwr_get_window_features);
    str_getter!(vt, ICoreWebView2NewWindowRequestedEventArgs3, NewWindowRequested, get_Name, |_me| "");
});

unsafe extern "system" fn nwr_put_new_window(this: *mut c_void, wv: *mut c_void) -> HRESULT {
    *Obj::<NewWindowRequested>::from_this(this).inner.new_window.borrow_mut() = ComPtr::from_borrowed(wv);
    S_OK
}

unsafe extern "system" fn nwr_get_new_window(this: *mut c_void, out: *mut *mut c_void) -> HRESULT {
    let p = Obj::<NewWindowRequested>::from_this(this).inner.new_window.borrow().clone();
    wv_com::strings::out_val(out, p.map_or(std::ptr::null_mut(), |p| p.into_raw()))
}

unsafe extern "system" fn nwr_get_deferral(this: *mut c_void, out: *mut *mut c_void) -> HRESULT {
    Obj::<NewWindowRequested>::from_this(this).inner.deferral.get(out)
}

unsafe extern "system" fn nwr_get_window_features(_this: *mut c_void, out: *mut *mut c_void) -> HRESULT {
    wv_com::strings::out_val(out, Obj::new(WindowFeatures))
}

/// 인자 객체 하나를 만들어 쓰고 버리기
pub fn with<T: Class>(v: T, f: impl FnOnce(*mut c_void)) {
    let p = Obj::new(v);
    f(p);
    drop(unsafe { ComPtr::from_owned(p) });
}

/// alert·confirm·prompt·beforeunload (AreDefaultScriptDialogsEnabled 가 꺼졌을 때 앱이 처리)
pub struct ScriptDialogOpening {
    pub uri: String,
    pub kind: COREWEBVIEW2_SCRIPT_DIALOG_KIND,
    pub message: String,
    pub default_text: String,
    pub accepted: Cell<bool>,
    pub result_text: std::cell::RefCell<String>,
    pub deferral: DeferralSlot,
}

com_class!(ScriptDialogOpening, ICoreWebView2ScriptDialogOpeningEventArgs, |vt| {
    str_getter!(vt, ICoreWebView2ScriptDialogOpeningEventArgs, ScriptDialogOpening, get_Uri, |me| me.uri.clone());
    getter!(vt, ICoreWebView2ScriptDialogOpeningEventArgs, ScriptDialogOpening, get_Kind: COREWEBVIEW2_SCRIPT_DIALOG_KIND, |me| me.kind);
    str_getter!(vt, ICoreWebView2ScriptDialogOpeningEventArgs, ScriptDialogOpening, get_Message, |me| me.message.clone());
    set!(vt, ICoreWebView2ScriptDialogOpeningEventArgs, Accept, sdo_accept);
    str_getter!(vt, ICoreWebView2ScriptDialogOpeningEventArgs, ScriptDialogOpening, get_DefaultText, |me| me.default_text.clone());
    str_prop!(vt, ICoreWebView2ScriptDialogOpeningEventArgs, ScriptDialogOpening, get_ResultText, put_ResultText, result_text);
    set!(vt, ICoreWebView2ScriptDialogOpeningEventArgs, GetDeferral, sdo_get_deferral);
});

unsafe extern "system" fn sdo_accept(this: *mut c_void) -> HRESULT {
    Obj::<ScriptDialogOpening>::from_this(this).inner.accepted.set(true);
    S_OK
}

unsafe extern "system" fn sdo_get_deferral(this: *mut c_void, out: *mut *mut c_void) -> HRESULT {
    Obj::<ScriptDialogOpening>::from_this(this).inner.deferral.get(out)
}

/// ProcessFailed. 프레임 정보는 없다 (빈 모음)
pub struct ProcessFailed {
    pub kind: COREWEBVIEW2_PROCESS_FAILED_KIND,
    pub reason: COREWEBVIEW2_PROCESS_FAILED_REASON,
    pub exit_code: i32,
    pub description: String,
}

com_class!(ProcessFailed, ICoreWebView2ProcessFailedEventArgs3, |vt| {
    getter!(vt, ICoreWebView2ProcessFailedEventArgs3, ProcessFailed, get_ProcessFailedKind: COREWEBVIEW2_PROCESS_FAILED_KIND, |me| me.kind);
    getter!(vt, ICoreWebView2ProcessFailedEventArgs3, ProcessFailed, get_Reason: COREWEBVIEW2_PROCESS_FAILED_REASON, |me| me.reason);
    getter!(vt, ICoreWebView2ProcessFailedEventArgs3, ProcessFailed, get_ExitCode: i32, |me| me.exit_code);
    str_getter!(vt, ICoreWebView2ProcessFailedEventArgs3, ProcessFailed, get_ProcessDescription, |me| me.description.clone());
    set!(vt, ICoreWebView2ProcessFailedEventArgs3, get_FrameInfosForFailedProcess, pf_frames);
    str_getter!(vt, ICoreWebView2ProcessFailedEventArgs3, ProcessFailed, get_FailureSourceModulePath, |_me| "");
});

unsafe extern "system" fn pf_frames(_this: *mut c_void, out: *mut *mut c_void) -> HRESULT {
    wv_com::strings::out_val(out, Obj::new(EmptyFrames))
}

/// 빈 프레임 정보 모음
pub struct EmptyFrames;

com_class!(EmptyFrames, ICoreWebView2FrameInfoCollection, |vt| {
    set!(vt, ICoreWebView2FrameInfoCollection, GetIterator, frames_iter);
});

unsafe extern "system" fn frames_iter(_this: *mut c_void, out: *mut *mut c_void) -> HRESULT {
    wv_com::strings::out_val(out, Obj::new(EmptyFramesIter))
}

pub struct EmptyFramesIter;

com_class!(EmptyFramesIter, ICoreWebView2FrameInfoCollectionIterator, |vt| {
    getter!(vt, ICoreWebView2FrameInfoCollectionIterator, EmptyFramesIter, get_HasCurrent: BOOL, |_me| 0);
    set!(vt, ICoreWebView2FrameInfoCollectionIterator, GetCurrent, frames_none);
    set!(vt, ICoreWebView2FrameInfoCollectionIterator, MoveNext, frames_move);
});

unsafe extern "system" fn frames_none(_this: *mut c_void, _out: *mut *mut c_void) -> HRESULT {
    0x8007_0585u32 as HRESULT // HRESULT_FROM_WIN32(ERROR_INVALID_INDEX)
}

unsafe extern "system" fn frames_move(_this: *mut c_void, has: *mut BOOL) -> HRESULT {
    wv_com::strings::out_val(has, 0)
}

/// 환경의 BrowserProcessExited
pub struct BrowserExited {
    pub failed: bool,
    pub pid: u32,
}

com_class!(BrowserExited, ICoreWebView2BrowserProcessExitedEventArgs, |vt| {
    getter!(vt, ICoreWebView2BrowserProcessExitedEventArgs, BrowserExited, get_BrowserProcessExitKind: COREWEBVIEW2_BROWSER_PROCESS_EXIT_KIND, |me| if me.failed {
        COREWEBVIEW2_BROWSER_PROCESS_EXIT_KIND_FAILED
    } else {
        COREWEBVIEW2_BROWSER_PROCESS_EXIT_KIND_NORMAL
    });
    getter!(vt, ICoreWebView2BrowserProcessExitedEventArgs, BrowserExited, get_BrowserProcessId: u32, |me| me.pid);
});
