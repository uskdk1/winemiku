//! `wm-host://` 스킴: 페이지의 호스트 객체 동기 호출(wv_proto::hostobj)을 DLL 로 넘기고, 답이 오면 응답을 끝낸다.
//! 페이지 JS 는 동기 XHR 로 기다리고 있으므로, 요청은 답이 올 때까지 열어 둔다 (UI 프로세스는 막히지 않는다).

use crate::ffi::*;
use crate::{send, with};
use wv_proto::{hostobj, ToClient, ViewId};

const SCHEME: &std::ffi::CStr = c"wm-host";

/// 시작할 때 한 번 (뷰를 만들기 전)
pub unsafe fn register() {
    register_scheme(SCHEME, on_request);
}

unsafe extern "C" fn on_request(req: Ptr, _data: Ptr) {
    let wv = webkit_uri_scheme_request_get_web_view(req);
    let body = String::from_utf8_lossy(&read_request_body(req)).into_owned();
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
    respond(req, json.as_bytes(), |resp, headers| {
        webkit_uri_scheme_response_set_content_type(resp, c"application/json".as_ptr());
        append_header(headers, "Access-Control-Allow-Origin", "*");
    });
}
