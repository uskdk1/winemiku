//! ICoreWebView2CookieManager / ICoreWebView2Cookie / ICoreWebView2CookieList.
//! 실제 저장소는 호스트의 WebKitCookieManager. 조회 결과는 WebView 가 받아 처리기에 넘긴다.

use crate::webview;
use std::cell::RefCell;
use windows_sys::Win32::System::Com::CoTaskMemFree;
use wv_com::strings::{from_wide, out_val};
use wv_com::wv2::*;
use wv_com::*;
use wv_proto::ToHost;

pub struct Cookie {
    pub c: RefCell<wv_proto::Cookie>,
}

impl Cookie {
    pub fn create(c: wv_proto::Cookie) -> *mut c_void {
        Obj::new(Cookie { c: RefCell::new(c) })
    }
}

com_class!(Cookie, ICoreWebView2Cookie, |vt| {
    str_getter!(vt, ICoreWebView2Cookie, Cookie, get_Name, |me| me.c.borrow().name.clone());
    str_getter!(vt, ICoreWebView2Cookie, Cookie, get_Value, |me| me.c.borrow().value.clone());
    set!(vt, ICoreWebView2Cookie, put_Value, put_value);
    str_getter!(vt, ICoreWebView2Cookie, Cookie, get_Domain, |me| me.c.borrow().domain.clone());
    str_getter!(vt, ICoreWebView2Cookie, Cookie, get_Path, |me| me.c.borrow().path.clone());
    getter!(vt, ICoreWebView2Cookie, Cookie, get_Expires: f64, |me| me.c.borrow().expires);
    set!(vt, ICoreWebView2Cookie, put_Expires, put_expires);
    getter!(vt, ICoreWebView2Cookie, Cookie, get_IsHttpOnly: BOOL, |me| me.c.borrow().http_only as BOOL);
    set!(vt, ICoreWebView2Cookie, put_IsHttpOnly, put_http_only);
    getter!(vt, ICoreWebView2Cookie, Cookie, get_SameSite: COREWEBVIEW2_COOKIE_SAME_SITE_KIND, |me| me.c.borrow().same_site as i32);
    set!(vt, ICoreWebView2Cookie, put_SameSite, put_same_site);
    getter!(vt, ICoreWebView2Cookie, Cookie, get_IsSecure: BOOL, |me| me.c.borrow().secure as BOOL);
    set!(vt, ICoreWebView2Cookie, put_IsSecure, put_secure);
    getter!(vt, ICoreWebView2Cookie, Cookie, get_IsSession: BOOL, |me| (me.c.borrow().expires < 0.0) as BOOL);
});

fn ck<'a>(this: *mut c_void) -> std::cell::RefMut<'a, wv_proto::Cookie> {
    unsafe { Obj::<Cookie>::from_this(this) }.inner.c.borrow_mut()
}

unsafe extern "system" fn put_value(this: *mut c_void, v: LPCWSTR) -> HRESULT {
    ck(this).value = from_wide(v);
    S_OK
}
unsafe extern "system" fn put_expires(this: *mut c_void, v: f64) -> HRESULT {
    ck(this).expires = v;
    S_OK
}
unsafe extern "system" fn put_http_only(this: *mut c_void, v: BOOL) -> HRESULT {
    ck(this).http_only = v != 0;
    S_OK
}
unsafe extern "system" fn put_same_site(this: *mut c_void, v: COREWEBVIEW2_COOKIE_SAME_SITE_KIND) -> HRESULT {
    ck(this).same_site = v as u32;
    S_OK
}
unsafe extern "system" fn put_secure(this: *mut c_void, v: BOOL) -> HRESULT {
    ck(this).secure = v != 0;
    S_OK
}

/// 앱이 넘긴 ICoreWebView2Cookie 를 COM 으로 읽는다 (우리 객체가 아니어도 되게)
unsafe fn read_cookie(p: *mut c_void) -> Option<wv_proto::Cookie> {
    if p.is_null() {
        return None;
    }
    let s = |r: HRESULT, w: LPWSTR| -> String {
        let v = if r >= 0 { from_wide(w) } else { String::new() };
        if !w.is_null() {
            CoTaskMemFree(w as _);
        }
        v
    };
    let mut w: LPWSTR = std::ptr::null_mut();
    let name = s(com_call!(p, ICoreWebView2Cookie, get_Name, &mut w), w);
    let mut w: LPWSTR = std::ptr::null_mut();
    let value = s(com_call!(p, ICoreWebView2Cookie, get_Value, &mut w), w);
    let mut w: LPWSTR = std::ptr::null_mut();
    let domain = s(com_call!(p, ICoreWebView2Cookie, get_Domain, &mut w), w);
    let mut w: LPWSTR = std::ptr::null_mut();
    let path = s(com_call!(p, ICoreWebView2Cookie, get_Path, &mut w), w);
    let mut expires = -1.0;
    com_call!(p, ICoreWebView2Cookie, get_Expires, &mut expires);
    let (mut ho, mut sec, mut ss) = (0, 0, 0);
    com_call!(p, ICoreWebView2Cookie, get_IsHttpOnly, &mut ho);
    com_call!(p, ICoreWebView2Cookie, get_IsSecure, &mut sec);
    com_call!(p, ICoreWebView2Cookie, get_SameSite, &mut ss);
    Some(wv_proto::Cookie { name, value, domain, path, expires, http_only: ho != 0, secure: sec != 0, same_site: ss as u32 })
}

pub struct CookieList {
    items: Vec<ComPtr>,
}

impl CookieList {
    pub fn create(cookies: Vec<wv_proto::Cookie>) -> *mut c_void {
        let items = cookies.into_iter().map(|c| unsafe { ComPtr::from_owned(Cookie::create(c)).unwrap() }).collect();
        Obj::new(CookieList { items })
    }
}

com_class!(CookieList, ICoreWebView2CookieList, |vt| {
    getter!(vt, ICoreWebView2CookieList, CookieList, get_Count: u32, |me| me.items.len() as u32);
    set!(vt, ICoreWebView2CookieList, GetValueAtIndex, value_at);
});

unsafe extern "system" fn value_at(this: *mut c_void, i: u32, out: *mut *mut c_void) -> HRESULT {
    match Obj::<CookieList>::from_this(this).inner.items.get(i as usize) {
        Some(c) => out_val(out, c.clone().into_raw()),
        None => E_INVALIDARG,
    }
}

pub struct CookieManager {
    /// 쿠키 저장소는 호스트(환경) 단위지만, 요청은 이 WebView 의 연결로 보낸다
    pub webview: ComPtr,
}

impl CookieManager {
    pub fn create(webview: ComPtr) -> *mut c_void {
        Obj::new(CookieManager { webview })
    }
}

fn wv(this: *mut c_void) -> *mut c_void {
    unsafe { Obj::<CookieManager>::from_this(this) }.inner.webview.as_ptr()
}

com_class!(CookieManager, ICoreWebView2CookieManager, |vt| {
    set!(vt, ICoreWebView2CookieManager, CreateCookie, create_cookie);
    set!(vt, ICoreWebView2CookieManager, CopyCookie, copy_cookie);
    set!(vt, ICoreWebView2CookieManager, GetCookies, get_cookies);
    set!(vt, ICoreWebView2CookieManager, AddOrUpdateCookie, add_or_update);
    set!(vt, ICoreWebView2CookieManager, DeleteCookie, delete_cookie);
    set!(vt, ICoreWebView2CookieManager, DeleteCookies, delete_cookies);
    set!(vt, ICoreWebView2CookieManager, DeleteCookiesWithDomainAndPath, delete_with_domain_and_path);
    set!(vt, ICoreWebView2CookieManager, DeleteAllCookies, delete_all);
});

unsafe extern "system" fn create_cookie(
    _this: *mut c_void,
    name: LPCWSTR,
    value: LPCWSTR,
    domain: LPCWSTR,
    path: LPCWSTR,
    out: *mut *mut c_void,
) -> HRESULT {
    let c = wv_proto::Cookie {
        name: from_wide(name),
        value: from_wide(value),
        domain: from_wide(domain),
        path: from_wide(path),
        expires: -1.0,
        ..Default::default()
    };
    out_val(out, Cookie::create(c))
}

unsafe extern "system" fn copy_cookie(_this: *mut c_void, src: *mut c_void, out: *mut *mut c_void) -> HRESULT {
    match read_cookie(src) {
        Some(c) => out_val(out, Cookie::create(c)),
        None => E_INVALIDARG,
    }
}

unsafe extern "system" fn get_cookies(this: *mut c_void, uri: LPCWSTR, handler: *mut c_void) -> HRESULT {
    let uri = from_wide(uri);
    wvlog!("CookieManager::GetCookies({uri})");
    let Some(h) = ComPtr::from_borrowed(handler) else { return E_POINTER };
    webview::WebView::get_cookies(wv(this), uri, h);
    S_OK
}

unsafe extern "system" fn add_or_update(this: *mut c_void, cookie: *mut c_void) -> HRESULT {
    let Some(c) = read_cookie(cookie) else { return E_INVALIDARG };
    wvlog!("CookieManager::AddOrUpdateCookie({} @ {})", c.name, c.domain);
    webview::WebView::host_send(wv(this), |view| ToHost::SetCookie { view, cookie: c });
    S_OK
}

unsafe extern "system" fn delete_cookie(this: *mut c_void, cookie: *mut c_void) -> HRESULT {
    let Some(c) = read_cookie(cookie) else { return E_INVALIDARG };
    webview::WebView::host_send(wv(this), |view| ToHost::DeleteCookies {
        view,
        name: c.name,
        uri: String::new(),
        domain: c.domain,
        path: c.path,
    });
    S_OK
}

unsafe extern "system" fn delete_cookies(this: *mut c_void, name: LPCWSTR, uri: LPCWSTR) -> HRESULT {
    let (name, uri) = (from_wide(name), from_wide(uri));
    webview::WebView::host_send(wv(this), |view| ToHost::DeleteCookies {
        view,
        name,
        uri,
        domain: String::new(),
        path: String::new(),
    });
    S_OK
}

unsafe extern "system" fn delete_with_domain_and_path(
    this: *mut c_void,
    name: LPCWSTR,
    domain: LPCWSTR,
    path: LPCWSTR,
) -> HRESULT {
    let (name, domain, path) = (from_wide(name), from_wide(domain), from_wide(path));
    webview::WebView::host_send(wv(this), |view| ToHost::DeleteCookies { view, name, uri: String::new(), domain, path });
    S_OK
}

unsafe extern "system" fn delete_all(this: *mut c_void) -> HRESULT {
    webview::WebView::host_send(wv(this), |view| ToHost::DeleteAllCookies { view });
    S_OK
}
