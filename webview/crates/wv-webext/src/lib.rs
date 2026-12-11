//! WPE 웹 프로세스 확장 (WebKit 웹 프로세스 안에서 돈다).
//!
//! 진짜 Chromium(WebView2)은 https 요청마다 저엔트로피 Client Hints(`Sec-CH-UA`, `-Mobile`, `-Platform`)를 보낸다.
//! UA 는 Edge 인데 이 헤더가 없으면 사이트가 봇으로 판단한다 (교보에서 겪음). WebKit 에는 UI 쪽에서
//! 모든 요청에 헤더를 붙이는 API 가 없어서, 웹 페이지의 `send-request` 시그널에서 붙인다.
//!
//! 붙일 헤더는 호스트가 초기화 데이터(GVariant 문자열, "이름: 값" 줄들)로 넘긴다. 값은 wv_proto::identity 에서 정한다.

use std::ffi::{c_char, c_int, c_ulong, c_void, CStr, CString};
use std::sync::OnceLock;

type Ptr = *mut c_void;

extern "C" {
    fn g_variant_get_string(v: Ptr, len: *mut usize) -> *const c_char;
    fn g_signal_connect_data(inst: Ptr, sig: *const c_char, cb: *const c_void, data: Ptr, destroy: *const c_void, flags: c_int)
        -> c_ulong;
    fn webkit_uri_request_get_uri(r: Ptr) -> *const c_char;
    fn webkit_uri_request_get_http_headers(r: Ptr) -> Ptr;
    fn soup_message_headers_replace(h: Ptr, name: *const c_char, value: *const c_char);
}

/// (이름, 값) — 확장이 처음 불릴 때 한 번 정한다
static HEADERS: OnceLock<Vec<(CString, CString)>> = OnceLock::new();

/// "이름: 값" 줄들 → (이름, 값). 이름이나 값이 비면 버린다
pub fn parse_headers(s: &str) -> Vec<(String, String)> {
    s.lines()
        .filter_map(|l| {
            let (n, v) = l.split_once(':')?;
            let (n, v) = (n.trim(), v.trim());
            (!n.is_empty() && !v.is_empty()).then(|| (n.to_string(), v.to_string()))
        })
        .collect()
}

/// Client Hints 는 보안 출처(https)에만 보낸다
pub fn wants_hints(uri: &str) -> bool {
    uri.starts_with("https://")
}

#[no_mangle]
pub unsafe extern "C" fn webkit_web_process_extension_initialize_with_user_data(extension: Ptr, data: Ptr) {
    let s = if data.is_null() {
        String::new()
    } else {
        CStr::from_ptr(g_variant_get_string(data, std::ptr::null_mut())).to_string_lossy().into_owned()
    };
    let h: Vec<_> = parse_headers(&s)
        .into_iter()
        .filter_map(|(n, v)| Some((CString::new(n).ok()?, CString::new(v).ok()?)))
        .collect();
    eprintln!("wm-webview-webext[{}]: 헤더 {}개", std::process::id(), h.len());
    let _ = HEADERS.set(h);
    g_signal_connect_data(extension, c"page-created".as_ptr(), on_page_created as *const c_void, std::ptr::null_mut(), std::ptr::null(), 0);
}

unsafe extern "C" fn on_page_created(_ext: Ptr, page: Ptr, _data: Ptr) {
    g_signal_connect_data(page, c"send-request".as_ptr(), on_send_request as *const c_void, std::ptr::null_mut(), std::ptr::null(), 0);
}

unsafe extern "C" fn on_send_request(_page: Ptr, request: Ptr, _redirected: Ptr, _data: Ptr) -> c_int {
    let uri = webkit_uri_request_get_uri(request);
    static FIRST: std::sync::Once = std::sync::Once::new();
    FIRST.call_once(|| eprintln!("wm-webview-webext: 첫 요청 {}", if uri.is_null() { "?".into() } else { CStr::from_ptr(uri).to_string_lossy() }));
    if uri.is_null() || !wants_hints(&CStr::from_ptr(uri).to_string_lossy()) {
        return 0;
    }
    let h = webkit_uri_request_get_http_headers(request);
    if h.is_null() {
        return 0;
    }
    for (n, v) in HEADERS.get().map(|v| v.as_slice()).unwrap_or(&[]) {
        soup_message_headers_replace(h, n.as_ptr(), v.as_ptr());
    }
    0 // FALSE: 요청을 계속한다
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn parse() {
        let h = parse_headers("Sec-CH-UA: \"Chromium\";v=\"158\"\nSec-CH-UA-Mobile: ?0\n\n:빈이름\n이름만:\n");
        assert_eq!(h, vec![("Sec-CH-UA".into(), "\"Chromium\";v=\"158\"".into()), ("Sec-CH-UA-Mobile".into(), "?0".into())]);
        assert!(wants_hints("https://a.b/"));
        assert!(!wants_hints("http://a.b/"));
        assert!(!wants_hints("data:text/html,x"));
    }
}
