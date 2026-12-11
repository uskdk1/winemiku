//! UI 스레드 일 처리.
//!
//! WebView2 는 완료 처리기와 이벤트를 앱의 UI 스레드(환경을 만든 스레드)의 메시지 루프에서 비동기로 부른다.
//! 스레드마다 메시지 전용 창을 하나 두고 `post` 로 받은 일을 그 창의 메시지로 실행한다.
//! 웹 콘텐츠를 보여 줄 자식 창(`content_window`)도 여기서 만든다.

use std::cell::Cell;
use std::sync::Once;
use windows_sys::Win32::Foundation::*;
use windows_sys::Win32::Graphics::Gdi::*;
use windows_sys::Win32::System::LibraryLoader::GetModuleHandleW;
use windows_sys::Win32::UI::WindowsAndMessaging::*;
use wv_com::strings::wide;
use wv_com::wvlog;

const WM_RUN: u32 = WM_APP + 0x57;
const DISPATCH_CLASS: &str = "WMWebView2Dispatch";
pub const CONTENT_CLASS: &str = "WMWebView2Content";

type Job = Box<dyn FnOnce()>;

thread_local! {
    static DISPATCH: Cell<HWND> = const { Cell::new(std::ptr::null_mut()) };
}

fn hinstance() -> HINSTANCE {
    unsafe { GetModuleHandleW(std::ptr::null()) }
}

fn register_classes() {
    static ONCE: Once = Once::new();
    ONCE.call_once(|| unsafe {
        let dispatch = wide(DISPATCH_CLASS);
        let wc = WNDCLASSW {
            lpfnWndProc: Some(dispatch_proc),
            hInstance: hinstance(),
            lpszClassName: dispatch.as_ptr(),
            ..std::mem::zeroed()
        };
        RegisterClassW(&wc);
        let content = wide(CONTENT_CLASS);
        let wc = WNDCLASSW {
            style: CS_HREDRAW | CS_VREDRAW,
            lpfnWndProc: Some(content_proc),
            hInstance: hinstance(),
            hCursor: LoadCursorW(std::ptr::null_mut(), IDC_ARROW),
            lpszClassName: content.as_ptr(),
            ..std::mem::zeroed()
        };
        RegisterClassW(&wc);
    });
}

/// 지금 스레드의 디스패치 창 (없으면 만든다)
pub fn dispatch_hwnd() -> HWND {
    DISPATCH.with(|d| {
        if d.get().is_null() {
            register_classes();
            let class = wide(DISPATCH_CLASS);
            let h = unsafe {
                CreateWindowExW(
                    0,
                    class.as_ptr(),
                    std::ptr::null(),
                    0,
                    0,
                    0,
                    0,
                    0,
                    HWND_MESSAGE,
                    std::ptr::null_mut(),
                    hinstance(),
                    std::ptr::null(),
                )
            };
            if h.is_null() {
                wvlog!("메시지 전용 창 생성 실패 {}", unsafe { GetLastError() });
            }
            d.set(h);
        }
        d.get()
    })
}

/// 다른 스레드에서 `hwnd`(어떤 UI 스레드의 디스패치 창) 스레드로 일을 넘긴다
pub fn post_to(hwnd: HWND, f: impl FnOnce() + Send + 'static) {
    let job: Box<Job> = Box::new(Box::new(f));
    let p = Box::into_raw(job);
    unsafe {
        if PostMessageW(hwnd, WM_RUN, 0, p as LPARAM) == 0 {
            wvlog!("PostMessage(다른 스레드) 실패 {}", GetLastError());
            drop(Box::from_raw(p));
        }
    }
}

/// 지금 스레드의 메시지 루프에서 나중에 실행
pub fn post(f: impl FnOnce() + 'static) {
    let job: Box<Job> = Box::new(Box::new(f));
    let p = Box::into_raw(job);
    unsafe {
        if PostMessageW(dispatch_hwnd(), WM_RUN, 0, p as LPARAM) == 0 {
            wvlog!("PostMessage 실패 {}", GetLastError());
            drop(Box::from_raw(p));
        }
    }
}

unsafe extern "system" fn dispatch_proc(hwnd: HWND, msg: u32, wp: WPARAM, lp: LPARAM) -> LRESULT {
    if msg == WM_RUN {
        let job = Box::from_raw(lp as *mut Job);
        let _ = wv_com::guard("ui::post", || {
            job();
            0
        });
        return 0;
    }
    DefWindowProcW(hwnd, msg, wp, lp)
}

/// 웹 콘텐츠 자식 창. 엔진이 붙기 전에는 창 제목(현재 URL)을 흰 바탕에 그린다.
pub fn content_window(parent: HWND) -> HWND {
    register_classes();
    let class = wide(CONTENT_CLASS);
    unsafe {
        CreateWindowExW(
            0,
            class.as_ptr(),
            std::ptr::null(),
            WS_CHILD | WS_CLIPSIBLINGS | WS_CLIPCHILDREN,
            0,
            0,
            0,
            0,
            parent,
            std::ptr::null_mut(),
            hinstance(),
            std::ptr::null(),
        )
    }
}

unsafe extern "system" fn content_proc(hwnd: HWND, msg: u32, wp: WPARAM, lp: LPARAM) -> LRESULT {
    if let Some(r) = crate::surface::proc(hwnd, msg, wp, lp) {
        return r;
    }
    match msg {
        WM_PAINT => {
            let mut ps: PAINTSTRUCT = std::mem::zeroed();
            let dc = BeginPaint(hwnd, &mut ps);
            let mut rc: RECT = std::mem::zeroed();
            GetClientRect(hwnd, &mut rc);
            FillRect(dc, &rc, GetStockObject(WHITE_BRUSH) as HBRUSH);
            let mut title = [0u16; 2048];
            let n = GetWindowTextW(hwnd, title.as_mut_ptr(), title.len() as i32);
            let text: Vec<u16> =
                "wm-webview (엔진 연결 전)\n".encode_utf16().chain(title[..n as usize].iter().copied()).collect();
            rc.left += 12;
            rc.top += 12;
            DrawTextW(dc, text.as_ptr(), text.len() as i32, &mut rc, DT_LEFT | DT_TOP | DT_WORDBREAK);
            EndPaint(hwnd, &ps);
            0
        }
        WM_ERASEBKGND => 1,
        _ => DefWindowProcW(hwnd, msg, wp, lp),
    }
}
