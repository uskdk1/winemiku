//! WebResourceRequested: 필터에 맞는 요청을 DLL(→ 앱)에 넘기고 그 응답으로 끝낸다.
//!
//! - 하위 리소스: 웹 프로세스 확장이 주소를 `wm-res://r/?<원래 주소>` 로 바꿔 보낸다 → 여기 사용자 스킴 처리기.
//!   앱이 응답을 안 주면 (앱이 고쳤을 수 있는) 요청을 libsoup 으로 직접 보내 돌려준다.
//!   쿠키는 WebKit 쿠키 관리자에서 꺼내 붙이고, 받은 Set-Cookie 는 다시 넣는다 (WebKit 세션과 같은 쿠키).
//! - 문서(메인 프레임): main.rs 의 탐색 결정을 붙잡은 채 앱에 묻는다. 앱이 응답하면 결정을 접고
//!   `load_bytes` 로 원래 주소 그대로 띄우고, 응답이 없으면 결정을 그대로 진행한다 (WebKit 이 평소대로 받음).

use crate::ffi::*;
use crate::{send, with};
use std::collections::HashMap;
use std::ffi::{c_char, c_int, CString};
use wv_proto::{conv, ToClient, ViewId};

const SCHEME: &std::ffi::CStr = c"wm-res";

extern "C" {
    fn webkit_uri_scheme_request_get_uri(req: Ptr) -> *const c_char;
    fn webkit_uri_scheme_request_get_http_method(req: Ptr) -> *const c_char;
    fn webkit_uri_scheme_request_get_http_headers(req: Ptr) -> Ptr;
    fn webkit_uri_scheme_request_get_http_body(req: Ptr) -> Ptr;
    fn webkit_uri_scheme_response_set_status(resp: Ptr, status: u32, reason: *const c_char);
    fn webkit_uri_request_new(uri: *const c_char) -> Ptr;
    fn webkit_uri_request_get_http_method(r: Ptr) -> *const c_char;
    fn webkit_uri_request_get_http_headers(r: Ptr) -> Ptr;
    fn webkit_web_view_load_request(wv: Ptr, r: Ptr);
    fn webkit_web_view_load_bytes(wv: Ptr, bytes: Ptr, mime: *const c_char, encoding: *const c_char, base_uri: *const c_char);
    fn webkit_web_view_send_message_to_page(wv: Ptr, msg: Ptr, c: Ptr, cb: Ptr, data: Ptr);
    fn webkit_user_message_new(name: *const c_char, params: Ptr) -> Ptr;
    fn webkit_network_session_get_cookie_manager(s: Ptr) -> Ptr;
    fn webkit_cookie_manager_get_cookies(cm: Ptr, uri: *const c_char, c: Ptr, cb: Option<AsyncReady>, data: Ptr);
    fn webkit_cookie_manager_get_cookies_finish(cm: Ptr, res: Ptr, err: *mut *mut GError) -> *mut GList;
    fn webkit_cookie_manager_add_cookie(cm: Ptr, cookie: Ptr, c: Ptr, cb: Option<AsyncReady>, data: Ptr);
    fn soup_cookies_to_cookie_header(cookies: *mut GSList) -> *mut c_char;
    fn soup_cookies_from_response(msg: Ptr) -> *mut GSList;
    fn soup_cookie_free(c: Ptr);
    fn g_list_free(l: *mut GList);
    fn g_slist_free(l: *mut GSList);
    fn g_slist_prepend(l: *mut GSList, data: Ptr) -> *mut GSList;
    fn soup_message_headers_foreach(h: Ptr, f: unsafe extern "C" fn(*const c_char, *const c_char, Ptr), data: Ptr);
    fn soup_message_headers_replace(h: Ptr, name: *const c_char, value: *const c_char);
    fn soup_session_new() -> Ptr;
    fn soup_session_set_user_agent(s: Ptr, ua: *const c_char);
    fn soup_message_new(method: *const c_char, uri: *const c_char) -> Ptr;
    fn soup_message_set_flags(m: Ptr, flags: u32);
    fn g_uri_resolve_relative(base: *const c_char, rel: *const c_char, flags: u32, err: *mut *mut GError) -> *mut c_char;
    fn soup_message_get_status(m: Ptr) -> u32;
    fn soup_message_get_reason_phrase(m: Ptr) -> *const c_char;
    fn soup_message_get_request_headers(m: Ptr) -> Ptr;
    fn soup_message_get_response_headers(m: Ptr) -> Ptr;
    fn soup_message_set_request_body_from_bytes(m: Ptr, content_type: *const c_char, bytes: Ptr);
    fn soup_session_send_and_read_async(s: Ptr, m: Ptr, prio: c_int, c: Ptr, cb: AsyncReady, data: Ptr);
    fn soup_session_send_and_read_finish(s: Ptr, res: Ptr, err: *mut *mut GError) -> Ptr;
    fn g_bytes_get_data(b: Ptr, size: *mut usize) -> *const u8;
}

#[repr(C)]
pub struct GList {
    data: Ptr,
    next: *mut GList,
    prev: *mut GList,
}

#[repr(C)]
pub struct GSList {
    data: Ptr,
    next: *mut GSList,
}

/// 응답을 기다리는 요청
pub enum Pending {
    /// 하위 리소스 (사용자 스킴 요청, g_object_ref 함). origin = 페이지가 보낸 Origin (CORS 응답용)
    Sub { req: Ptr, origin: Option<String> },
    /// 문서: 붙잡아 둔 탐색 결정 (g_object_ref 함)과 원래 요청
    Main { view: ViewId, decision: Ptr, uri: String, method: String, headers: String },
}

#[derive(Default)]
pub struct State {
    pub pending: HashMap<u64, Pending>,
    pub next: u64,
    pub session: Ptr,
}

pub unsafe fn register() {
    let ctx = webkit_web_context_get_default();
    webkit_web_context_register_uri_scheme(ctx, SCHEME.as_ptr(), on_request, std::ptr::null_mut(), std::ptr::null_mut());
    let sm = webkit_web_context_get_security_manager(ctx);
    webkit_security_manager_register_uri_scheme_as_cors_enabled(sm, SCHEME.as_ptr());
    webkit_security_manager_register_uri_scheme_as_secure(sm, SCHEME.as_ptr());
}

/// 필터를 웹 프로세스(확장)에 보낸다. 바뀔 때와 로드 시작 때마다 (새 웹 프로세스도 받게)
pub unsafe fn push_filters(wv: Ptr, filters: &str) {
    let s = c(filters);
    let msg = webkit_user_message_new(c"wm-filters".as_ptr(), g_variant_new_string(s.as_ptr()));
    webkit_web_view_send_message_to_page(wv, msg, std::ptr::null_mut(), std::ptr::null_mut(), std::ptr::null_mut());
}

/// 필터 목록(줄 단위)에 맞는가
pub fn matches(filters: &str, uri: &str) -> bool {
    filters.lines().map(str::trim).filter(|l| !l.is_empty()).any(|f| conv::uri_matches(f, uri))
}

unsafe extern "C" fn collect_header(name: *const c_char, value: *const c_char, data: Ptr) {
    let out = &mut *(data as *mut String);
    out.push_str(&format!("{}: {}\n", cstr(name), cstr(value)));
}

/// SoupMessageHeaders → "이름: 값" 줄들 (NULL 이면 빈 문자열)
unsafe fn headers_string(h: Ptr) -> String {
    let mut s = String::new();
    if !h.is_null() {
        soup_message_headers_foreach(h, collect_header, &mut s as *mut String as Ptr);
    }
    s
}

fn header<'a>(headers: &'a str, name: &str) -> Option<&'a str> {
    headers.lines().filter_map(|l| l.split_once(':')).find(|(n, _)| n.trim().eq_ignore_ascii_case(name)).map(|(_, v)| v.trim())
}

unsafe fn next_id() -> Option<u64> {
    with(|h| {
        h.res.next += 1;
        h.res.next
    })
}

/// GInputStream 을 끝까지 읽는다 (요청 본문: 메모리에 있다)
unsafe fn read_all(stream: Ptr) -> Vec<u8> {
    let mut out = Vec::new();
    if stream.is_null() {
        return out;
    }
    let mut buf = vec![0u8; 64 * 1024];
    loop {
        let mut n = 0usize;
        let mut err: *mut GError = std::ptr::null_mut();
        let ok = g_input_stream_read_all(stream, buf.as_mut_ptr(), buf.len(), &mut n, std::ptr::null_mut(), &mut err);
        if !err.is_null() {
            g_error_free(err);
        }
        out.extend_from_slice(&buf[..n]);
        if ok == 0 || n < buf.len() {
            break;
        }
    }
    out
}

unsafe extern "C" fn on_request(req: Ptr, _data: Ptr) {
    let raw = cstr(webkit_uri_scheme_request_get_uri(req));
    let uri = raw.split_once('?').and_then(|(_, q)| conv::percent_decode(q)).unwrap_or_default();
    let view = with(|h| h.by_wv.get(&(webkit_uri_scheme_request_get_web_view(req) as usize)).copied()).flatten();
    let (Some(view), false) = (view, uri.is_empty()) else {
        finish(req, 404, "Not Found", "", b"", None);
        return;
    };
    let method = cstr(webkit_uri_scheme_request_get_http_method(req));
    let method = if method.is_empty() { "GET".to_string() } else { method };
    let headers = headers_string(webkit_uri_scheme_request_get_http_headers(req));
    let origin = header(&headers, "Origin").map(str::to_string);
    // 원래는 같은 출처였을 요청이라 사전 요청(preflight)은 앱에 안 넘기고 여기서 다 허락한다
    if method == "OPTIONS" && header(&headers, "Access-Control-Request-Method").is_some() {
        let mut h = String::new();
        for (n, from) in [("Access-Control-Allow-Methods", "Access-Control-Request-Method"), ("Access-Control-Allow-Headers", "Access-Control-Request-Headers")] {
            if let Some(v) = header(&headers, from) {
                h.push_str(&format!("{n}: {v}\n"));
            }
        }
        h.push_str("Access-Control-Max-Age: 600\n");
        finish(req, 204, "No Content", &h, b"", origin.as_deref());
        return;
    }
    let body = {
        let s = webkit_uri_scheme_request_get_http_body(req);
        let b = read_all(s);
        if !s.is_null() {
            g_object_unref(s);
        }
        b
    };
    let Some(id) = next_id() else { return };
    with(|h| h.res.pending.insert(id, Pending::Sub { req: g_object_ref(req), origin }));
    send(ToClient::ResourceRequest { view, req: id, uri, method, headers, main: false, body });
}

/// 문서 요청 가로채기 (main.rs 의 탐색 결정에서). decision 은 g_object_ref 된 것을 넘겨받는다
pub unsafe fn start_main(view: ViewId, uri: String, decision: Ptr) {
    let r = webkit_navigation_action_get_request(webkit_navigation_policy_decision_get_navigation_action(decision));
    let method = cstr(webkit_uri_request_get_http_method(r));
    let method = if method.is_empty() { "GET".to_string() } else { method };
    let headers = headers_string(webkit_uri_request_get_http_headers(r));
    let Some(id) = next_id() else { return };
    with(|h| h.res.pending.insert(id, Pending::Main { view, decision, uri: uri.clone(), method: method.clone(), headers: headers.clone() }));
    send(ToClient::ResourceRequest { view, req: id, uri, method, headers, main: true, body: Vec::new() });
}

/// 뷰가 닫힘: 그 뷰의 붙잡은 문서 결정을 접는다
pub unsafe fn drop_view(view: ViewId) {
    let gone: Vec<Pending> = with(|h| {
        let ids: Vec<u64> = h.res.pending.iter().filter(|(_, p)| matches!(p, Pending::Main { view: v, .. } if *v == view)).map(|(k, _)| *k).collect();
        ids.into_iter().filter_map(|k| h.res.pending.remove(&k)).collect()
    })
    .unwrap_or_default();
    for p in gone {
        if let Pending::Main { decision, .. } = p {
            webkit_policy_decision_ignore(decision);
            g_object_unref(decision);
        }
    }
}

/// 앱의 응답
pub unsafe fn response(req: u64, status: i32, reason: &str, headers: &str, body: &[u8]) {
    let Some(p) = with(|h| h.res.pending.remove(&req)).flatten() else { return };
    deliver(p, status, reason, headers, body);
}

/// 앱이 응답을 안 줌: (고쳤을 수 있는) 요청으로 원래대로
pub unsafe fn continue_(req: u64, uri: String, method: String, headers: String, body: Vec<u8>) {
    let Some(p) = with(|h| h.res.pending.remove(&req)).flatten() else { return };
    match p {
        Pending::Main { view, decision, uri: u0, method: m0, headers: h0 } => {
            if uri == u0 && method == m0 && headers == h0 {
                webkit_policy_decision_use(decision);
            } else {
                // 앱이 요청을 고침 (머리글 추가 등): 원래 탐색은 접고 고친 요청으로 다시 띄운다
                webkit_policy_decision_ignore(decision);
                if method != m0 || !body.is_empty() {
                    log!("문서 요청의 메서드·본문 변경은 지원 안 함 ({m0} → {method})");
                }
                load_modified(view, &uri, &headers);
            }
            g_object_unref(decision);
        }
        Pending::Sub { .. } => fetch(uri, method, headers, body, p),
    }
}

unsafe fn load_modified(view: ViewId, uri: &str, headers: &str) {
    let Some(wv) = with(|h| h.views.get(&view).map(|v| v.wv)).flatten() else { return };
    with(|h| h.views.get_mut(&view).map(|v| v.alt_uri = Some(uri.to_string())));
    let u = c(uri);
    let r = webkit_uri_request_new(u.as_ptr());
    let h = webkit_uri_request_get_http_headers(r);
    if !h.is_null() {
        for (n, v) in headers.lines().filter_map(|l| l.split_once(':')) {
            let (nn, vv) = (c(n.trim()), c(v.trim()));
            soup_message_headers_replace(h, nn.as_ptr(), vv.as_ptr());
        }
    }
    webkit_web_view_load_request(wv, r);
    g_object_unref(r);
}

unsafe fn deliver(p: Pending, status: i32, reason: &str, headers: &str, body: &[u8]) {
    match p {
        Pending::Sub { req, origin } => {
            finish(req, status as u32, reason, headers, body, origin.as_deref());
            g_object_unref(req);
        }
        Pending::Main { view, decision, uri, .. } => {
            webkit_policy_decision_ignore(decision);
            g_object_unref(decision);
            let Some(wv) = with(|h| h.views.get(&view).map(|v| v.wv)).flatten() else { return };
            // 다시 오는 탐색 결정을 가로채지 않게 표시
            with(|h| h.views.get_mut(&view).map(|v| v.alt_uri = Some(uri.clone())));
            // load_alternate_html 은 오류 페이지용이라 프로세스 교체 뒤 원래 주소를 네트워크로 다시 받으려 한다 → load_bytes
            // (HTTP 상태는 전할 길이 없다: 앱이 준 본문을 그대로 띄운다)
            let (mime, charset) = content_type(headers);
            let (m, cs, u) = (c(&mime), charset.as_deref().map(c), c(&uri));
            let bytes = g_bytes_new(body.as_ptr(), body.len());
            webkit_web_view_load_bytes(wv, bytes, m.as_ptr(), cs.as_ref().map_or(std::ptr::null(), |s| s.as_ptr()), u.as_ptr());
            g_bytes_unref(bytes);
        }
    }
}

/// 응답 머리글의 Content-Type → (MIME, charset). 없으면 text/html
fn content_type(headers: &str) -> (String, Option<String>) {
    let ct = header(headers, "Content-Type").unwrap_or("");
    let mut parts = ct.split(';').map(str::trim);
    let mime = parts.next().filter(|m| !m.is_empty()).unwrap_or("text/html").to_ascii_lowercase();
    let charset = parts
        .filter_map(|p| p.split_once('='))
        .find(|(k, _)| k.trim().eq_ignore_ascii_case("charset"))
        .map(|(_, v)| v.trim().trim_matches('"').to_string());
    (mime, charset)
}

/// 사용자 스킴 응답. 페이지와 다른 스킴이라 CORS 머리글을 붙인다 (원래는 같은 출처였을 요청).
/// Origin 이 있으면 그 출처 + 자격 증명 허용, 없으면 *. 모든 머리글을 JS 에 보이게 한다
unsafe fn finish(req: Ptr, status: u32, reason: &str, headers: &str, body: &[u8], origin: Option<&str>) {
    let bytes = g_bytes_new(body.as_ptr(), body.len());
    let stream = g_memory_input_stream_new_from_bytes(bytes);
    let resp = webkit_uri_scheme_response_new(stream, body.len() as i64);
    let r = c(if reason.is_empty() { "OK" } else { reason });
    webkit_uri_scheme_response_set_status(resp, status, r.as_ptr());
    let h = soup_message_headers_new(1 /* SOUP_MESSAGE_HEADERS_RESPONSE */);
    let mut names = Vec::new();
    for (n, v) in headers.lines().filter_map(|l| l.split_once(':')) {
        let (n, v) = (n.trim(), v.trim());
        if n.is_empty() || n.to_ascii_lowercase().starts_with("access-control-") {
            continue;
        }
        if n.eq_ignore_ascii_case("content-type") {
            let ct = c(v);
            webkit_uri_scheme_response_set_content_type(resp, ct.as_ptr());
        }
        names.push(n.to_string());
        let (nn, vv) = (c(n), c(v));
        soup_message_headers_append(h, nn.as_ptr(), vv.as_ptr());
    }
    for (n, v) in cors_headers(headers, origin, &names) {
        let (nn, vv) = (c(&n), c(&v));
        soup_message_headers_append(h, nn.as_ptr(), vv.as_ptr());
    }
    webkit_uri_scheme_response_set_http_headers(resp, h);
    webkit_uri_scheme_request_finish_with_response(req, resp);
    g_object_unref(resp);
    g_object_unref(stream);
    g_bytes_unref(bytes);
}

fn cors_headers(headers: &str, origin: Option<&str>, names: &[String]) -> Vec<(String, String)> {
    let mut out = Vec::new();
    // 사전 요청 응답 등에서 넘어온 허용 목록은 그대로
    for (n, v) in headers.lines().filter_map(|l| l.split_once(':')) {
        let n = n.trim();
        if n.to_ascii_lowercase().starts_with("access-control-") && !n.eq_ignore_ascii_case("access-control-allow-origin") && !n.eq_ignore_ascii_case("access-control-allow-credentials") {
            out.push((n.to_string(), v.trim().to_string()));
        }
    }
    match origin.filter(|o| !o.is_empty() && *o != "null") {
        Some(o) => {
            out.push(("Access-Control-Allow-Origin".into(), o.to_string()));
            out.push(("Access-Control-Allow-Credentials".into(), "true".into()));
        }
        None => out.push(("Access-Control-Allow-Origin".into(), "*".into())),
    }
    if !names.is_empty() {
        out.push(("Access-Control-Expose-Headers".into(), names.join(", ")));
    }
    out
}

// ---- 원래대로 받기 (libsoup, WebKit 쿠키 공유) ----

/// libsoup 에 넘기지 않는 요청 머리글 (libsoup 이 직접 정하거나, 사용자 스킴 때문에 붙은 것)
fn skip_request_header(n: &str) -> bool {
    ["host", "content-length", "connection", "accept-encoding", "cookie", "transfer-encoding", "keep-alive"].iter().any(|s| n.eq_ignore_ascii_case(s))
}

/// 앱에 돌려주지 않는 응답 머리글 (libsoup 이 이미 풀었거나, 쿠키 관리자로 넘긴 것)
fn skip_response_header(n: &str) -> bool {
    ["set-cookie", "content-encoding", "content-length", "transfer-encoding", "connection", "keep-alive"].iter().any(|s| n.eq_ignore_ascii_case(s))
}

/// 원래대로 받는 요청 하나 (리디렉트는 한 단계씩 직접 따라간다: 중간 응답의 쿠키도 넣고 다음 요청에 붙이려고)
struct Fetch {
    msg: Ptr,
    p: Pending,
    uri: String,
    method: String,
    headers: String,
    body: Vec<u8>,
    hops: u32,
}

fn cookie_manager() -> Ptr {
    with(|h| unsafe { webkit_network_session_get_cookie_manager(h.session) }).unwrap_or(std::ptr::null_mut())
}

const MAX_REDIRECTS: u32 = 20;

unsafe fn fetch(uri: String, method: String, headers: String, body: Vec<u8>, p: Pending) {
    fetch_hop(Fetch { msg: std::ptr::null_mut(), p, uri, method, headers, body, hops: 0 });
}

unsafe fn fetch_hop(mut f: Fetch) {
    let session = with(|h| {
        if h.res.session.is_null() {
            h.res.session = soup_session_new();
            let ua = c(&h.user_agent);
            soup_session_set_user_agent(h.res.session, ua.as_ptr());
        }
        h.res.session
    });
    let (Some(_), Ok(u), Ok(m)) = (session, CString::new(f.uri.clone()), CString::new(f.method.clone())) else {
        deliver(f.p, 502, "Bad Gateway", "", b"");
        return;
    };
    let msg = soup_message_new(m.as_ptr(), u.as_ptr());
    if msg.is_null() {
        log!("받을 수 없는 주소 {}", f.uri);
        deliver(f.p, 502, "Bad Gateway", "", b"");
        return;
    }
    soup_message_set_flags(msg, 1 << 1 /* SOUP_MESSAGE_NO_REDIRECT */);
    let rh = soup_message_get_request_headers(msg);
    for (n, v) in f.headers.lines().filter_map(|l| l.split_once(':')) {
        let n = n.trim();
        if n.is_empty() || skip_request_header(n) {
            continue;
        }
        let (nn, vv) = (c(n), c(v.trim()));
        soup_message_headers_append(rh, nn.as_ptr(), vv.as_ptr());
    }
    if !f.body.is_empty() {
        let b = g_bytes_new(f.body.as_ptr(), f.body.len());
        soup_message_set_request_body_from_bytes(msg, std::ptr::null(), b);
        g_bytes_unref(b);
    }
    f.msg = msg;
    let data = Box::into_raw(Box::new(f)) as Ptr;
    let cm = cookie_manager();
    if cm.is_null() {
        send_fetch(data);
    } else {
        webkit_cookie_manager_get_cookies(cm, u.as_ptr(), std::ptr::null_mut(), Some(on_cookies), data);
    }
}
unsafe extern "C" fn on_cookies(cm: Ptr, res: Ptr, data: Ptr) {
    let f = &*(data as *mut Fetch);
    let mut err: *mut GError = std::ptr::null_mut();
    let list = webkit_cookie_manager_get_cookies_finish(cm, res, &mut err);
    if !err.is_null() {
        g_error_free(err);
    }
    if !list.is_null() {
        let mut sl: *mut GSList = std::ptr::null_mut();
        let mut l = list;
        while !l.is_null() {
            sl = g_slist_prepend(sl, (*l).data);
            l = (*l).next;
        }
        let header = soup_cookies_to_cookie_header(sl);
        if !header.is_null() && *header != 0 {
            soup_message_headers_replace(soup_message_get_request_headers(f.msg), c"Cookie".as_ptr(), header);
        }
        if !header.is_null() {
            g_free(header as Ptr);
        }
        g_slist_free(sl);
        let mut l = list;
        while !l.is_null() {
            soup_cookie_free((*l).data);
            l = (*l).next;
        }
        g_list_free(list);
    }
    send_fetch(data);
}

unsafe fn send_fetch(data: Ptr) {
    let f = &*(data as *mut Fetch);
    let Some(session) = with(|h| h.res.session) else { return };
    soup_session_send_and_read_async(session, f.msg, 0, std::ptr::null_mut(), on_fetched, data);
}

unsafe extern "C" fn on_fetched(session: Ptr, res: Ptr, data: Ptr) {
    let mut f = *Box::from_raw(data as *mut Fetch);
    let mut err: *mut GError = std::ptr::null_mut();
    let bytes = soup_session_send_and_read_finish(session, res, &mut err);
    if bytes.is_null() {
        log!("리소스 받기 실패: {}", if err.is_null() { String::new() } else { cstr((*err).message) });
        if !err.is_null() {
            g_error_free(err);
        }
        g_object_unref(f.msg);
        deliver(f.p, 502, "Bad Gateway", "", b"");
        return;
    }
    // 받은 쿠키는 WebKit 쿠키 관리자로 (WebKit 과 같은 쿠키 저장소)
    let cm = cookie_manager();
    let mut sl = soup_cookies_from_response(f.msg);
    let head = sl;
    while !sl.is_null() {
        if !cm.is_null() {
            webkit_cookie_manager_add_cookie(cm, (*sl).data, std::ptr::null_mut(), None, std::ptr::null_mut());
        }
        soup_cookie_free((*sl).data);
        sl = (*sl).next;
    }
    g_slist_free(head);
    let status = soup_message_get_status(f.msg);
    let resp_headers = headers_string(soup_message_get_response_headers(f.msg));
    let next = match (status, header(&resp_headers, "Location")) {
        (301 | 302 | 303 | 307 | 308, Some(loc)) if f.hops < MAX_REDIRECTS => resolve(&f.uri, loc),
        _ => None,
    };
    if let Some(next) = next {
        g_bytes_unref(bytes);
        g_object_unref(f.msg);
        let (method, keep_body) = redirect_method(status, &f.method);
        f.method = method;
        if !keep_body {
            f.body.clear();
            f.headers = f.headers.lines().filter(|l| !l.trim_start().to_ascii_lowercase().starts_with("content-type")).map(|l| format!("{l}\n")).collect();
        }
        f.uri = next;
        f.hops += 1;
        fetch_hop(f);
        return;
    }
    let mut n = 0usize;
    let d = g_bytes_get_data(bytes, &mut n);
    let body = if d.is_null() { &[][..] } else { std::slice::from_raw_parts(d, n) };
    let reason = cstr(soup_message_get_reason_phrase(f.msg));
    let headers: String = resp_headers.lines().filter(|l| l.split_once(':').is_some_and(|(n, _)| !skip_response_header(n.trim()))).map(|l| format!("{l}\n")).collect();
    deliver(f.p, status as i32, &reason, &headers, body);
    g_bytes_unref(bytes);
    g_object_unref(f.msg);
}

/// 리디렉트 뒤 메서드와 본문 유지 여부 (Fetch 표준: 303 은 GET, 301/302 의 POST 는 GET, 307/308 은 그대로)
fn redirect_method(status: u32, method: &str) -> (String, bool) {
    let to_get = match status {
        303 => !method.eq_ignore_ascii_case("HEAD"),
        301 | 302 => method.eq_ignore_ascii_case("POST"),
        _ => false,
    };
    if to_get {
        ("GET".into(), false)
    } else {
        (method.to_string(), true)
    }
}

/// Location (상대 주소일 수 있음) → 절대 주소
unsafe fn resolve(base: &str, loc: &str) -> Option<String> {
    let (b, l) = (CString::new(base).ok()?, CString::new(loc).ok()?);
    let mut err: *mut GError = std::ptr::null_mut();
    let r = g_uri_resolve_relative(b.as_ptr(), l.as_ptr(), 0, &mut err);
    if !err.is_null() {
        g_error_free(err);
    }
    (!r.is_null()).then(|| cstr_free(r))
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn cors() {
        let h = cors_headers("Content-Type: text/plain\nAccess-Control-Allow-Origin: https://x\n", Some("https://app.local"), &["Content-Type".into(), "X-A".into()]);
        assert!(h.contains(&("Access-Control-Allow-Origin".into(), "https://app.local".into())));
        assert!(h.contains(&("Access-Control-Allow-Credentials".into(), "true".into())));
        assert!(h.contains(&("Access-Control-Expose-Headers".into(), "Content-Type, X-A".into())));
        assert_eq!(h.iter().filter(|(n, _)| n == "Access-Control-Allow-Origin").count(), 1);
        let h = cors_headers("", None, &[]);
        assert_eq!(h, vec![("Access-Control-Allow-Origin".to_string(), "*".to_string())]);
    }

    #[test]
    fn redirects() {
        assert_eq!(redirect_method(302, "POST"), ("GET".into(), false));
        assert_eq!(redirect_method(307, "POST"), ("POST".into(), true));
        assert_eq!(redirect_method(303, "PUT"), ("GET".into(), false));
        assert_eq!(redirect_method(301, "GET"), ("GET".into(), true));
    }

    #[test]
    fn content_type_parse() {
        assert_eq!(content_type("Content-Type: text/html; charset=EUC-KR\n"), ("text/html".into(), Some("EUC-KR".into())));
        assert_eq!(content_type("X: y\n"), ("text/html".into(), None));
        assert_eq!(content_type("content-type: Image/PNG\n"), ("image/png".into(), None));
    }
}
