//! 기본 새 창: 앱이 NewWindowRequested 를 처리하지 않으면 WebView2 처럼 우리가 최상위 창을 열어
//! 호스트가 만든 새 창 엔진 뷰를 붙인다. 페이지가 window.close() 하면 창을 닫는다.

use crate::controller::Controller;
use std::sync::Once;
use windows_sys::Win32::Foundation::{GetLastError, LPARAM, LRESULT, WPARAM};
use windows_sys::Win32::System::LibraryLoader::GetModuleHandleW;
use windows_sys::Win32::UI::WindowsAndMessaging::*;
use wv_com::strings::wide;
use wv_com::*;
use wv_proto::ViewId;

const CLASS: &str = "WMWebView2Popup";

fn register() {
    static ONCE: Once = Once::new();
    ONCE.call_once(|| unsafe {
        let c = wide(CLASS);
        let wc = WNDCLASSW {
            lpfnWndProc: Some(proc_),
            hInstance: GetModuleHandleW(std::ptr::null()),
            hCursor: LoadCursorW(std::ptr::null_mut(), IDC_ARROW),
            lpszClassName: c.as_ptr(),
            ..std::mem::zeroed()
        };
        RegisterClassW(&wc);
    });
}

/// 컨트롤러 (창의 GWLP_USERDATA 에 Box 로)
fn controller(hwnd: HWND) -> Option<&'static ComPtr> {
    unsafe { (GetWindowLongPtrW(hwnd, GWLP_USERDATA) as *const ComPtr).as_ref() }
}

unsafe fn fit(hwnd: HWND) {
    if let Some(c) = controller(hwnd) {
        let mut rc: windows_sys::Win32::Foundation::RECT = std::mem::zeroed();
        GetClientRect(hwnd, &mut rc);
        let b = wv_com::RECT { left: 0, top: 0, right: rc.right, bottom: rc.bottom };
        com_call!(c.as_ptr(), ICoreWebView2Controller, put_Bounds, b);
    }
}

unsafe extern "system" fn proc_(hwnd: HWND, msg: u32, wp: WPARAM, lp: LPARAM) -> LRESULT {
    match msg {
        WM_SIZE => {
            fit(hwnd);
            0
        }
        WM_CLOSE => {
            let p = SetWindowLongPtrW(hwnd, GWLP_USERDATA, 0) as *mut ComPtr;
            if !p.is_null() {
                let c = Box::from_raw(p);
                com_call!(c.as_ptr(), ICoreWebView2Controller, Close);
            }
            DestroyWindow(hwnd);
            0
        }
        _ => DefWindowProcW(hwnd, msg, wp, lp),
    }
}

/// 새 창을 열어 엔진 뷰 `pending` 을 붙인다
pub fn open(env: ComPtr, pending: ViewId, uri: &str) -> Option<()> {
    register();
    unsafe {
        let class = wide(CLASS);
        let title = wide(uri);
        let hwnd = CreateWindowExW(
            0,
            class.as_ptr(),
            title.as_ptr(),
            WS_OVERLAPPEDWINDOW | WS_VISIBLE,
            CW_USEDEFAULT,
            CW_USEDEFAULT,
            900,
            700,
            std::ptr::null_mut(),
            std::ptr::null_mut(),
            GetModuleHandleW(std::ptr::null()),
            std::ptr::null(),
        );
        if hwnd.is_null() {
            wvlog!("새 창 생성 실패 {}", GetLastError());
            return None;
        }
        let ctl = match Controller::create(env, hwnd, Some(pending)) {
            Ok(c) => c,
            Err(_) => {
                DestroyWindow(hwnd);
                return None;
            }
        };
        // 페이지의 window.close() → 이 창 닫기
        let mut wv = std::ptr::null_mut();
        com_call!(ctl.as_ptr(), ICoreWebView2Controller, get_CoreWebView2, &mut wv);
        if let Some(wv) = ComPtr::from_owned(wv) {
            let h = hwnd as usize;
            *Obj::<crate::webview::WebView>::from_this(wv.as_ptr()).inner.on_close.borrow_mut() = Some(Box::new(move || {
                PostMessageW(h as HWND, WM_CLOSE, 0, 0);
            }));
        }
        SetWindowLongPtrW(hwnd, GWLP_USERDATA, Box::into_raw(Box::new(ctl)) as _);
        fit(hwnd);
        wvlog!("기본 새 창 열음 {uri}");
        Some(())
    }
}
