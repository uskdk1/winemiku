//! WebResourceRequested: 요청·응답·헤더 COM 객체, 앱 응답(IStream) 읽기, 가상 호스트 폴더 응답.

use crate::args::Deferral;
use std::cell::{Cell, RefCell};
use std::rc::Rc;
use wv_com::strings::{from_wide, out_str, out_val};
use wv_com::wv2::*;
use wv_com::*;

/// 헤더 목록 (요청·응답 객체가 같은 것을 나눠 쓴다)
pub type HeaderList = Rc<RefCell<Vec<(String, String)>>>;

pub fn parse_headers(s: &str) -> HeaderList {
    Rc::new(RefCell::new(
        s.lines()
            .filter_map(|l| {
                let (n, v) = l.split_once(':')?;
                let n = n.trim();
                (!n.is_empty()).then(|| (n.to_string(), v.trim().to_string()))
            })
            .collect(),
    ))
}

pub fn headers_to_string(h: &HeaderList) -> String {
    h.borrow().iter().map(|(n, v)| format!("{n}: {v}\n")).collect()
}

fn get_header(h: &HeaderList, name: &str) -> Option<String> {
    let v: Vec<String> = h.borrow().iter().filter(|(n, _)| n.eq_ignore_ascii_case(name)).map(|(_, v)| v.clone()).collect();
    (!v.is_empty()).then(|| v.join(", "))
}

// ---- 헤더 반복자 ----

pub struct HeaderIter {
    items: Vec<(String, String)>,
    pos: Cell<usize>,
}

com_class!(HeaderIter, ICoreWebView2HttpHeadersCollectionIterator, |vt| {
    set!(vt, ICoreWebView2HttpHeadersCollectionIterator, GetCurrentHeader, iter_current);
    getter!(vt, ICoreWebView2HttpHeadersCollectionIterator, HeaderIter, get_HasCurrentHeader: BOOL, |me| (me.pos.get() < me.items.len()) as BOOL);
    set!(vt, ICoreWebView2HttpHeadersCollectionIterator, MoveNext, iter_next);
});

unsafe extern "system" fn iter_current(this: *mut c_void, name: *mut LPWSTR, value: *mut LPWSTR) -> HRESULT {
    let me = &Obj::<HeaderIter>::from_this(this).inner;
    let Some((n, v)) = me.items.get(me.pos.get()) else { return E_UNEXPECTED };
    let hr = out_str(name, n);
    if hr < 0 {
        return hr;
    }
    out_str(value, v)
}

unsafe extern "system" fn iter_next(this: *mut c_void, has_next: *mut BOOL) -> HRESULT {
    let me = &Obj::<HeaderIter>::from_this(this).inner;
    me.pos.set((me.pos.get() + 1).min(me.items.len()));
    out_val(has_next, (me.pos.get() < me.items.len()) as BOOL)
}

fn new_iter(items: Vec<(String, String)>) -> *mut c_void {
    Obj::new(HeaderIter { items, pos: Cell::new(0) })
}

// ---- 요청 헤더 ----

pub struct RequestHeaders(pub HeaderList);

com_class!(RequestHeaders, ICoreWebView2HttpRequestHeaders, |vt| {
    set!(vt, ICoreWebView2HttpRequestHeaders, GetHeader, rq_get_header);
    set!(vt, ICoreWebView2HttpRequestHeaders, GetHeaders, rq_get_headers);
    set!(vt, ICoreWebView2HttpRequestHeaders, Contains, rq_contains);
    set!(vt, ICoreWebView2HttpRequestHeaders, SetHeader, rq_set_header);
    set!(vt, ICoreWebView2HttpRequestHeaders, RemoveHeader, rq_remove_header);
    set!(vt, ICoreWebView2HttpRequestHeaders, GetIterator, rq_iterator);
});

fn rq<'a>(this: *mut c_void) -> &'a HeaderList {
    unsafe { &Obj::<RequestHeaders>::from_this(this).inner.0 }
}

unsafe extern "system" fn rq_get_header(this: *mut c_void, name: LPCWSTR, out: *mut LPWSTR) -> HRESULT {
    match get_header(rq(this), &from_wide(name)) {
        Some(v) => out_str(out, &v),
        None => E_INVALIDARG,
    }
}

unsafe extern "system" fn rq_get_headers(this: *mut c_void, name: LPCWSTR, out: *mut *mut c_void) -> HRESULT {
    let n = from_wide(name);
    let items = rq(this).borrow().iter().filter(|(k, _)| k.eq_ignore_ascii_case(&n)).cloned().collect();
    out_val(out, new_iter(items))
}

unsafe extern "system" fn rq_contains(this: *mut c_void, name: LPCWSTR, out: *mut BOOL) -> HRESULT {
    out_val(out, get_header(rq(this), &from_wide(name)).is_some() as BOOL)
}

unsafe extern "system" fn rq_set_header(this: *mut c_void, name: LPCWSTR, value: LPCWSTR) -> HRESULT {
    let (n, v) = (from_wide(name), from_wide(value));
    let mut h = rq(this).borrow_mut();
    h.retain(|(k, _)| !k.eq_ignore_ascii_case(&n));
    h.push((n, v));
    S_OK
}

unsafe extern "system" fn rq_remove_header(this: *mut c_void, name: LPCWSTR) -> HRESULT {
    let n = from_wide(name);
    rq(this).borrow_mut().retain(|(k, _)| !k.eq_ignore_ascii_case(&n));
    S_OK
}

unsafe extern "system" fn rq_iterator(this: *mut c_void, out: *mut *mut c_void) -> HRESULT {
    out_val(out, new_iter(rq(this).borrow().clone()))
}

// ---- 응답 헤더 ----

pub struct ResponseHeaders(pub HeaderList);

com_class!(ResponseHeaders, ICoreWebView2HttpResponseHeaders, |vt| {
    set!(vt, ICoreWebView2HttpResponseHeaders, AppendHeader, rs_append);
    set!(vt, ICoreWebView2HttpResponseHeaders, Contains, rs_contains);
    set!(vt, ICoreWebView2HttpResponseHeaders, GetHeader, rs_get_header);
    set!(vt, ICoreWebView2HttpResponseHeaders, GetHeaders, rs_get_headers);
    set!(vt, ICoreWebView2HttpResponseHeaders, GetIterator, rs_iterator);
});

fn rs<'a>(this: *mut c_void) -> &'a HeaderList {
    unsafe { &Obj::<ResponseHeaders>::from_this(this).inner.0 }
}

unsafe extern "system" fn rs_append(this: *mut c_void, name: LPCWSTR, value: LPCWSTR) -> HRESULT {
    rs(this).borrow_mut().push((from_wide(name), from_wide(value)));
    S_OK
}

unsafe extern "system" fn rs_contains(this: *mut c_void, name: LPCWSTR, out: *mut BOOL) -> HRESULT {
    out_val(out, get_header(rs(this), &from_wide(name)).is_some() as BOOL)
}

unsafe extern "system" fn rs_get_header(this: *mut c_void, name: LPCWSTR, out: *mut LPWSTR) -> HRESULT {
    match get_header(rs(this), &from_wide(name)) {
        Some(v) => out_str(out, &v),
        None => E_INVALIDARG,
    }
}

unsafe extern "system" fn rs_get_headers(this: *mut c_void, name: LPCWSTR, out: *mut *mut c_void) -> HRESULT {
    let n = from_wide(name);
    let items = rs(this).borrow().iter().filter(|(k, _)| k.eq_ignore_ascii_case(&n)).cloned().collect();
    out_val(out, new_iter(items))
}

unsafe extern "system" fn rs_iterator(this: *mut c_void, out: *mut *mut c_void) -> HRESULT {
    out_val(out, new_iter(rs(this).borrow().clone()))
}

// ---- 요청 ----

pub struct Request {
    pub uri: RefCell<String>,
    pub method: RefCell<String>,
    pub headers: HeaderList,
    pub content: RefCell<Option<ComPtr>>,
}

/// 호스트와 주고받는 요청 내용
pub struct RawRequest {
    pub uri: String,
    pub method: String,
    pub headers: String,
    pub body: Vec<u8>,
}

#[link(name = "shlwapi")]
extern "system" {
    fn SHCreateMemStream(data: *const u8, len: u32) -> *mut c_void;
}

impl Request {
    pub fn from_raw(r: RawRequest) -> Self {
        // 본문이 있으면 앱이 get_Content 로 읽을 수 있게 메모리 스트림으로
        let content = if r.body.is_empty() { None } else { unsafe { ComPtr::from_owned(SHCreateMemStream(r.body.as_ptr(), r.body.len() as u32)) } };
        Request { uri: RefCell::new(r.uri), method: RefCell::new(r.method), headers: parse_headers(&r.headers), content: RefCell::new(content) }
    }

    /// 앱이 고쳤을 수 있는 요청 객체 → 내용 (본문은 처음부터 다시 읽는다)
    pub unsafe fn to_raw(req: &ComPtr) -> RawRequest {
        let r = &Obj::<Request>::from_this(req.as_ptr()).inner;
        let body = r
            .content
            .borrow()
            .as_ref()
            .map(|s| {
                rewind(s);
                read_stream(s)
            })
            .unwrap_or_default();
        RawRequest { uri: r.uri.borrow().clone(), method: r.method.borrow().clone(), headers: headers_to_string(&r.headers), body }
    }
}

/// IStream::Seek(0, STREAM_SEEK_SET). 앱이 이미 읽었을 수 있다
unsafe fn rewind(s: &ComPtr) {
    type Seek = unsafe extern "system" fn(*mut c_void, i64, u32, *mut u64) -> HRESULT;
    let f: Seek = std::mem::transmute(slot(s.as_ptr(), 5));
    f(s.as_ptr(), 0, 0, std::ptr::null_mut());
}

com_class!(Request, ICoreWebView2WebResourceRequest, |vt| {
    str_prop!(vt, ICoreWebView2WebResourceRequest, Request, get_Uri, put_Uri, uri);
    str_prop!(vt, ICoreWebView2WebResourceRequest, Request, get_Method, put_Method, method);
    set!(vt, ICoreWebView2WebResourceRequest, get_Content, req_get_content);
    set!(vt, ICoreWebView2WebResourceRequest, put_Content, req_put_content);
    set!(vt, ICoreWebView2WebResourceRequest, get_Headers, req_get_headers);
});

unsafe extern "system" fn req_get_content(this: *mut c_void, out: *mut *mut c_void) -> HRESULT {
    let c = Obj::<Request>::from_this(this).inner.content.borrow().clone();
    out_val(out, c.map_or(std::ptr::null_mut(), |c| c.into_raw()))
}

unsafe extern "system" fn req_put_content(this: *mut c_void, s: *mut c_void) -> HRESULT {
    *Obj::<Request>::from_this(this).inner.content.borrow_mut() = ComPtr::from_borrowed(s);
    S_OK
}

unsafe extern "system" fn req_get_headers(this: *mut c_void, out: *mut *mut c_void) -> HRESULT {
    let h = Obj::<Request>::from_this(this).inner.headers.clone();
    out_val(out, Obj::new(RequestHeaders(h)))
}

// ---- 응답 ----

pub struct Response {
    pub content: RefCell<Option<ComPtr>>,
    pub headers: HeaderList,
    pub status: Cell<i32>,
    pub reason: RefCell<String>,
}

com_class!(Response, ICoreWebView2WebResourceResponse, |vt| {
    set!(vt, ICoreWebView2WebResourceResponse, get_Content, resp_get_content);
    set!(vt, ICoreWebView2WebResourceResponse, put_Content, resp_put_content);
    set!(vt, ICoreWebView2WebResourceResponse, get_Headers, resp_get_headers);
    prop!(vt, ICoreWebView2WebResourceResponse, Response, get_StatusCode, put_StatusCode, status: i32);
    str_prop!(vt, ICoreWebView2WebResourceResponse, Response, get_ReasonPhrase, put_ReasonPhrase, reason);
});

unsafe extern "system" fn resp_get_content(this: *mut c_void, out: *mut *mut c_void) -> HRESULT {
    let c = Obj::<Response>::from_this(this).inner.content.borrow().clone();
    out_val(out, c.map_or(std::ptr::null_mut(), |c| c.into_raw()))
}

unsafe extern "system" fn resp_put_content(this: *mut c_void, s: *mut c_void) -> HRESULT {
    *Obj::<Response>::from_this(this).inner.content.borrow_mut() = ComPtr::from_borrowed(s);
    S_OK
}

unsafe extern "system" fn resp_get_headers(this: *mut c_void, out: *mut *mut c_void) -> HRESULT {
    let h = Obj::<Response>::from_this(this).inner.headers.clone();
    out_val(out, Obj::new(ResponseHeaders(h)))
}

/// Environment::CreateWebResourceResponse
pub unsafe fn create_response(content: *mut c_void, status: i32, reason: LPCWSTR, headers: LPCWSTR) -> *mut c_void {
    Obj::new(Response {
        content: RefCell::new(ComPtr::from_borrowed(content)),
        headers: parse_headers(&from_wide(headers)),
        status: Cell::new(status),
        reason: RefCell::new(from_wide(reason)),
    })
}

/// IStream(ISequentialStream::Read) 을 끝까지 읽는다
pub unsafe fn read_stream(s: &ComPtr) -> Vec<u8> {
    type Read = unsafe extern "system" fn(*mut c_void, *mut c_void, u32, *mut u32) -> HRESULT;
    let f: Read = std::mem::transmute(slot(s.as_ptr(), 3));
    let mut out = Vec::new();
    let mut buf = vec![0u8; 64 * 1024];
    loop {
        let mut n = 0u32;
        let hr = f(s.as_ptr(), buf.as_mut_ptr() as *mut c_void, buf.len() as u32, &mut n);
        if hr < 0 || n == 0 {
            break;
        }
        out.extend_from_slice(&buf[..n as usize]);
        if out.len() > 256 << 20 {
            wvlog!("리소스 응답이 너무 큼 (256MB 에서 자름)");
            break;
        }
    }
    out
}

/// 앱이 넣은 응답(우리 Response 객체) → (상태, 이유, 헤더, 본문)
pub unsafe fn response_parts(resp: &ComPtr) -> (i32, String, String, Vec<u8>) {
    let r = &Obj::<Response>::from_this(resp.as_ptr()).inner;
    let body = r.content.borrow().as_ref().map(|s| read_stream(s)).unwrap_or_default();
    (r.status.get(), r.reason.borrow().clone(), headers_to_string(&r.headers), body)
}

// ---- 이벤트 인자 ----

pub struct RequestedArgs {
    pub request: ComPtr,
    pub response: RefCell<Option<ComPtr>>,
    pub deferral: RefCell<Option<ComPtr>>,
    pub context: COREWEBVIEW2_WEB_RESOURCE_CONTEXT,
}

com_class!(RequestedArgs, ICoreWebView2WebResourceRequestedEventArgs2, |vt| {
    set!(vt, ICoreWebView2WebResourceRequestedEventArgs2, get_Request, args_get_request);
    set!(vt, ICoreWebView2WebResourceRequestedEventArgs2, get_Response, args_get_response);
    set!(vt, ICoreWebView2WebResourceRequestedEventArgs2, put_Response, args_put_response);
    set!(vt, ICoreWebView2WebResourceRequestedEventArgs2, GetDeferral, args_get_deferral);
    getter!(vt, ICoreWebView2WebResourceRequestedEventArgs2, RequestedArgs, get_ResourceContext: COREWEBVIEW2_WEB_RESOURCE_CONTEXT, |me| me.context);
    getter!(vt, ICoreWebView2WebResourceRequestedEventArgs2, RequestedArgs, get_RequestedSourceKind: COREWEBVIEW2_WEB_RESOURCE_REQUEST_SOURCE_KINDS, |_me| COREWEBVIEW2_WEB_RESOURCE_REQUEST_SOURCE_KINDS_DOCUMENT);
});

unsafe extern "system" fn args_get_request(this: *mut c_void, out: *mut *mut c_void) -> HRESULT {
    out_val(out, Obj::<RequestedArgs>::from_this(this).inner.request.clone().into_raw())
}

unsafe extern "system" fn args_get_response(this: *mut c_void, out: *mut *mut c_void) -> HRESULT {
    let r = Obj::<RequestedArgs>::from_this(this).inner.response.borrow().clone();
    out_val(out, r.map_or(std::ptr::null_mut(), |r| r.into_raw()))
}

unsafe extern "system" fn args_put_response(this: *mut c_void, r: *mut c_void) -> HRESULT {
    *Obj::<RequestedArgs>::from_this(this).inner.response.borrow_mut() = ComPtr::from_borrowed(r);
    S_OK
}

unsafe extern "system" fn args_get_deferral(this: *mut c_void, out: *mut *mut c_void) -> HRESULT {
    let me = &Obj::<RequestedArgs>::from_this(this).inner;
    let mut d = me.deferral.borrow_mut();
    if d.is_none() {
        *d = ComPtr::from_owned(Obj::new(Deferral { on_complete: Default::default() }));
    }
    out_val(out, d.as_ref().unwrap().clone().into_raw())
}

/// 가상 호스트 폴더에서 파일 응답 (없으면 404)
pub fn virtual_host_file(folder: &str, rel: &str) -> (i32, String, String, Vec<u8>) {
    let path = format!("{}\\{}", folder.trim_end_matches('\\'), rel.replace('/', "\\"));
    match std::fs::read(&path) {
        Ok(b) => (200, "OK".into(), format!("Content-Type: {}\n", wv_proto::conv::mime_for(rel)), b),
        Err(_) => (404, "Not Found".into(), String::new(), Vec::new()),
    }
}
