//! Wine Unixlib ↔ Rust FFI 공통 유틸리티.
//!
//! 드라이버별 Rust 크레이트(`winewayland-rs`, `wpnapps-rs` 등)가 공통으로 사용한다.

use std::ffi::{c_char, CString};
use std::panic::{catch_unwind, AssertUnwindSafe};
use std::sync::atomic::{AtomicPtr, Ordering};

/// C 쪽(Wine)에서 등록하는 로그 콜백 시그니처: `void (*fn)(int level, const char *msg)`
/// level: 0 = ERR, 1 = WARN, 2 = TRACE
pub type LogCallback = unsafe extern "C" fn(level: i32, msg: *const c_char);

static LOG_CB: AtomicPtr<()> = AtomicPtr::new(std::ptr::null_mut());

/// 로그 레벨 상수 (C 쪽 콜백과 약속)
pub const LOG_ERR: i32 = 0;
pub const LOG_WARN: i32 = 1;
pub const LOG_TRACE: i32 = 2;

/// Wine 드라이버 초기화 시 C 쪽 로거(`WINEDEBUG` 채널)를 등록한다.
#[no_mangle]
pub unsafe extern "C" fn winemiku_rs_set_logger(cb: Option<LogCallback>) {
    let ptr = match cb {
        Some(f) => f as *mut (),
        None => std::ptr::null_mut(),
    };
    LOG_CB.store(ptr, Ordering::Release);
}

/// Wine 로그 콜백이 등록되어 있으면 그쪽으로, 아니면 stderr로 출력한다.
pub fn log_msg(level: i32, msg: &str) {
    let ptr = LOG_CB.load(Ordering::Acquire);
    if !ptr.is_null() {
        if let Ok(cstr) = CString::new(msg.replace('\0', " ")) {
            // SAFETY: winemiku_rs_set_logger 로 등록된 유효한 LogCallback 함수 포인터
            let cb: LogCallback = unsafe { std::mem::transmute(ptr) };
            unsafe { cb(level, cstr.as_ptr()) };
            return;
        }
    }
    let tag = match level {
        LOG_ERR => "ERR",
        LOG_WARN => "WARN",
        _ => "TRACE",
    };
    eprintln!("[winemiku-rs:{tag}] {msg}");
}

#[macro_export]
macro_rules! wine_err {
    ($($arg:tt)*) => {
        $crate::log_msg($crate::LOG_ERR, &format!($($arg)*))
    };
}

#[macro_export]
macro_rules! wine_warn {
    ($($arg:tt)*) => {
        $crate::log_msg($crate::LOG_WARN, &format!($($arg)*))
    };
}

#[macro_export]
macro_rules! wine_trace {
    ($($arg:tt)*) => {
        $crate::log_msg($crate::LOG_TRACE, &format!($($arg)*))
    };
}

/// Wine이 프로세스 종료 시 스레드를 `pthread_cancel`로 강제 종료할 때,
/// glibc forced-unwind가 Rust `catch_unwind`에 잡히면 `FATAL: exception not rethrown`이 발생한다.
/// FFI 진입 동안 cancellation을 잠시 유예하고 반환 시 복원한다.
#[cfg(target_os = "linux")]
struct CancelGuard {
    old_state: i32,
}

#[cfg(target_os = "linux")]
impl CancelGuard {
    const PTHREAD_CANCEL_DISABLE: i32 = 1;

    fn new() -> Self {
        extern "C" {
            fn pthread_setcancelstate(state: i32, oldstate: *mut i32) -> i32;
        }
        let mut old_state = 0;
        unsafe {
            pthread_setcancelstate(Self::PTHREAD_CANCEL_DISABLE, &mut old_state);
        }
        Self { old_state }
    }
}

#[cfg(target_os = "linux")]
impl Drop for CancelGuard {
    fn drop(&mut self) {
        extern "C" {
            fn pthread_setcancelstate(state: i32, oldstate: *mut i32) -> i32;
        }
        unsafe {
            pthread_setcancelstate(self.old_state, std::ptr::null_mut());
        }
    }
}

/// `extern "C"` 진입점에서 패닉이 C 스택으로 unwind 되는 UB를 막는다.
/// 패닉이 발생하면 Wine 로그에 원인을 남기고 `fallback`을 반환한다.
pub fn ffi_guard<T, F>(fn_name: &str, fallback: T, f: F) -> T
where
    F: FnOnce() -> T,
{
    #[cfg(target_os = "linux")]
    let _cancel_guard = CancelGuard::new();

    match catch_unwind(AssertUnwindSafe(f)) {
        Ok(v) => v,
        Err(payload) => {
            let reason = if let Some(s) = payload.downcast_ref::<&str>() {
                *s
            } else if let Some(s) = payload.downcast_ref::<String>() {
                s.as_str()
            } else {
                "unknown panic payload"
            };
            log_msg(LOG_ERR, &format!("panic in {fn_name}: {reason}"));
            fallback
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn ffi_guard_returns_value_on_ok() {
        let v = ffi_guard("ok_fn", -1, || 42);
        assert_eq!(v, 42);
    }

    #[test]
    fn ffi_guard_catches_panic_and_returns_fallback() {
        let v = ffi_guard("panic_fn", -1, || -> i32 {
            panic!("boom");
        });
        assert_eq!(v, -1);
    }
}
