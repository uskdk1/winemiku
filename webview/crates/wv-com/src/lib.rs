//! WebView2 COM 정의와 COM 객체 틀.
//!
//! - [`wv2`]: WebView2.idl 에서 생성한 열거형·구조체·인터페이스 정의 (`wv-idl` 문서 참고)
//! - [`Obj`]/[`Class`]: 우리가 구현하는 COM 객체. vtable 은 사슬의 가장 최신 인터페이스 하나로 만들고,
//!   구현하지 않은 슬롯은 [`stub`] 이 이름을 기록한 뒤 `E_NOTIMPL` 을 돌려준다.
//! - [`ComPtr`]: 앱이 넘겨준 COM 포인터 (AddRef/Release 관리)와 [`com_call!`] 로 메서드 호출

#![allow(clippy::missing_safety_doc)]

pub mod log;
pub mod strings;
pub mod types;

use std::cell::Cell;
use std::sync::atomic::{AtomicU32, Ordering};
use std::sync::OnceLock;
pub use types::*;

#[allow(non_snake_case, non_camel_case_types, non_upper_case_globals, dead_code, clippy::all)]
pub mod wv2 {
    use crate::types::*;
    include!(concat!(env!("OUT_DIR"), "/webview2.rs"));
}

/// 구현하지 않은 메서드 (생성된 stub_K 가 부른다). 처음 불릴 때만 기록한다 (같은 메서드를 반복 호출하는 앱이 많다).
pub fn stub_hit(k: usize) -> HRESULT {
    static SEEN: OnceLock<std::sync::Mutex<std::collections::HashSet<usize>>> = OnceLock::new();
    let seen = SEEN.get_or_init(Default::default);
    if seen.lock().map(|mut s| s.insert(k)).unwrap_or(false) {
        let (i, m) = wv2::DECLS[k];
        wvlog!("미구현 {i}::{m}");
    }
    E_NOTIMPL
}

/// 우리가 구현하는 COM 클래스. [`com_class!`] 로 선언한다.
pub trait Class: Sized + 'static {
    /// 기록용 이름
    const NAME: &'static str;
    /// QueryInterface 가 받는 IID (IUnknown 은 따로 받는다)
    const CHAIN: &'static [GUID];
    /// vtable 슬롯 → 전역 선언 번호 (가장 최신 인터페이스의 DECL)
    const DECL: &'static [u16];
    /// 구현한 슬롯을 채운다. 나머지는 stub
    fn fill(vt: &mut [usize]);
    /// 이 클래스의 vtable (처음 쓸 때 한 번 만든다)
    fn vtable() -> &'static [usize];
}

/// vtable 만들기 ([`com_class!`] 가 부른다)
pub fn build_vtable<T: Class>() -> &'static [usize] {
    let mut vt: Vec<usize> = T::DECL.iter().map(|&d| wv2::stub_addr(d as usize)).collect();
    vt[0] = qi::<T> as *const () as usize;
    vt[1] = add_ref::<T> as *const () as usize;
    vt[2] = release::<T> as *const () as usize;
    T::fill(&mut vt);
    Box::leak(vt.into_boxed_slice())
}

/// 우리 COM 객체의 메모리 모양: vtable 포인터가 맨 앞
#[repr(C)]
pub struct Obj<T: Class> {
    vtbl: *const usize,
    refs: AtomicU32,
    pub inner: T,
}

impl<T: Class> Obj<T> {
    /// 참조 1 을 가진 새 객체. 돌려준 포인터가 COM 인터페이스 포인터다.
    pub fn new(inner: T) -> *mut c_void {
        let b = Box::new(Obj { vtbl: T::vtable().as_ptr(), refs: AtomicU32::new(1), inner });
        Box::into_raw(b) as *mut c_void
    }

    /// 인터페이스 포인터 → 객체. `this` 는 반드시 이 클래스의 객체여야 한다.
    pub unsafe fn from_this<'a>(this: *mut c_void) -> &'a Obj<T> {
        &*(this as *const Obj<T>)
    }

    pub fn as_ptr(&self) -> *mut c_void {
        self as *const _ as *mut c_void
    }

    pub fn add_ref(&self) {
        self.refs.fetch_add(1, Ordering::Relaxed);
    }
}

unsafe extern "system" fn qi<T: Class>(this: *mut c_void, riid: *const GUID, ppv: *mut *mut c_void) -> HRESULT {
    if ppv.is_null() {
        return E_POINTER;
    }
    if riid.is_null() {
        *ppv = std::ptr::null_mut();
        return E_INVALIDARG;
    }
    let iid = *riid;
    if iid == IID_IUNKNOWN || T::CHAIN.contains(&iid) {
        Obj::<T>::from_this(this).add_ref();
        *ppv = this;
        return S_OK;
    }
    *ppv = std::ptr::null_mut();
    log::unknown_iid(T::NAME, &iid);
    E_NOINTERFACE
}

unsafe extern "system" fn add_ref<T: Class>(this: *mut c_void) -> u32 {
    Obj::<T>::from_this(this).refs.fetch_add(1, Ordering::Relaxed) + 1
}

unsafe extern "system" fn release<T: Class>(this: *mut c_void) -> u32 {
    let n = Obj::<T>::from_this(this).refs.fetch_sub(1, Ordering::AcqRel) - 1;
    if n == 0 {
        drop(Box::from_raw(this as *mut Obj<T>));
    }
    n
}

/// COM 클래스 선언.
///
/// ```ignore
/// com_class!(Controller, ICoreWebView2Controller4, |vt| {
///     set!(vt, ICoreWebView2Controller4, get_IsVisible, ctl_get_is_visible);
/// });
/// ```
#[macro_export]
macro_rules! com_class {
    ($ty:ty, $iface:ident, |$vt:ident| $fill:block) => {
        impl $crate::Class for $ty {
            const NAME: &'static str = stringify!($ty);
            const CHAIN: &'static [$crate::GUID] = $crate::wv2::$iface::CHAIN;
            const DECL: &'static [u16] = &$crate::wv2::$iface::DECL;
            fn fill($vt: &mut [usize]) $fill
            fn vtable() -> &'static [usize] {
                static VT: std::sync::OnceLock<&'static [usize]> = std::sync::OnceLock::new();
                VT.get_or_init(|| $crate::build_vtable::<$ty>())
            }
        }
    };
}

/// vtable 슬롯 하나 채우기. 함수 타입이 IDL 과 다르면 컴파일 오류가 난다.
#[macro_export]
macro_rules! set {
    ($vt:ident, $iface:ident, $m:ident, $f:expr) => {
        $vt[$crate::wv2::$iface::slot::$m] = ($f as $crate::wv2::$iface::pfn::$m) as usize
    };
}

/// 다른 쪽(앱)의 COM 포인터. 만들 때 AddRef, 버릴 때 Release.
pub struct ComPtr(*mut c_void);

impl ComPtr {
    /// 빌린 포인터에서 (AddRef 함)
    pub unsafe fn from_borrowed(p: *mut c_void) -> Option<ComPtr> {
        if p.is_null() {
            return None;
        }
        let f: wv2_unknown::AddRef = std::mem::transmute(slot(p, 1));
        f(p);
        Some(ComPtr(p))
    }

    /// 이미 참조를 가진 포인터에서 (AddRef 안 함)
    pub unsafe fn from_owned(p: *mut c_void) -> Option<ComPtr> {
        (!p.is_null()).then_some(ComPtr(p))
    }

    pub fn as_ptr(&self) -> *mut c_void {
        self.0
    }

    /// 다른 인터페이스로 QueryInterface
    pub fn query(&self, iid: &GUID) -> Option<ComPtr> {
        unsafe {
            let f: wv2_unknown::QueryInterface = std::mem::transmute(slot(self.0, 0));
            let mut out = std::ptr::null_mut();
            (f(self.0, iid, &mut out) >= 0).then(|| ComPtr(out)).filter(|p| !p.0.is_null())
        }
    }

    /// 넘겨줄 때 (참조 하나를 넘김)
    pub fn into_raw(self) -> *mut c_void {
        let p = self.0;
        std::mem::forget(self);
        p
    }
}

impl Clone for ComPtr {
    fn clone(&self) -> Self {
        unsafe { ComPtr::from_borrowed(self.0).unwrap() }
    }
}

impl Drop for ComPtr {
    fn drop(&mut self) {
        unsafe {
            let f: wv2_unknown::Release = std::mem::transmute(slot(self.0, 2));
            f(self.0);
        }
    }
}

mod wv2_unknown {
    use super::*;
    pub type QueryInterface = unsafe extern "system" fn(*mut c_void, *const GUID, *mut *mut c_void) -> HRESULT;
    pub type AddRef = unsafe extern "system" fn(*mut c_void) -> u32;
    pub type Release = unsafe extern "system" fn(*mut c_void) -> u32;
}

/// COM 포인터 `p` 의 vtable 슬롯 `k` 에 있는 함수 주소
pub unsafe fn slot(p: *mut c_void, k: usize) -> usize {
    let vt = *(p as *const *const usize);
    *vt.add(k)
}

/// 앱 쪽 COM 메서드 호출: `com_call!(ptr, ICoreWebView2EnvironmentOptions, get_Language, &mut out)`
#[macro_export]
macro_rules! com_call {
    ($p:expr, $iface:ident, $m:ident $(, $a:expr)* $(,)?) => {{
        let p: *mut $crate::c_void = $p;
        let f: $crate::wv2::$iface::pfn::$m = std::mem::transmute($crate::slot(p, $crate::wv2::$iface::slot::$m));
        f(p $(, $a)*)
    }};
}

/// 구현 함수 몸체를 감싼다: 패닉이 앱으로 넘어가지 않게 막고 E_UNEXPECTED 로 바꾼다.
pub fn guard(what: &str, f: impl FnOnce() -> HRESULT) -> HRESULT {
    match std::panic::catch_unwind(std::panic::AssertUnwindSafe(f)) {
        Ok(hr) => hr,
        Err(e) => {
            let msg = e
                .downcast_ref::<&str>()
                .map(|s| s.to_string())
                .or_else(|| e.downcast_ref::<String>().cloned())
                .unwrap_or_default();
            wvlog!("패닉 {what}: {msg}");
            E_UNEXPECTED
        }
    }
}

/// 객체 하나의 이벤트 처리기들. 이벤트 이름("NavigationStarting" 등) → (토큰, 처리기) 목록.
/// 토큰은 객체 안에서 유일하다.
#[derive(Default)]
pub struct Events {
    next: Cell<i64>,
    map: std::cell::RefCell<std::collections::HashMap<&'static str, Vec<(i64, ComPtr)>>>,
}

impl Events {
    /// 토큰 출력이 NULL 이어도 등록한다 (해제하지 않을 이벤트에 NULL 을 넘기는 앱이 있다: Google Drive.
    /// 진짜 WebView2 는 허용하고, E_POINTER 를 돌려주면 Drive 는 치명 오류로 보고 재시작을 반복했다)
    pub unsafe fn add(&self, name: &'static str, handler: *mut c_void, token: *mut EventRegistrationToken) -> HRESULT {
        let Some(h) = ComPtr::from_borrowed(handler) else { return E_INVALIDARG };
        let id = self.next.get() + 1;
        self.next.set(id);
        self.map.borrow_mut().entry(name).or_default().push((id, h));
        if !token.is_null() {
            (*token).value = id;
        }
        S_OK
    }

    pub fn remove(&self, name: &'static str, token: EventRegistrationToken) -> HRESULT {
        if let Some(v) = self.map.borrow_mut().get_mut(name) {
            v.retain(|(id, _)| *id != token.value);
        }
        S_OK
    }

    /// 지금 등록된 처리기들 (호출 중에 등록·해제해도 되도록 복사본)
    pub fn handlers(&self, name: &str) -> Vec<ComPtr> {
        self.map.borrow().get(name).map(|v| v.iter().map(|(_, h)| h.clone()).collect()).unwrap_or_default()
    }

    pub fn has(&self, name: &str) -> bool {
        self.map.borrow().get(name).is_some_and(|v| !v.is_empty())
    }
}

/// 이벤트를 가진 클래스. [`com_class!`] 의 `fill` 에서 `wv2::<인터페이스>::fill_events::<Self>(vt)` 를 부른다.
pub trait EventSource: Class {
    fn events(&self) -> &Events;
}

/// 슬롯 S 의 메서드 이름에서 이벤트 이름 ("add_NavigationStarting" → "NavigationStarting")
fn event_name<T: Class>(s: usize, prefix: &str) -> &'static str {
    let (_, m) = wv2::DECLS[T::DECL[s] as usize];
    m.strip_prefix(prefix).unwrap_or(m)
}

pub unsafe extern "system" fn add_event<T: EventSource, const S: usize>(
    this: *mut c_void,
    handler: *mut c_void,
    token: *mut EventRegistrationToken,
) -> HRESULT {
    let name = event_name::<T>(S, "add_");
    let hr = Obj::<T>::from_this(this).inner.events().add(name, handler, token);
    wvlog!("{}::add_{name} → {hr:#x}", T::NAME);
    hr
}

pub unsafe extern "system" fn remove_event<T: EventSource, const S: usize>(
    this: *mut c_void,
    token: EventRegistrationToken,
) -> HRESULT {
    Obj::<T>::from_this(this).inner.events().remove(event_name::<T>(S, "remove_"), token)
}

/// 32비트 mingw 의 정적 mcfgthread 가 부르는 스택 보호 심볼 (libssp DLL 의존을 피한다).
/// 링크 순서 때문에 rlib 이 아니라 최종 크레이트(DLL·exe) 안에 있어야 해서 매크로로 넣는다.
#[macro_export]
macro_rules! ssp_shim {
    () => {
        #[cfg(target_arch = "x86")]
        #[no_mangle]
        pub static mut __stack_chk_guard: usize = 0x2f8a_7c13;
        #[cfg(target_arch = "x86")]
        #[no_mangle]
        pub extern "C" fn __stack_chk_fail() -> ! {
            std::process::abort()
        }
    };
}
