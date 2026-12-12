//! WPE 웹 프로세스 확장 (WebKit 웹 프로세스 안에서 돈다).
//!
//! 진짜 Chromium(WebView2)은 https 요청마다 저엔트로피 Client Hints(`Sec-CH-UA`, `-Mobile`, `-Platform`)를 보낸다.
//! UA 는 Edge 인데 이 헤더가 없으면 사이트가 봇으로 판단한다 (교보에서 겪음). WebKit 에는 UI 쪽에서
//! 모든 요청에 헤더를 붙이는 API 가 없어서, 웹 페이지의 `send-request` 시그널에서 붙인다.
//!
//! 붙일 헤더는 호스트가 초기화 데이터(GVariant 문자열, "이름: 값" 줄들)로 넘긴다. 값은 wv_proto::identity 에서 정한다.
//!
//! WebResourceRequested: 호스트가 페이지 메시지 "wm-filters"(한 줄에 하나)로 필터를 보낸다. 필터에 맞는 요청은
//! 주소를 `wm-res://r/?<원래 주소>` 로 바꿔, 호스트의 사용자 스킴 처리기(→ DLL → 앱)가 응답하게 한다.
//!
//! 앱 UA: WebKit 이 형식 검사로 거부한 앱 UA 는 "wm-ua" 페이지 메시지(또는 초기화 데이터의 `wm-ua` 줄)로 받아
//! 모든 요청의 User-Agent 머리글을 바꾼다 (wv-host ua.rs).

use std::collections::HashMap;
use std::ffi::{c_char, c_int, c_ulong, c_void, CStr, CString};
use std::sync::{Mutex, OnceLock};

type Ptr = *mut c_void;

extern "C" {
    fn webkit_web_page_get_uri(page: Ptr) -> *const c_char;
    fn g_variant_get_string(v: Ptr, len: *mut usize) -> *const c_char;
    fn g_signal_connect_data(inst: Ptr, sig: *const c_char, cb: *const c_void, data: Ptr, destroy: *const c_void, flags: c_int)
        -> c_ulong;
    fn webkit_uri_request_get_uri(r: Ptr) -> *const c_char;
    fn webkit_uri_request_set_uri(r: Ptr, uri: *const c_char);
    fn webkit_uri_request_get_http_headers(r: Ptr) -> Ptr;
    fn soup_message_headers_replace(h: Ptr, name: *const c_char, value: *const c_char);
    fn webkit_user_message_get_name(m: Ptr) -> *const c_char;
    fn webkit_user_message_get_parameters(m: Ptr) -> Ptr;
}

/// 호스트가 페이지 메시지로 보낸 페이지별 설정
#[derive(Default)]
struct PageState {
    /// WebResourceRequested 필터 ("wm-filters")
    filters: Vec<String>,
    /// 앱이 정한 UA 중 WebKit 이 형식 검사로 거부한 것 ("wm-ua"). 모든 요청의 User-Agent 를 이것으로 바꾼다
    /// None = 아직 메시지 없음(초기화 데이터의 값을 씀), Some(None) = 바꾸지 않음
    ua: Option<Option<CString>>,
}

/// 페이지(WebKitWebPage 주소) → 설정
static PAGES: OnceLock<Mutex<HashMap<usize, PageState>>> = OnceLock::new();

fn pages() -> &'static Mutex<HashMap<usize, PageState>> {
    PAGES.get_or_init(Default::default)
}

/// 바꿀 주소. 우리 스킴이거나 필터에 안 맞으면 None
pub fn rewrite(uri: &str, filters: &[String]) -> Option<String> {
    if uri.starts_with("wm-res:") || uri.starts_with("wm-host:") || uri.starts_with("data:") || uri.starts_with("blob:") {
        return None;
    }
    filters
        .iter()
        .any(|f| wv_proto::conv::uri_matches(f, uri))
        .then(|| format!("wm-res://r/?{}", encode_component(uri)))
}

/// URL 구성 요소용 %XX (영숫자와 -_.~ 만 그대로)
pub fn encode_component(s: &str) -> String {
    let mut o = String::with_capacity(s.len() * 3);
    for &c in s.as_bytes() {
        if c.is_ascii_alphanumeric() || b"-_.~".contains(&c) {
            o.push(c as char);
        } else {
            o.push_str(&format!("%{c:02X}"));
        }
    }
    o
}

/// (이름, 값) — 확장이 처음 불릴 때 한 번 정한다
static HEADERS: OnceLock<Vec<(CString, CString)>> = OnceLock::new();

/// 이 웹 프로세스의 기본 앱 UA: 뜰 때 초기화 데이터의 `wm-ua` 줄, 이후 어느 페이지든 "wm-ua" 메시지가 오면 그 값.
/// 메시지를 아직 못 받은 페이지가 쓴다. 다른 사이트에 갔다 돌아오면 WebKit 이 이 프로세스를 다시 쓰며 새 페이지를
/// 만드는데, 그 페이지의 메시지는 첫 문서 요청보다 늦게 오기 때문이다 (교보: 네이버 로그인 뒤 데스크톱 화면)
static PROCESS_UA: Mutex<Option<CString>> = Mutex::new(None);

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

fn process_ua() -> Option<CString> {
    PROCESS_UA.lock().ok().and_then(|g| g.clone())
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
    let all = parse_headers(&s);
    let ua = all.iter().find(|(n, _)| n == wv_proto::identity::INIT_UA_KEY).and_then(|(_, v)| CString::new(v.as_str()).ok());
    if let Ok(mut g) = PROCESS_UA.lock() {
        *g = ua;
    }
    let h: Vec<_> = all
        .into_iter()
        .filter(|(n, _)| n != wv_proto::identity::INIT_UA_KEY)
        .filter_map(|(n, v)| Some((CString::new(n).ok()?, CString::new(v).ok()?)))
        .collect();
    eprintln!("wm-webview-webext[{}]: 헤더 {}개", std::process::id(), h.len());
    let _ = HEADERS.set(h);
    g_signal_connect_data(extension, c"page-created".as_ptr(), on_page_created as *const c_void, std::ptr::null_mut(), std::ptr::null(), 0);
}

unsafe extern "C" fn on_page_created(_ext: Ptr, page: Ptr, _data: Ptr) {
    g_signal_connect_data(page, c"send-request".as_ptr(), on_send_request as *const c_void, std::ptr::null_mut(), std::ptr::null(), 0);
    g_signal_connect_data(page, c"user-message-received".as_ptr(), on_user_message as *const c_void, std::ptr::null_mut(), std::ptr::null(), 0);
}

/// 호스트의 페이지 메시지 "wm-filters"(필터 줄들), "wm-ua"(바꿀 UA, 빈 문자열이면 안 바꿈)
unsafe extern "C" fn on_user_message(page: Ptr, msg: Ptr, _data: Ptr) -> c_int {
    let name = webkit_user_message_get_name(msg);
    if name.is_null() {
        return 0;
    }
    let name = CStr::from_ptr(name).to_bytes();
    if name != b"wm-filters" && name != b"wm-ua" {
        return 0;
    }
    let p = webkit_user_message_get_parameters(msg);
    let s = if p.is_null() { String::new() } else { CStr::from_ptr(g_variant_get_string(p, std::ptr::null_mut())).to_string_lossy().into_owned() };
    if let Ok(mut m) = pages().lock() {
        let st = m.entry(page as usize).or_default();
        if name == b"wm-filters" {
            st.filters = s.lines().map(str::trim).filter(|l| !l.is_empty()).map(str::to_string).collect();
        } else {
            let ua = (!s.is_empty()).then(|| CString::new(s).ok()).flatten();
            if let Ok(mut g) = PROCESS_UA.lock() {
                *g = ua.clone();
            }
            st.ua = Some(ua);
        }
    }
    1
}

unsafe extern "C" fn on_send_request(page: Ptr, request: Ptr, redirected: Ptr, _data: Ptr) -> c_int {
    let uri = webkit_uri_request_get_uri(request);
    if uri.is_null() {
        return 0;
    }
    let u = CStr::from_ptr(uri).to_string_lossy().into_owned();
    // 메인 문서 요청은 바꾸지 않는다: 호스트가 탐색 결정에서 이미 가로챘고(앱 응답은 load_bytes 로 띄움),
    // 바꾸면 문서 주소가 wm-res 가 된다. 페이지 주소는 메인 프레임의 임시 로드 시작 때 요청 주소로 바뀌어 있다
    let page_uri = webkit_web_page_get_uri(page);
    let is_main_doc = !page_uri.is_null() && CStr::from_ptr(page_uri).to_bytes() == u.as_bytes();
    // 리디렉트는 바꾸지 않는다: 바꾼 요청(wm-res)의 리디렉트는 호스트가 따라가므로 여기 오는 것은 바꾸지 않은 요청이고,
    // 사용자 스킴으로의 리디렉트는 WebKit 이 막는다. (문서 리디렉트는 호스트가 탐색 결정에서 가로챈다)
    let skip = is_main_doc || !redirected.is_null();
    let (new, ua) = match pages().lock() {
        Ok(m) => match m.get(&(page as usize)) {
            Some(st) => ((!skip).then(|| rewrite(&u, &st.filters)).flatten(), st.ua.clone().unwrap_or_else(process_ua)),
            None => (None, process_ua()),
        },
        Err(_) => (None, process_ua()),
    };
    if is_main_doc {
        eprintln!("wm-webview-webext[{}]: 문서 요청 (앱 UA {}) {}", std::process::id(), if ua.is_some() { "적용" } else { "없음" }, u.split('?').next().unwrap_or(""));
    }
    let h = webkit_uri_request_get_http_headers(request);
    if let (Some(ua), false) = (&ua, h.is_null()) {
        soup_message_headers_replace(h, c"User-Agent".as_ptr(), ua.as_ptr());
    }
    if let Some(n) = new.and_then(|n| CString::new(n).ok()) {
        webkit_uri_request_set_uri(request, n.as_ptr());
        return 0;
    }
    if !wants_hints(&u) || h.is_null() {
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

    #[test]
    fn rewrites() {
        let f = vec!["http://book.local/*".to_string()];
        assert_eq!(rewrite("http://book.local/a b.png", &f).as_deref(), Some("wm-res://r/?http%3A%2F%2Fbook.local%2Fa%20b.png"));
        assert_eq!(rewrite("https://other/x", &f), None);
        assert_eq!(rewrite("wm-res://r/?x", &["*".to_string()]), None);
        assert_eq!(rewrite("http://book.local/x", &[]), None);
    }
}
