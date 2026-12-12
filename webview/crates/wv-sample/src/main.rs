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
    env: Option<ComPtr>,
    /// 환경을 다시 만들 때 쓸 것 (만드는 함수, 런타임 폴더, 사용자 데이터 폴더)
    create: Option<(CreateEnv, Option<Vec<u16>>, Vec<u16>)>,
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

/// ProcessFailed: 웹 프로세스가 죽으면 새로 고침, 브라우저(호스트)가 죽으면 환경부터 다시 만든다 (실제 앱들이 하는 것)
struct ProcFailed;
com_class!(ProcFailed, ICoreWebView2ProcessFailedEventHandler, |vt| {
    set!(vt, ICoreWebView2ProcessFailedEventHandler, Invoke, process_failed);
});

unsafe extern "system" fn process_failed(_this: *mut c_void, sender: *mut c_void, args: *mut c_void) -> HRESULT {
    let mut kind = 0;
    com_call!(args, ICoreWebView2ProcessFailedEventArgs, get_ProcessFailedKind, &mut kind);
    let (mut reason, mut code) = (0, 0);
    com_call!(args, ICoreWebView2ProcessFailedEventArgs2, get_Reason, &mut reason);
    com_call!(args, ICoreWebView2ProcessFailedEventArgs2, get_ExitCode, &mut code);
    let mut d: LPWSTR = std::ptr::null_mut();
    com_call!(args, ICoreWebView2ProcessFailedEventArgs2, get_ProcessDescription, &mut d);
    say!("ProcessFailed 종류={kind} 이유={reason} 종료 코드={code} ({})", from_wide(d));
    match kind {
        COREWEBVIEW2_PROCESS_FAILED_KIND_RENDER_PROCESS_EXITED | COREWEBVIEW2_PROCESS_FAILED_KIND_RENDER_PROCESS_UNRESPONSIVE => {
            say!("새로 고침");
            com_call!(sender, ICoreWebView2, Reload);
        }
        COREWEBVIEW2_PROCESS_FAILED_KIND_BROWSER_PROCESS_EXITED => {
            say!("환경 다시 만들기");
            if let Some(c) = state(|s| s.controller.take()) {
                com_call!(c.as_ptr(), ICoreWebView2Controller, Close);
            }
            state(|s| {
                s.webview = None;
                s.env = None;
            });
            create_env();
        }
        _ => {}
    }
    S_OK
}

/// 환경 만들기 (처음과 브라우저가 죽은 뒤)
unsafe fn create_env() {
    let Some((create, folder, udf)) = state(|s| s.create.clone()) else { return };
    let h = Obj::new(EnvDone);
    let hr = create(folder.as_ref().map_or(std::ptr::null(), |f| f.as_ptr()), udf.as_ptr(), std::ptr::null_mut(), h);
    drop(ComPtr::from_owned(h));
    say!("CreateCoreWebView2EnvironmentWithOptions → {hr:#x}");
}

/// WV_SAMPLE_DOWNLOAD=log | cancel | <윈도 경로>: DownloadStarting 기록, 취소, 또는 저장 위치 바꾸기
struct DownloadHandler;
com_class!(DownloadHandler, ICoreWebView2DownloadStartingEventHandler, |vt| {
    set!(vt, ICoreWebView2DownloadStartingEventHandler, Invoke, download_starting);
});

unsafe extern "system" fn download_starting(_this: *mut c_void, _sender: *mut c_void, args: *mut c_void) -> HRESULT {
    let mut op = std::ptr::null_mut();
    com_call!(args, ICoreWebView2DownloadStartingEventArgs, get_DownloadOperation, &mut op);
    let Some(op) = ComPtr::from_owned(op) else { return S_OK };
    let (mut u, mut m, mut d): (LPWSTR, LPWSTR, LPWSTR) = (std::ptr::null_mut(), std::ptr::null_mut(), std::ptr::null_mut());
    let mut total = 0i64;
    com_call!(op.as_ptr(), ICoreWebView2DownloadOperation, get_Uri, &mut u);
    com_call!(op.as_ptr(), ICoreWebView2DownloadOperation, get_MimeType, &mut m);
    com_call!(op.as_ptr(), ICoreWebView2DownloadOperation, get_ContentDisposition, &mut d);
    com_call!(op.as_ptr(), ICoreWebView2DownloadOperation, get_TotalBytesToReceive, &mut total);
    let mut p: LPWSTR = std::ptr::null_mut();
    com_call!(args, ICoreWebView2DownloadStartingEventArgs, get_ResultFilePath, &mut p);
    say!("DownloadStarting uri={} mime={} 크기={total} disposition={} 기본 경로={}", from_wide(u), from_wide(m), from_wide(d), from_wide(p));
    match std::env::var("WV_SAMPLE_DOWNLOAD").as_deref() {
        Ok("cancel") => {
            com_call!(args, ICoreWebView2DownloadStartingEventArgs, put_Cancel, 1);
        }
        Ok("log") | Err(_) => {}
        Ok(path) => {
            let w = wide(path);
            com_call!(args, ICoreWebView2DownloadStartingEventArgs, put_ResultFilePath, w.as_ptr());
        }
    }
    S_OK
}

/// WV_SAMPLE_DIALOG=app: 기본 대화 상자를 끄고 앱이 답한다 (prompt 는 "앱 답", confirm 은 확인)
struct DialogHandler;
com_class!(DialogHandler, ICoreWebView2ScriptDialogOpeningEventHandler, |vt| {
    set!(vt, ICoreWebView2ScriptDialogOpeningEventHandler, Invoke, dialog_opening);
});

unsafe extern "system" fn dialog_opening(_this: *mut c_void, _sender: *mut c_void, args: *mut c_void) -> HRESULT {
    let mut kind = 0;
    com_call!(args, ICoreWebView2ScriptDialogOpeningEventArgs, get_Kind, &mut kind);
    let mut m: LPWSTR = std::ptr::null_mut();
    com_call!(args, ICoreWebView2ScriptDialogOpeningEventArgs, get_Message, &mut m);
    say!("ScriptDialogOpening 종류={kind} 메시지={}", from_wide(m));
    let t = wide("앱 답");
    com_call!(args, ICoreWebView2ScriptDialogOpeningEventArgs, put_ResultText, t.as_ptr());
    com_call!(args, ICoreWebView2ScriptDialogOpeningEventArgs, Accept);
    S_OK
}

/// WV_SAMPLE_FILTER: *://res.local/* 요청에 직접 만든 내용으로 응답
struct ResHandler;
com_class!(ResHandler, ICoreWebView2WebResourceRequestedEventHandler, |vt| {
    set!(vt, ICoreWebView2WebResourceRequestedEventHandler, Invoke, res_requested);
});

#[link(name = "shlwapi")]
extern "system" {
    fn SHCreateMemStream(data: *const u8, len: u32) -> *mut c_void;
}

unsafe extern "system" fn res_requested(_this: *mut c_void, _sender: *mut c_void, args: *mut c_void) -> HRESULT {
    let mut req = std::ptr::null_mut();
    com_call!(args, ICoreWebView2WebResourceRequestedEventArgs, get_Request, &mut req);
    let Some(req) = ComPtr::from_owned(req) else { return S_OK };
    let mut u: LPWSTR = std::ptr::null_mut();
    com_call!(req.as_ptr(), ICoreWebView2WebResourceRequest, get_Uri, &mut u);
    let uri = from_wide(u);
    say!("WebResourceRequested {uri}");
    if uri.contains("addhdr") {
        // 응답은 안 하고 요청 머리글만 고친다 (인증 머리글 붙이는 앱 흉내)
        let mut h = std::ptr::null_mut();
        com_call!(req.as_ptr(), ICoreWebView2WebResourceRequest, get_Headers, &mut h);
        if let Some(h) = ComPtr::from_owned(h) {
            let (n, v) = (wide("X-Test"), wide("app"));
            com_call!(h.as_ptr(), ICoreWebView2HttpRequestHeaders, SetHeader, n.as_ptr(), v.as_ptr());
        }
        return S_OK;
    }
    if !uri.contains("://res.local/") {
        return S_OK; // 응답 안 함 → 원래 주소에서 받는다
    }
    let (ct, body) = if uri.ends_with(".svg") {
        ("image/svg+xml", r##"<svg xmlns="http://www.w3.org/2000/svg" width="120" height="120"><circle cx="60" cy="60" r="50" fill="#e53935"/></svg>"##.to_string())
    } else {
        ("text/html; charset=utf-8", format!(
            "<!doctype html><meta charset=utf-8><body style='font:22px sans-serif;background:#fff8e1;margin:24px'>\
             <h2>앱이 만든 응답</h2><p>요청: {uri}</p><p>location: <b id=l></b></p><img src='dot.svg'>\
             <script>document.getElementById('l').textContent=location.href</script>"
        ))
    };
    let Some(env) = state(|s| s.env.clone()) else { return S_OK };
    let stream = SHCreateMemStream(body.as_ptr(), body.len() as u32);
    let headers = wide(&format!("Content-Type: {ct}"));
    let reason = wide("OK");
    let mut resp = std::ptr::null_mut();
    com_call!(env.as_ptr(), ICoreWebView2Environment, CreateWebResourceResponse, stream, 200, reason.as_ptr(), headers.as_ptr(), &mut resp);
    drop(ComPtr::from_owned(stream));
    if let Some(resp) = ComPtr::from_owned(resp) {
        com_call!(args, ICoreWebView2WebResourceRequestedEventArgs, put_Response, resp.as_ptr());
    }
    S_OK
}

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
    let hwnd = state(|s| {
        s.env = ComPtr::from_borrowed(env);
        s.hwnd
    });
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
    let h = Obj::new(ProcFailed);
    com_call!(wv.as_ptr(), ICoreWebView2, add_ProcessFailed, h, &mut tok);
    drop(ComPtr::from_owned(h));

    // 시험 모드: 다운로드
    if std::env::var("WV_SAMPLE_DOWNLOAD").is_ok() {
        if let Some(wv4) = wv.query(&ICoreWebView2_4::IID) {
            let h = Obj::new(DownloadHandler);
            com_call!(wv4.as_ptr(), ICoreWebView2_4, add_DownloadStarting, h, &mut tok);
            drop(ComPtr::from_owned(h));
        }
    }

    // 시험 모드: JS 대화 상자를 앱이 처리
    if std::env::var("WV_SAMPLE_DIALOG").as_deref() == Ok("app") {
        let mut s = std::ptr::null_mut();
        com_call!(wv.as_ptr(), ICoreWebView2, get_Settings, &mut s);
        if let Some(s) = ComPtr::from_owned(s) {
            com_call!(s.as_ptr(), ICoreWebView2Settings, put_AreDefaultScriptDialogsEnabled, 0);
        }
        let h = Obj::new(DialogHandler);
        com_call!(wv.as_ptr(), ICoreWebView2, add_ScriptDialogOpening, h, &mut tok);
        drop(ComPtr::from_owned(h));
    }

    // 시험 모드: UA 바꾸기 (교보처럼 Settings.UserAgent)
    if let Ok(ua) = std::env::var("WV_SAMPLE_UA") {
        let mut s = std::ptr::null_mut();
        com_call!(wv.as_ptr(), ICoreWebView2, get_Settings, &mut s);
        if let Some(s) = ComPtr::from_owned(s) {
            if let Some(s2) = s.query(&ICoreWebView2Settings2::IID) {
                let u = wide(&ua);
                let r = com_call!(s2.as_ptr(), ICoreWebView2Settings2, put_UserAgent, u.as_ptr());
                say!("put_UserAgent({ua}) → {r:#x}");
            }
        }
    }

    // 시험 모드: 가상 호스트 폴더 / 리소스 가로채기
    if let Ok(folder) = std::env::var("WV_SAMPLE_VHOST") {
        if let Some(wv3) = wv.query(&ICoreWebView2_3::IID) {
            let (h, f) = (wide("app.local"), wide(&folder));
            let r = com_call!(wv3.as_ptr(), ICoreWebView2_3, SetVirtualHostNameToFolderMapping, h.as_ptr(), f.as_ptr(), COREWEBVIEW2_HOST_RESOURCE_ACCESS_KIND_ALLOW);
            say!("SetVirtualHostNameToFolderMapping(app.local → {folder}) → {r:#x}");
        }
    }
    if let Ok(pat) = std::env::var("WV_SAMPLE_FILTER") {
        // "1" 이면 res.local 만, 아니면 그 값을 필터로 (예: "*" — 응답은 res.local 만 하고 나머지는 원래대로)
        let f = wide(if pat == "1" { "*://res.local/*" } else { &pat });
        com_call!(wv.as_ptr(), ICoreWebView2, AddWebResourceRequestedFilter, f.as_ptr(), COREWEBVIEW2_WEB_RESOURCE_CONTEXT_ALL);
        let h = Obj::new(ResHandler);
        com_call!(wv.as_ptr(), ICoreWebView2, add_WebResourceRequested, h, &mut tok);
        drop(ComPtr::from_owned(h));
    }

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

        let folder = (args[2] != "-").then(|| wide(&args[2]));
        let udf = wide(&format!("{}\\wv-sample-data", std::env::temp_dir().display()));
        state(|s| s.create = Some((create, folder, udf)));
        create_env();

        let mut msg: MSG = std::mem::zeroed();
        while GetMessageW(&mut msg, std::ptr::null_mut(), 0, 0) > 0 {
            TranslateMessage(&msg);
            DispatchMessageW(&msg);
        }
        say!("끝");
    }
}
