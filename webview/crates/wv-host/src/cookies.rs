//! 쿠키: WebKitCookieManager(libsoup SoupCookie) ↔ wv_proto::Cookie.
//! 걸러 내는 판단(삭제 조건)은 [`matches`] 에 둔다.

use crate::ffi::*;
use crate::send;
use std::ffi::{c_char, c_int};
use wv_proto::{Cookie, ToClient, ViewId};

#[repr(C)]
struct GList {
    data: Ptr,
    next: *mut GList,
    prev: *mut GList,
}

extern "C" {
    fn webkit_network_session_get_cookie_manager(s: Ptr) -> Ptr;
    fn webkit_cookie_manager_get_cookies(cm: Ptr, uri: *const c_char, c: Ptr, cb: Option<AsyncReady>, data: Ptr);
    fn webkit_cookie_manager_get_cookies_finish(cm: Ptr, res: Ptr, err: *mut *mut GError) -> *mut GList;
    fn webkit_cookie_manager_get_all_cookies(cm: Ptr, c: Ptr, cb: Option<AsyncReady>, data: Ptr);
    fn webkit_cookie_manager_get_all_cookies_finish(cm: Ptr, res: Ptr, err: *mut *mut GError) -> *mut GList;
    fn webkit_cookie_manager_add_cookie(cm: Ptr, cookie: Ptr, c: Ptr, cb: Option<AsyncReady>, data: Ptr);
    fn webkit_cookie_manager_delete_cookie(cm: Ptr, cookie: Ptr, c: Ptr, cb: Option<AsyncReady>, data: Ptr);
    fn g_list_free(l: *mut GList);
    fn g_date_time_to_unix(dt: Ptr) -> i64;
    fn g_date_time_new_from_unix_utc(t: i64) -> Ptr;
    fn g_date_time_unref(dt: Ptr);
    fn soup_cookie_new(name: *const c_char, value: *const c_char, domain: *const c_char, path: *const c_char, max_age: c_int) -> Ptr;
    fn soup_cookie_free(c: Ptr);
    fn soup_cookie_get_name(c: Ptr) -> *const c_char;
    fn soup_cookie_get_value(c: Ptr) -> *const c_char;
    fn soup_cookie_get_domain(c: Ptr) -> *const c_char;
    fn soup_cookie_get_path(c: Ptr) -> *const c_char;
    fn soup_cookie_get_expires(c: Ptr) -> Ptr;
    fn soup_cookie_get_http_only(c: Ptr) -> gboolean;
    fn soup_cookie_get_secure(c: Ptr) -> gboolean;
    fn soup_cookie_get_same_site_policy(c: Ptr) -> c_int;
    fn soup_cookie_set_expires(c: Ptr, dt: Ptr);
    fn soup_cookie_set_http_only(c: Ptr, v: gboolean);
    fn soup_cookie_set_secure(c: Ptr, v: gboolean);
    fn soup_cookie_set_same_site_policy(c: Ptr, v: c_int);
}

/// 삭제 조건: 빈 문자열은 조건 없음. 도메인은 앞의 '.' 를 무시하고 비교
pub fn matches(c: &Cookie, name: &str, domain: &str, path: &str) -> bool {
    let d = |s: &str| s.trim_start_matches('.').to_ascii_lowercase();
    (name.is_empty() || c.name == name) && (domain.is_empty() || d(&c.domain) == d(domain)) && (path.is_empty() || c.path == path)
}

unsafe fn from_soup(c: Ptr) -> Cookie {
    let exp = soup_cookie_get_expires(c);
    Cookie {
        name: cstr(soup_cookie_get_name(c)),
        value: cstr(soup_cookie_get_value(c)),
        domain: cstr(soup_cookie_get_domain(c)),
        path: cstr(soup_cookie_get_path(c)),
        expires: if exp.is_null() { -1.0 } else { g_date_time_to_unix(exp) as f64 },
        http_only: soup_cookie_get_http_only(c) != 0,
        secure: soup_cookie_get_secure(c) != 0,
        same_site: soup_cookie_get_same_site_policy(c) as u32,
    }
}

/// 내 SoupCookie (soup_cookie_free 해야 함)
unsafe fn to_soup(c: &Cookie) -> Ptr {
    let (n, v, d, p) = (c_(&c.name), c_(&c.value), c_(&c.domain), c_(if c.path.is_empty() { "/" } else { &c.path }));
    let s = soup_cookie_new(n.as_ptr(), v.as_ptr(), d.as_ptr(), p.as_ptr(), -1);
    if c.expires >= 0.0 {
        let dt = g_date_time_new_from_unix_utc(c.expires as i64);
        soup_cookie_set_expires(s, dt);
        g_date_time_unref(dt);
    }
    soup_cookie_set_http_only(s, c.http_only as gboolean);
    soup_cookie_set_secure(s, c.secure as gboolean);
    soup_cookie_set_same_site_policy(s, c.same_site as c_int);
    s
}

fn c_(s: &str) -> std::ffi::CString {
    c(s)
}

/// GList<SoupCookie> 를 풀어 Vec 으로 (목록과 쿠키 모두 해제)
unsafe fn take_list(l: *mut GList) -> Vec<Cookie> {
    let mut out = Vec::new();
    let mut p = l;
    while !p.is_null() {
        out.push(from_soup((*p).data));
        soup_cookie_free((*p).data);
        p = (*p).next;
    }
    g_list_free(l);
    out
}

fn manager() -> Ptr {
    crate::with(|h| unsafe { webkit_network_session_get_cookie_manager(h.session) }).unwrap_or(std::ptr::null_mut())
}

/// 다 받으면 무엇을 할지
enum Then {
    Reply { view: ViewId, req: u64 },
    Delete { name: String, domain: String, path: String },
}

unsafe fn fetch(uri: &str, then: Then) {
    let cm = manager();
    let data = Box::into_raw(Box::new(then)) as Ptr;
    if uri.is_empty() {
        webkit_cookie_manager_get_all_cookies(cm, std::ptr::null_mut(), Some(on_all), data);
    } else {
        let u = c(uri);
        webkit_cookie_manager_get_cookies(cm, u.as_ptr(), std::ptr::null_mut(), Some(on_uri), data);
    }
}

unsafe extern "C" fn on_uri(cm: Ptr, res: Ptr, data: Ptr) {
    let mut err: *mut GError = std::ptr::null_mut();
    let l = webkit_cookie_manager_get_cookies_finish(cm, res, &mut err);
    done(l, err, data);
}

unsafe extern "C" fn on_all(cm: Ptr, res: Ptr, data: Ptr) {
    let mut err: *mut GError = std::ptr::null_mut();
    let l = webkit_cookie_manager_get_all_cookies_finish(cm, res, &mut err);
    done(l, err, data);
}

unsafe fn done(l: *mut GList, err: *mut GError, data: Ptr) {
    let then = *Box::from_raw(data as *mut Then);
    if !err.is_null() {
        log!("쿠키 읽기 실패: {}", cstr((*err).message));
        g_error_free(err);
    }
    let cookies = take_list(l);
    match then {
        Then::Reply { view, req } => send(ToClient::Cookies { view, req, cookies }),
        Then::Delete { name, domain, path } => {
            let cm = manager();
            for ck in cookies.iter().filter(|ck| matches(ck, &name, &domain, &path)) {
                let s = to_soup(ck);
                webkit_cookie_manager_delete_cookie(cm, s, std::ptr::null_mut(), None, std::ptr::null_mut());
                soup_cookie_free(s);
            }
        }
    }
}

pub unsafe fn get(view: ViewId, req: u64, uri: &str) {
    fetch(uri, Then::Reply { view, req });
}

pub unsafe fn set(cookie: &Cookie) {
    let s = to_soup(cookie);
    webkit_cookie_manager_add_cookie(manager(), s, std::ptr::null_mut(), None, std::ptr::null_mut());
    soup_cookie_free(s);
}

pub unsafe fn delete(name: String, uri: &str, domain: String, path: String) {
    fetch(uri, Then::Delete { name, domain, path });
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn delete_filter() {
        let c = Cookie { name: "a".into(), domain: ".kyobobook.co.kr".into(), path: "/".into(), ..Default::default() };
        assert!(matches(&c, "", "", ""));
        assert!(matches(&c, "a", "kyobobook.co.kr", "/"));
        assert!(!matches(&c, "b", "", ""));
        assert!(!matches(&c, "a", "example.com", ""));
        assert!(!matches(&c, "a", "", "/x"));
    }
}

/// 세션 쿠키 설정: WebView2(Chromium)처럼 제3자 쿠키도 받고, 사용자 데이터 폴더에 저장해 다시 켜도 남게 한다
pub unsafe fn setup(session: Ptr, data_dir: &str) {
    extern "C" {
        fn webkit_cookie_manager_set_accept_policy(cm: Ptr, policy: c_int);
        fn webkit_cookie_manager_set_persistent_storage(cm: Ptr, file: *const c_char, storage: c_int);
    }
    let cm = webkit_network_session_get_cookie_manager(session);
    if cm.is_null() {
        return;
    }
    webkit_cookie_manager_set_accept_policy(cm, 0 /* WEBKIT_COOKIE_POLICY_ACCEPT_ALWAYS */);
    let file = c_(&format!("{data_dir}/cookies.sqlite"));
    webkit_cookie_manager_set_persistent_storage(cm, file.as_ptr(), 1 /* WEBKIT_COOKIE_PERSISTENT_STORAGE_SQLITE */);
}
