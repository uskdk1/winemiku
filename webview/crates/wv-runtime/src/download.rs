//! 다운로드: DownloadStarting 이벤트(앱이 취소·저장 위치·Handled 를 정함)와 DownloadOperation 객체.
//! 기본 저장 위치는 Edge 처럼 사용자 "다운로드" 폴더, 이름이 겹치면 "이름 (n).확장자".
//! 일시 정지·이어 받기는 WebKit 이 지원하지 않아 CanResume = FALSE.

use crate::args::Deferral;
use crate::host::HostConn;
use std::cell::{Cell, RefCell};
use std::collections::HashMap;
use std::rc::Rc;
use wv_com::wv2::*;
use wv_com::*;
use wv_proto::{conv, ToHost};

thread_local! {
    /// (연결, 다운로드 번호) → DownloadOperation
    static OPS: RefCell<HashMap<(u32, u64), ComPtr>> = RefCell::new(HashMap::new());
}

pub struct Operation {
    conn: Rc<HostConn>,
    id: u64,
    uri: String,
    disposition: String,
    mime: String,
    total: Cell<i64>,
    received: Cell<i64>,
    path: RefCell<String>,
    state: Cell<COREWEBVIEW2_DOWNLOAD_STATE>,
    reason: Cell<COREWEBVIEW2_DOWNLOAD_INTERRUPT_REASON>,
    events: Events,
}

impl EventSource for Operation {
    fn events(&self) -> &Events {
        &self.events
    }
}

com_class!(Operation, ICoreWebView2DownloadOperation, |vt| {
    ICoreWebView2DownloadOperation::fill_events::<Operation>(vt);
    str_getter!(vt, ICoreWebView2DownloadOperation, Operation, get_Uri, |me| me.uri.clone());
    str_getter!(vt, ICoreWebView2DownloadOperation, Operation, get_ContentDisposition, |me| me.disposition.clone());
    str_getter!(vt, ICoreWebView2DownloadOperation, Operation, get_MimeType, |me| me.mime.clone());
    getter!(vt, ICoreWebView2DownloadOperation, Operation, get_TotalBytesToReceive: i64, |me| me.total.get());
    getter!(vt, ICoreWebView2DownloadOperation, Operation, get_BytesReceived: i64, |me| me.received.get());
    str_getter!(vt, ICoreWebView2DownloadOperation, Operation, get_EstimatedEndTime, |_me| "");
    str_getter!(vt, ICoreWebView2DownloadOperation, Operation, get_ResultFilePath, |me| me.path.borrow().clone());
    getter!(vt, ICoreWebView2DownloadOperation, Operation, get_State: COREWEBVIEW2_DOWNLOAD_STATE, |me| me.state.get());
    getter!(vt, ICoreWebView2DownloadOperation, Operation, get_InterruptReason: COREWEBVIEW2_DOWNLOAD_INTERRUPT_REASON, |me| me.reason.get());
    set!(vt, ICoreWebView2DownloadOperation, Cancel, op_cancel);
    set!(vt, ICoreWebView2DownloadOperation, Pause, op_pause);
    set!(vt, ICoreWebView2DownloadOperation, Resume, op_resume);
    getter!(vt, ICoreWebView2DownloadOperation, Operation, get_CanResume: BOOL, |_me| 0);
});

unsafe extern "system" fn op_cancel(this: *mut c_void) -> HRESULT {
    let me = &Obj::<Operation>::from_this(this).inner;
    if me.state.get() == COREWEBVIEW2_DOWNLOAD_STATE_IN_PROGRESS {
        me.conn.send(ToHost::DownloadCancel { id: me.id });
    }
    S_OK
}

unsafe extern "system" fn op_pause(_this: *mut c_void) -> HRESULT {
    wvlog!("DownloadOperation::Pause 지원 안 함 (WebKit)");
    S_OK
}

unsafe extern "system" fn op_resume(_this: *mut c_void) -> HRESULT {
    S_OK
}

/// DownloadStarting 이벤트 인자
pub struct StartingArgs {
    op: ComPtr,
    cancel: Cell<BOOL>,
    path: RefCell<String>,
    handled: Cell<BOOL>,
    deferral: RefCell<Option<ComPtr>>,
}

com_class!(StartingArgs, ICoreWebView2DownloadStartingEventArgs, |vt| {
    set!(vt, ICoreWebView2DownloadStartingEventArgs, get_DownloadOperation, args_get_op);
    prop!(vt, ICoreWebView2DownloadStartingEventArgs, StartingArgs, get_Cancel, put_Cancel, cancel: BOOL);
    str_prop!(vt, ICoreWebView2DownloadStartingEventArgs, StartingArgs, get_ResultFilePath, put_ResultFilePath, path);
    prop!(vt, ICoreWebView2DownloadStartingEventArgs, StartingArgs, get_Handled, put_Handled, handled: BOOL);
    set!(vt, ICoreWebView2DownloadStartingEventArgs, GetDeferral, args_get_deferral);
});

unsafe extern "system" fn args_get_op(this: *mut c_void, out: *mut *mut c_void) -> HRESULT {
    wv_com::strings::out_val(out, Obj::<StartingArgs>::from_this(this).inner.op.clone().into_raw())
}

unsafe extern "system" fn args_get_deferral(this: *mut c_void, out: *mut *mut c_void) -> HRESULT {
    let me = &Obj::<StartingArgs>::from_this(this).inner;
    let mut d = me.deferral.borrow_mut();
    if d.is_none() {
        *d = ComPtr::from_owned(Obj::new(Deferral { on_complete: Default::default() }));
    }
    wv_com::strings::out_val(out, d.as_ref().unwrap().clone().into_raw())
}

/// 사용자 "다운로드" 폴더 (USERPROFILE\Downloads, 없으면 만든다)
fn downloads_dir() -> String {
    let home = std::env::var("USERPROFILE").unwrap_or_else(|_| "C:\\users\\Public".into());
    let d = format!("{}\\Downloads", home.trim_end_matches('\\'));
    let _ = std::fs::create_dir_all(&d);
    d
}

/// 겹치지 않는 저장 경로
fn default_path(suggested: &str) -> String {
    let dir = downloads_dir();
    let name = conv::safe_file_name(suggested);
    let mut p = format!("{dir}\\{name}");
    let mut n = 1;
    while std::path::Path::new(&p).exists() && n < 10000 {
        p = format!("{dir}\\{}", conv::numbered_file_name(&name, n));
        n += 1;
    }
    p
}

/// 호스트가 다운로드 시작을 알림: 이벤트를 내고 (지연이면 Complete 때) 저장 위치를 답한다
#[allow(clippy::too_many_arguments)]
pub fn starting(webview: *mut c_void, events: &Events, conn: Rc<HostConn>, id: u64, uri: String, mime: String, disposition: String, suggested: String, total: u64) {
    let path = default_path(&suggested);
    wvlog!("다운로드 #{id} 시작 {uri} → {path}");
    let op = unsafe {
        ComPtr::from_owned(Obj::new(Operation {
            conn: conn.clone(),
            id,
            uri,
            disposition,
            mime,
            total: Cell::new(if total == u64::MAX { -1 } else { total as i64 }),
            received: Cell::new(0),
            path: RefCell::new(path.clone()),
            state: Cell::new(COREWEBVIEW2_DOWNLOAD_STATE_IN_PROGRESS),
            reason: Cell::new(COREWEBVIEW2_DOWNLOAD_INTERRUPT_REASON_NONE),
            events: Default::default(),
        }))
        .unwrap()
    };
    OPS.with(|o| o.borrow_mut().insert((conn.id, id), op.clone()));
    let args = unsafe {
        ComPtr::from_owned(Obj::new(StartingArgs {
            op: op.clone(),
            cancel: Cell::new(0),
            path: RefCell::new(path),
            handled: Cell::new(0),
            deferral: RefCell::new(None),
        }))
        .unwrap()
    };
    fire!(events, "DownloadStarting", ICoreWebView2DownloadStartingEventHandler, webview, args.as_ptr());
    let finish = move |args: &ComPtr| {
        let a = unsafe { &Obj::<StartingArgs>::from_this(args.as_ptr()).inner };
        let o = unsafe { &Obj::<Operation>::from_this(a.op.as_ptr()).inner };
        let win = a.path.borrow().clone();
        let unix = (a.cancel.get() == 0).then(|| crate::host::unix_path(&win)).flatten();
        match unix {
            Some(u) => {
                *o.path.borrow_mut() = win;
                o.conn.send(ToHost::DownloadDecide { id: o.id, path: u });
            }
            None => {
                wvlog!("다운로드 #{} 취소 (앱 또는 경로 변환 실패)", o.id);
                o.conn.send(ToHost::DownloadDecide { id: o.id, path: String::new() });
            }
        }
    };
    let deferral = unsafe { Obj::<StartingArgs>::from_this(args.as_ptr()) }.inner.deferral.borrow().clone();
    match deferral {
        Some(d) => {
            let a2 = args.clone();
            let slot = &unsafe { Obj::<Deferral>::from_this(d.as_ptr()) }.inner.on_complete;
            *slot.borrow_mut() = Some(Box::new(move || finish(&a2)));
        }
        None => finish(&args),
    }
}

fn op(conn: u32, id: u64) -> Option<ComPtr> {
    OPS.with(|o| o.borrow().get(&(conn, id)).cloned())
}

pub fn progress(conn: u32, id: u64, received: u64, total: u64) {
    let Some(p) = op(conn, id) else { return };
    let o = unsafe { &Obj::<Operation>::from_this(p.as_ptr()).inner };
    o.received.set(received as i64);
    if total != u64::MAX {
        o.total.set(total as i64);
    }
    fire!(o.events, "BytesReceivedChanged", ICoreWebView2BytesReceivedChangedEventHandler, p.as_ptr(), std::ptr::null_mut());
}

pub fn done(conn: u32, id: u64, ok: bool, reason: i32) {
    let Some(p) = OPS.with(|o| o.borrow_mut().remove(&(conn, id))) else { return };
    let o = unsafe { &Obj::<Operation>::from_this(p.as_ptr()).inner };
    if ok {
        o.state.set(COREWEBVIEW2_DOWNLOAD_STATE_COMPLETED);
    } else {
        o.state.set(COREWEBVIEW2_DOWNLOAD_STATE_INTERRUPTED);
        o.reason.set(reason as COREWEBVIEW2_DOWNLOAD_INTERRUPT_REASON);
    }
    wvlog!("다운로드 #{id} {} ({})", if ok { "완료" } else { "중단" }, o.path.borrow());
    fire!(o.events, "StateChanged", ICoreWebView2StateChangedEventHandler, p.as_ptr(), std::ptr::null_mut());
}
