//! 시험용 WebView2 앱.
//!
//! wv-sample.exe <WebView2Loader.dll 경로> <런타임 폴더|-> <URL> [초 뒤 종료]
//!
//! 런타임 폴더를 `-` 로 주면 로더가 레지스트리로 찾는다. 결과는 stdout 에 한 줄씩 (`sample: …`).

#![windows_subsystem = "console"]
#![allow(clippy::missing_safety_doc)]

use std::cell::RefCell;
use windows_sys::Win32::Foundation::{GetLastError, LPARAM, LRESULT, WPARAM};
use windows_sys::Win32::System::LibraryLoader::{GetModuleHandleW, GetProcAddress, LoadLibraryW};
use windows_sys::Win32::UI::WindowsAndMessaging::*;
use wv_com::strings::{from_wide, wide};
use wv_com::wv2::*;
use wv_com::*;

macro_rules! say {
    ($($t:tt)*) => { println!("sample: {}", format_args!($($t)*)) };
}

wv_com::ssp_shim!();

type CreateEnv = unsafe extern "system" fn(LPCWSTR, LPCWSTR, *mut c_void, *mut c_void) -> HRESULT;

thread_local! {
    static MAIN: RefCell<State> = RefCell::new(State::default());
}

#[derive(Default)]
struct State {
    hwnd: HWND,
    url: String,
    controller: Option<ComPtr>,
    webview: Option<ComPtr>,
}

fn state<R>(f: impl FnOnce(&mut State) -> R) -> R {
    MAIN.with(|s| f(&mut s.borrow_mut()))
}

// 처리기 객체들 (상태 없음)
struct EnvDone;
struct CtlDone;
struct NavStarting;
struct NavCompleted;
struct ScriptDone;

com_class!(EnvDone, ICoreWebView2CreateCoreWebView2EnvironmentCompletedHandler, |vt| {
    set!(vt, ICoreWebView2CreateCoreWebView2EnvironmentCompletedHandler, Invoke, env_done);
});
com_class!(CtlDone, ICoreWebView2CreateCoreWebView2ControllerCompletedHandler, |vt| {
    set!(vt, ICoreWebView2CreateCoreWebView2ControllerCompletedHandler, Invoke, ctl_done);
});
com_class!(NavStarting, ICoreWebView2NavigationStartingEventHandler, |vt| {
    set!(vt, ICoreWebView2NavigationStartingEventHandler, Invoke, nav_starting);
});
com_class!(NavCompleted, ICoreWebView2NavigationCompletedEventHandler, |vt| {
    set!(vt, ICoreWebView2NavigationCompletedEventHandler, Invoke, nav_completed);
});
com_class!(ScriptDone, ICoreWebView2ExecuteScriptCompletedHandler, |vt| {
    set!(vt, ICoreWebView2ExecuteScriptCompletedHandler, Invoke, script_done);
});

unsafe extern "system" fn env_done(_this: *mut c_void, hr: HRESULT, env: *mut c_void) -> HRESULT {
    say!("환경 생성 완료 hr={hr:#x} env={env:?}");
    if hr < 0 || env.is_null() {
        PostQuitMessage(1);
        return S_OK;
    }
    let mut ver: LPWSTR = std::ptr::null_mut();
    if com_call!(env, ICoreWebView2Environment, get_BrowserVersionString, &mut ver) >= 0 {
        say!("BrowserVersionString={}", from_wide(ver));
    }
    let hwnd = state(|s| s.hwnd);
    let h = Obj::new(CtlDone);
    let r = com_call!(env, ICoreWebView2Environment, CreateCoreWebView2Controller, hwnd, h);
    drop(ComPtr::from_owned(h));
    say!("CreateCoreWebView2Controller → {r:#x}");
    S_OK
}

unsafe extern "system" fn ctl_done(_this: *mut c_void, hr: HRESULT, ctl: *mut c_void) -> HRESULT {
    say!("컨트롤러 생성 완료 hr={hr:#x}");
    let Some(ctl) = ComPtr::from_borrowed(ctl) else {
        PostQuitMessage(1);
        return S_OK;
    };
    let (hwnd, url) = state(|s| (s.hwnd, s.url.clone()));
    let mut rc: windows_sys::Win32::Foundation::RECT = std::mem::zeroed();
    GetClientRect(hwnd, &mut rc);
    let b = wv_com::RECT { left: rc.left, top: rc.top, right: rc.right, bottom: rc.bottom };
    com_call!(ctl.as_ptr(), ICoreWebView2Controller, put_Bounds, b);
    let mut wv = std::ptr::null_mut();
    com_call!(ctl.as_ptr(), ICoreWebView2Controller, get_CoreWebView2, &mut wv);
    let wv = ComPtr::from_owned(wv).expect("CoreWebView2");

    // .NET 래퍼처럼 최신 인터페이스 QI 도 해 본다
    for (n, iid) in [("ICoreWebView2_29", ICoreWebView2_29::IID), ("ICoreWebView2Controller4", ICoreWebView2Controller4::IID)] {
        let p = if n.contains("Controller") { &ctl } else { &wv };
        say!("QI {n}: {}", p.query(&iid).is_some());
    }

    let mut tok = EventRegistrationToken::default();
    let h = Obj::new(NavStarting);
    com_call!(wv.as_ptr(), ICoreWebView2, add_NavigationStarting, h, &mut tok);
    drop(ComPtr::from_owned(h));
    let h = Obj::new(NavCompleted);
    com_call!(wv.as_ptr(), ICoreWebView2, add_NavigationCompleted, h, &mut tok);
    drop(ComPtr::from_owned(h));

    let u = wide(&url);
    let r = com_call!(wv.as_ptr(), ICoreWebView2, Navigate, u.as_ptr());
    say!("Navigate({url}) → {r:#x}");
    state(|s| {
        s.controller = Some(ctl);
        s.webview = Some(wv);
    });
    S_OK
}

unsafe extern "system" fn nav_starting(_this: *mut c_void, _sender: *mut c_void, args: *mut c_void) -> HRESULT {
    let mut uri: LPWSTR = std::ptr::null_mut();
    com_call!(args, ICoreWebView2NavigationStartingEventArgs, get_Uri, &mut uri);
    say!("NavigationStarting {}", from_wide(uri));
    S_OK
}

unsafe extern "system" fn nav_completed(_this: *mut c_void, sender: *mut c_void, args: *mut c_void) -> HRESULT {
    let mut ok: BOOL = 0;
    com_call!(args, ICoreWebView2NavigationCompletedEventArgs, get_IsSuccess, &mut ok);
    let mut title: LPWSTR = std::ptr::null_mut();
    com_call!(sender, ICoreWebView2, get_DocumentTitle, &mut title);
    say!("NavigationCompleted 성공={ok} 제목={:?}", from_wide(title));
    let js = wide("document.title");
    let h = Obj::new(ScriptDone);
    com_call!(sender, ICoreWebView2, ExecuteScript, js.as_ptr(), h);
    drop(ComPtr::from_owned(h));
    S_OK
}

unsafe extern "system" fn script_done(_this: *mut c_void, hr: HRESULT, json: LPCWSTR) -> HRESULT {
    say!("ExecuteScript 결과 hr={hr:#x} {}", from_wide(json));
    S_OK
}

unsafe extern "system" fn wnd_proc(hwnd: HWND, msg: u32, wp: WPARAM, lp: LPARAM) -> LRESULT {
    match msg {
        WM_SIZE => {
            if let Some(c) = state(|s| s.controller.clone()) {
                let mut rc: windows_sys::Win32::Foundation::RECT = std::mem::zeroed();
                GetClientRect(hwnd, &mut rc);
                let b = wv_com::RECT { left: rc.left, top: rc.top, right: rc.right, bottom: rc.bottom };
                com_call!(c.as_ptr(), ICoreWebView2Controller, put_Bounds, b);
            }
            0
        }
        WM_TIMER => {
            say!("시간 끝, 종료");
            DestroyWindow(hwnd);
            0
        }
        WM_DESTROY => {
            if let Some(c) = state(|s| s.controller.take()) {
                com_call!(c.as_ptr(), ICoreWebView2Controller, Close);
            }
            state(|s| s.webview = None);
            PostQuitMessage(0);
            0
        }
        _ => DefWindowProcW(hwnd, msg, wp, lp),
    }
}

fn main() {
    let args: Vec<String> = std::env::args().collect();
    if args.len() < 4 {
        eprintln!("사용법: wv-sample.exe <WebView2Loader.dll> <런타임 폴더|-> <URL> [초]");
        std::process::exit(2);
    }
    unsafe {
        windows_sys::Win32::System::Com::CoInitializeEx(std::ptr::null(), 2 /* COINIT_APARTMENTTHREADED */);
        let lib = LoadLibraryW(wide(&args[1]).as_ptr());
        if lib.is_null() {
            say!("로더 열기 실패 {}", GetLastError());
            std::process::exit(1);
        }
        let Some(f) = GetProcAddress(lib, c"CreateCoreWebView2EnvironmentWithOptions".as_ptr() as _) else {
            say!("CreateCoreWebView2EnvironmentWithOptions 없음");
            std::process::exit(1);
        };
        let create: CreateEnv = std::mem::transmute(f);

        let class = wide("WvSample");
        let wc = WNDCLASSW {
            lpfnWndProc: Some(wnd_proc),
            hInstance: GetModuleHandleW(std::ptr::null()),
            lpszClassName: class.as_ptr(),
            hCursor: LoadCursorW(std::ptr::null_mut(), IDC_ARROW),
            ..std::mem::zeroed()
        };
        RegisterClassW(&wc);
        let title = wide("wv-sample");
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
            wc.hInstance,
            std::ptr::null(),
        );
        state(|s| {
            s.hwnd = hwnd;
            s.url = args[3].clone();
        });
        if let Some(secs) = args.get(4).and_then(|s| s.parse::<u32>().ok()) {
            SetTimer(hwnd, 1, secs * 1000, None);
        }

        let folder = wide(&args[2]);
        let folder_p = if args[2] == "-" { std::ptr::null() } else { folder.as_ptr() };
        let udf = wide(&format!("{}\\wv-sample-data", std::env::temp_dir().display()));
        let h = Obj::new(EnvDone);
        let hr = create(folder_p, udf.as_ptr(), std::ptr::null_mut(), h);
        drop(ComPtr::from_owned(h));
        say!("CreateCoreWebView2EnvironmentWithOptions → {hr:#x}");
        if hr < 0 {
            std::process::exit(1);
        }

        let mut msg: MSG = std::mem::zeroed();
        while GetMessageW(&mut msg, std::ptr::null_mut(), 0, 0) > 0 {
            TranslateMessage(&msg);
            DispatchMessageW(&msg);
        }
        say!("끝");
    }
}
