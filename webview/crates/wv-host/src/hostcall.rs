//! `wm-host://` 스킴: 페이지의 호스트 객체 동기 호출(wv_proto::hostobj)을 DLL 로 넘기고, 답이 오면 응답을 끝낸다.
//! 페이지 JS 는 동기 XHR 로 기다리고 있으므로, 요청은 답이 올 때까지 열어 둔다 (UI 프로세스는 막히지 않는다).

use crate::ffi::*;
use crate::{send, with};
use std::ffi::c_void;
use wv_proto::{hostobj, ToClient, ViewId};

const SCHEME: &std::ffi::CStr = c"wm-host";

/// 시작할 때 한 번 (뷰를 만들기 전)
pub unsafe fn register() {
    let ctx = webkit_web_context_get_default();
    webkit_web_context_register_uri_scheme(ctx, SCHEME.as_ptr(), on_request, std::ptr::null_mut(), std::ptr::null_mut());
    let sm = webkit_web_context_get_security_manager(ctx);
    // https·file 페이지에서 부를 수 있게
    webkit_security_manager_register_uri_scheme_as_cors_enabled(sm, SCHEME.as_ptr());
    webkit_security_manager_register_uri_scheme_as_secure(sm, SCHEME.as_ptr());
}

unsafe fn read_body(req: Ptr) -> String {
    let s = webkit_uri_scheme_request_get_http_body(req);
    if s.is_null() {
        return String::new();
    }
    let mut out = Vec::new();
    let mut buf = [0u8; 8192];
    loop {
        let mut n = 0usize;
        if g_input_stream_read_all(s, buf.as_mut_ptr(), buf.len(), &mut n, std::ptr::null_mut(), std::ptr::null_mut()) == 0 || n == 0 {
            break;
        }
        out.extend_from_slice(&buf[..n]);
        if n < buf.len() {
            break;
        }
    }
    g_object_unref(s);
    String::from_utf8_lossy(&out).into_owned()
}

unsafe extern "C" fn on_request(req: Ptr, _data: Ptr) {
    let wv = webkit_uri_scheme_request_get_web_view(req);
    let body = read_body(req);
    let Some((view, id)) = with(|h| {
        let view = *h.by_wv.get(&(wv as usize))?;
        let id = h.next_host_call;
        h.next_host_call += 1;
        h.host_calls.insert(id, g_object_ref(req));
        Some((view, id))
    })
    .flatten() else {
        finish(req, &hostobj::reply_err("모르는 뷰"));
        return;
    };
    send(ToClient::HostCall { view, req: id, json: body });
}

/// DLL 의 답
pub unsafe fn reply(_view: ViewId, id: u64, json: &str) {
    if let Some(req) = with(|h| h.host_calls.remove(&id)).flatten() {
        finish(req, json);
        g_object_unref(req);
    }
}

unsafe fn finish(req: Ptr, json: &str) {
    let bytes = g_bytes_new(json.as_ptr(), json.len());
    let stream = g_memory_input_stream_new_from_bytes(bytes);
    let resp = webkit_uri_scheme_response_new(stream, json.len() as i64);
    webkit_uri_scheme_response_set_content_type(resp, c"application/json".as_ptr());
    let h = soup_message_headers_new(1 /* SOUP_MESSAGE_HEADERS_RESPONSE */);
    soup_message_headers_append(h, c"Access-Control-Allow-Origin".as_ptr(), c"*".as_ptr());
    webkit_uri_scheme_response_set_http_headers(resp, h);
    webkit_uri_scheme_request_finish_with_response(req, resp);
    g_object_unref(resp as *mut c_void);
    g_object_unref(stream);
    g_bytes_unref(bytes);
}
