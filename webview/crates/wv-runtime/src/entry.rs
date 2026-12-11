//! DLL 내보내기. 진짜 EmbeddedBrowserWebView.dll 과 같은 이름을 내보낸다.

use crate::{env, host, settings, ui};

/// UI 스레드에서만 쓰는 값을 다른 스레드를 거쳐 되돌려 보낼 때 (거쳐 가는 동안 건드리지 않는다)
struct UiOnly<T>(T);
unsafe impl<T> Send for UiOnly<T> {}
use wv_com::strings::from_wide;
use wv_com::*;

/// WebView2Loader 가 부르는 환경 생성 진입점.
///
/// 인자 형식은 공개 문서가 없어 알려진 형식(공개 재구현들이 쓰는 것)을 따르고, 처음 실행 때 원값을 기록해 확인한다.
#[no_mangle]
pub unsafe extern "system" fn CreateWebViewEnvironmentWithOptionsInternal(
    check_running_instance: i32,
    runtime_type: i32,
    user_data_folder: LPCWSTR,
    options: *mut c_void,
    handler: *mut c_void,
) -> HRESULT {
    wvlog!(
        "CreateWebViewEnvironmentWithOptionsInternal({check_running_instance:#x}, {runtime_type:#x}, {user_data_folder:?}, {options:?}, {handler:?})"
    );
    pin_self();
    guard("CreateWebViewEnvironmentWithOptionsInternal", || {
        let Some(handler) = ComPtr::from_borrowed(handler) else { return E_POINTER };
        let opts = env::Options::read(options);
        let udf = from_wide(user_data_folder);
        wvlog!("  userDataFolder={udf:?} {opts:?}");
        // 호스트 실행·연결은 시간이 걸리므로 작업 스레드에서, 끝나면 UI 스레드에서 환경을 만들어 알린다
        let ui_hwnd = ui::dispatch_hwnd() as usize;
        let handler = UiOnly(handler);
        std::thread::spawn(move || {
            let conn = host::start(
                &udf,
                settings::DEFAULT_USER_AGENT,
                &opts.language,
                &opts.additional_browser_arguments,
                ui_hwnd as HWND,
            );
            ui::post_to(ui_hwnd as HWND, move || {
                let handler = handler;
                let env = env::Environment::create(udf, opts, conn);
                let hr = com_call!(
                    handler.0.as_ptr(),
                    ICoreWebView2CreateCoreWebView2EnvironmentCompletedHandler,
                    Invoke,
                    S_OK,
                    env.as_ptr()
                );
                wvlog!("환경 생성 완료 처리기 → {hr:#x}");
            });
        });
        S_OK
    })
}

/// 이 DLL 을 프로세스가 끝날 때까지 고정한다.
/// WebView2Loader 는 진입점을 부른 뒤 FreeLibrary 하는데, 우리 창 프로시저·vtable 이 이 DLL 안에 있다.
fn pin_self() {
    use windows_sys::Win32::System::LibraryLoader::*;
    let mut h = std::ptr::null_mut();
    let ok = unsafe {
        GetModuleHandleExW(
            GET_MODULE_HANDLE_EX_FLAG_PIN | GET_MODULE_HANDLE_EX_FLAG_FROM_ADDRESS,
            pin_self as *const () as *const u16,
            &mut h,
        )
    };
    if ok == 0 {
        wvlog!("DLL 고정 실패");
    }
}

#[no_mangle]
pub unsafe extern "system" fn CreateSharedWebViewEnvironmentInternal(
    a: usize,
    b: usize,
    c: usize,
    d: usize,
    e: usize,
) -> HRESULT {
    wvlog!("미구현 CreateSharedWebViewEnvironmentInternal({a:#x}, {b:#x}, {c:#x}, {d:#x}, {e:#x})");
    E_NOTIMPL
}

#[no_mangle]
pub extern "system" fn DllCanUnloadNow() -> HRESULT {
    S_FALSE
}

#[no_mangle]
pub extern "system" fn GetHandleVerifier() -> *mut c_void {
    std::ptr::null_mut()
}
