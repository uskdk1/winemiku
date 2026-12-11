//! UTF-16 문자열 도우미. WebView2 가 돌려주는 문자열(LPWSTR 출력)은 CoTaskMemAlloc 으로 할당해야 하고
//! 앱이 CoTaskMemFree 로 해제한다.

use crate::types::*;
use windows_sys::Win32::System::Com::CoTaskMemAlloc;

/// 널 종료 UTF-16 → String (널 포인터는 빈 문자열)
pub unsafe fn from_wide(p: *const u16) -> String {
    if p.is_null() {
        return String::new();
    }
    let mut n = 0;
    while *p.add(n) != 0 {
        n += 1;
    }
    String::from_utf16_lossy(std::slice::from_raw_parts(p, n))
}

/// 널 종료 UTF-16 (Win32 호출용)
pub fn wide(s: &str) -> Vec<u16> {
    s.encode_utf16().chain(std::iter::once(0)).collect()
}

/// CoTaskMemAlloc 으로 할당한 널 종료 UTF-16
pub fn co_alloc(s: &str) -> LPWSTR {
    let w = wide(s);
    unsafe {
        let p = CoTaskMemAlloc(w.len() * 2) as *mut u16;
        if !p.is_null() {
            std::ptr::copy_nonoverlapping(w.as_ptr(), p, w.len());
        }
        p
    }
}

/// `[out, retval] LPWSTR*` 채우기
pub unsafe fn out_str(out: *mut LPWSTR, s: &str) -> HRESULT {
    if out.is_null() {
        return E_POINTER;
    }
    *out = co_alloc(s);
    if (*out).is_null() {
        E_OUTOFMEMORY
    } else {
        S_OK
    }
}

/// `[out, retval] T*` 채우기
pub unsafe fn out_val<T>(out: *mut T, v: T) -> HRESULT {
    if out.is_null() {
        return E_POINTER;
    }
    out.write(v);
    S_OK
}
