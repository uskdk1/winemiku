//! 다운로드: 네트워크 세션의 "download-started" 를 받아 DLL(DownloadStarting)에 저장 위치를 묻고,
//! 진행·끝을 알린다. 저장 위치는 비동기로 정한다 ("decide-destination" 에서 TRUE 를 돌려주고 나중에 set_destination).
//!
//! 주의: webkit_download_cancel 은 "failed" 를 그 자리에서 내보내므로 with() 안에서 부르지 않는다.

use crate::ffi::*;
use crate::{send, with};
use std::collections::HashMap;
use std::ffi::{c_char, c_void};
use std::time::Instant;
use wv_proto::{ToClient, ViewId};

extern "C" {
    fn webkit_download_get_web_view(d: Ptr) -> Ptr;
    fn webkit_download_get_response(d: Ptr) -> Ptr;
    fn webkit_download_get_request(d: Ptr) -> Ptr;
    fn webkit_download_get_received_data_length(d: Ptr) -> u64;
    fn webkit_download_set_destination(d: Ptr, path: *const c_char);
    fn webkit_download_set_allow_overwrite(d: Ptr, allowed: gboolean);
    fn webkit_download_cancel(d: Ptr);
    fn webkit_uri_response_get_uri(r: Ptr) -> *const c_char;
    fn webkit_uri_response_get_mime_type(r: Ptr) -> *const c_char;
    fn webkit_uri_response_get_content_length(r: Ptr) -> u64;
    fn webkit_uri_response_get_http_headers(r: Ptr) -> Ptr;
    fn soup_message_headers_get_one(h: Ptr, name: *const c_char) -> *const c_char;
}

// COREWEBVIEW2_DOWNLOAD_INTERRUPT_REASON
const FILE_FAILED: i32 = 1;
const NETWORK_FAILED: i32 = 12;
const USER_CANCELED: i32 = 26;

struct Dl {
    dl: Ptr,
    /// 마지막 진행 알림 시각 (너무 자주 보내지 않게)
    last: Option<Instant>,
    failed: bool,
}

#[derive(Default)]
pub struct State {
    list: HashMap<u64, Dl>,
    next: u64,
}

pub unsafe fn register(session: Ptr) {
    connect(session, c"download-started", on_started as *const c_void, std::ptr::null_mut());
}

unsafe extern "C" fn on_started(_session: Ptr, dl: Ptr, _data: Ptr) {
    let Some(id) = with(|h| {
        h.downloads.next += 1;
        let id = h.downloads.next;
        h.downloads.list.insert(id, Dl { dl: g_object_ref(dl), last: None, failed: false });
        id
    }) else {
        return;
    };
    let data = id as usize as Ptr;
    connect(dl, c"decide-destination", on_decide as *const c_void, data);
    connect(dl, c"received-data", on_data as *const c_void, data);
    connect(dl, c"failed", on_failed as *const c_void, data);
    connect(dl, c"finished", on_finished as *const c_void, data);
    log!("다운로드 #{id} 시작");
}

fn id_of(data: Ptr) -> u64 {
    data as usize as u64
}

unsafe fn total(dl: Ptr) -> u64 {
    let r = webkit_download_get_response(dl);
    let n = if r.is_null() { 0 } else { webkit_uri_response_get_content_length(r) };
    if n == 0 {
        u64::MAX
    } else {
        n
    }
}

/// 저장 위치를 DLL 에 묻는다 (TRUE: 나중에 정함)
unsafe extern "C" fn on_decide(dl: Ptr, suggested: *const c_char, data: Ptr) -> gboolean {
    let id = id_of(data);
    let wv = webkit_download_get_web_view(dl);
    let view: ViewId = with(|h| h.by_wv.get(&(wv as usize)).copied()).flatten().unwrap_or(0);
    let r = webkit_download_get_response(dl);
    let (uri, mime, disposition) = if r.is_null() {
        let req = webkit_download_get_request(dl);
        (if req.is_null() { String::new() } else { cstr(webkit_uri_request_get_uri(req)) }, String::new(), String::new())
    } else {
        let h = webkit_uri_response_get_http_headers(r);
        let disp = if h.is_null() { String::new() } else { cstr(soup_message_headers_get_one(h, c"Content-Disposition".as_ptr())) };
        (cstr(webkit_uri_response_get_uri(r)), cstr(webkit_uri_response_get_mime_type(r)), disp)
    };
    log!("다운로드 #{id} 저장 위치 묻기: {} ({mime})", cstr(suggested));
    send(ToClient::DownloadStarting { view, id, uri, mime, disposition, suggested: cstr(suggested), total: total(dl) });
    1
}

unsafe extern "C" fn on_data(dl: Ptr, _len: u64, data: Ptr) {
    let id = id_of(data);
    let due = with(|h| {
        h.downloads.list.get_mut(&id).is_some_and(|d| {
            let due = d.last.is_none_or(|t| t.elapsed().as_millis() >= 250);
            if due {
                d.last = Some(Instant::now());
            }
            due
        })
    })
    .unwrap_or(false);
    if due {
        send(ToClient::DownloadProgress { id, received: webkit_download_get_received_data_length(dl), total: total(dl) });
    }
}

unsafe extern "C" fn on_failed(_dl: Ptr, err: *mut GError, data: Ptr) {
    let id = id_of(data);
    with(|h| h.downloads.list.get_mut(&id).map(|d| d.failed = true));
    // WEBKIT_DOWNLOAD_ERROR_*: 400 사용자 취소, 401 저장 위치, 499 네트워크
    let code = if err.is_null() { 0 } else { (*err).code };
    let reason = match code {
        400 => USER_CANCELED,
        401 => FILE_FAILED,
        _ => NETWORK_FAILED,
    };
    log!("다운로드 #{id} 실패 ({code}: {})", if err.is_null() { String::new() } else { cstr((*err).message) });
    send(ToClient::DownloadDone { id, ok: false, reason });
}

/// 실패 뒤에도 온다
unsafe extern "C" fn on_finished(dl: Ptr, data: Ptr) {
    let id = id_of(data);
    let Some(d) = with(|h| h.downloads.list.remove(&id)).flatten() else { return };
    if !d.failed {
        let got = webkit_download_get_received_data_length(dl);
        send(ToClient::DownloadProgress { id, received: got, total: got });
        send(ToClient::DownloadDone { id, ok: true, reason: 0 });
        log!("다운로드 #{id} 끝 ({got}B)");
    }
    g_object_unref(d.dl);
}

/// DLL 이 정한 저장 위치 (빈 문자열이면 취소)
pub unsafe fn decide(id: u64, path: &str) {
    let Some(dl) = with(|h| h.downloads.list.get(&id).map(|d| d.dl)).flatten() else { return };
    if path.is_empty() {
        webkit_download_cancel(dl);
        return;
    }
    // 이름이 겹치지 않게 고르는 것은 DLL(또는 앱)이 했다. 앱이 기존 파일을 고르면 덮어쓴다 (WebView2 와 같게)
    webkit_download_set_allow_overwrite(dl, 1);
    let p = c(path);
    webkit_download_set_destination(dl, p.as_ptr());
}

pub unsafe fn cancel(id: u64) {
    if let Some(dl) = with(|h| h.downloads.list.get(&id).map(|d| d.dl)).flatten() {
        webkit_download_cancel(dl);
    }
}
