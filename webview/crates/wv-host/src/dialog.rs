//! JS 대화 상자 (alert / confirm / prompt / beforeunload)와 파일 선택: WebKit 요청을 붙잡아 DLL 에 묻는다.
//! DLL 은 기본 대화 상자를 띄우거나 앱의 ScriptDialogOpening 에 넘기고 ScriptDialogReply 로 답한다.
//! 답이 올 때까지 페이지 JS 는 멈춰 있다 (webkit_script_dialog_close 를 부를 때까지).
//! 종류 번호는 WebKit(WEBKIT_SCRIPT_DIALOG_*)과 WebView2(COREWEBVIEW2_SCRIPT_DIALOG_KIND_*)가 같다.

use crate::ffi::*;
use crate::{send, with};
use std::collections::HashMap;
use std::ffi::{c_char, c_int};
use wv_proto::{ToClient, ViewId};

extern "C" {
    fn webkit_script_dialog_ref(d: Ptr) -> Ptr;
    fn webkit_script_dialog_unref(d: Ptr);
    fn webkit_script_dialog_close(d: Ptr);
    fn webkit_script_dialog_get_dialog_type(d: Ptr) -> c_int;
    fn webkit_script_dialog_get_message(d: Ptr) -> *const c_char;
    fn webkit_script_dialog_prompt_get_default_text(d: Ptr) -> *const c_char;
    fn webkit_script_dialog_confirm_set_confirmed(d: Ptr, confirmed: gboolean);
    fn webkit_script_dialog_prompt_set_text(d: Ptr, text: *const c_char);
}

const CONFIRM: c_int = 1;
const PROMPT: c_int = 2;
const BEFORE_UNLOAD: c_int = 3;

#[derive(Default)]
pub struct State {
    /// 요청 번호 → (대화 상자(ref 함), 뷰)
    pending: HashMap<u64, (Ptr, ViewId)>,
    /// 요청 번호 → (파일 선택 요청(ref 함), 뷰)
    choosers: HashMap<u64, (Ptr, ViewId)>,
    next: u64,
}

/// "script-dialog" 시그널
pub unsafe extern "C" fn on_script_dialog(wv: Ptr, dialog: Ptr, data: Ptr) -> gboolean {
    let view = data as usize as ViewId;
    let kind = webkit_script_dialog_get_dialog_type(dialog);
    let default_text = if kind == PROMPT { cstr(webkit_script_dialog_prompt_get_default_text(dialog)) } else { String::new() };
    let Some(req) = with(|h| {
        h.dialogs.next += 1;
        let req = h.dialogs.next;
        h.dialogs.pending.insert(req, (webkit_script_dialog_ref(dialog), view));
        req
    }) else {
        return 0;
    };
    send(ToClient::ScriptDialog {
        view,
        req,
        kind: kind as u32,
        uri: cstr(webkit_web_view_get_uri(wv)),
        message: cstr(webkit_script_dialog_get_message(dialog)),
        default_text,
    });
    1 // 우리가 처리 (WebKit 기본 처리 없음)
}

/// DLL 의 답
pub unsafe fn reply(req: u64, accept: bool, text: &str) {
    let Some((d, _)) = with(|h| h.dialogs.pending.remove(&req)).flatten() else { return };
    finish(d, accept, text);
}

unsafe fn finish(d: Ptr, accept: bool, text: &str) {
    match webkit_script_dialog_get_dialog_type(d) {
        CONFIRM | BEFORE_UNLOAD => webkit_script_dialog_confirm_set_confirmed(d, accept as gboolean),
        // 취소면 글을 정하지 않는다 → prompt() 가 null
        PROMPT if accept => {
            let s = c(text);
            webkit_script_dialog_prompt_set_text(d, s.as_ptr());
        }
        _ => {}
    }
    webkit_script_dialog_close(d);
    webkit_script_dialog_unref(d);
}

/// 뷰가 닫힘: 그 뷰의 열린 대화 상자는 취소로 닫는다
pub unsafe fn drop_view(view: ViewId) {
    let gone: Vec<Ptr> = with(|h| {
        let ids: Vec<u64> = h.dialogs.pending.iter().filter(|(_, (_, v))| *v == view).map(|(k, _)| *k).collect();
        let gone = ids.into_iter().filter_map(|k| h.dialogs.pending.remove(&k)).map(|(d, _)| d).collect();
        let cs: Vec<u64> = h.dialogs.choosers.iter().filter(|(_, (_, v))| *v == view).map(|(k, _)| *k).collect();
        for k in cs {
            if let Some((r, _)) = h.dialogs.choosers.remove(&k) {
                unsafe {
                    webkit_file_chooser_request_cancel(r);
                    g_object_unref(r);
                }
            }
        }
        gone
    })
    .unwrap_or_default();
    for d in gone {
        finish(d, false, "");
    }
}

// ---- 파일 선택 (<input type=file>) ----

extern "C" {
    fn webkit_file_chooser_request_get_select_multiple(r: Ptr) -> gboolean;
    fn webkit_file_chooser_request_get_mime_types(r: Ptr) -> *const *const c_char;
    fn webkit_file_chooser_request_select_files(r: Ptr, files: *const *const c_char);
    fn webkit_file_chooser_request_cancel(r: Ptr);
}

/// "run-file-chooser" 시그널: 요청을 붙잡고 DLL 에 Windows 파일 대화 상자를 띄우게 한다
pub unsafe extern "C" fn on_file_chooser(_wv: Ptr, request: Ptr, data: Ptr) -> gboolean {
    let view = data as usize as ViewId;
    let multiple = webkit_file_chooser_request_get_select_multiple(request) != 0;
    let mut accept = String::new();
    let mut p = webkit_file_chooser_request_get_mime_types(request);
    while !p.is_null() && !(*p).is_null() {
        accept.push_str(&cstr(*p));
        accept.push('\n');
        p = p.add(1);
    }
    let Some(req) = with(|h| {
        h.dialogs.next += 1;
        let req = h.dialogs.next;
        h.dialogs.choosers.insert(req, (g_object_ref(request), view));
        req
    }) else {
        return 0;
    };
    send(ToClient::FileChooser { view, req, multiple, accept });
    1
}

/// DLL 의 답 (유닉스 경로 줄들, 비면 취소)
pub unsafe fn file_chooser_reply(req: u64, files: &str) {
    let Some((r, _)) = with(|h| h.dialogs.choosers.remove(&req)).flatten() else { return };
    let paths: Vec<std::ffi::CString> = files.lines().filter(|l| !l.is_empty()).filter_map(|l| std::ffi::CString::new(l).ok()).collect();
    if paths.is_empty() {
        webkit_file_chooser_request_cancel(r);
    } else {
        let mut ptrs: Vec<*const c_char> = paths.iter().map(|p| p.as_ptr()).collect();
        ptrs.push(std::ptr::null());
        webkit_file_chooser_request_select_files(r, ptrs.as_ptr());
    }
    g_object_unref(r);
}
