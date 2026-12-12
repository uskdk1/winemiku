//! ICoreWebView2Environment (최신 15 까지 한 vtable).

use crate::{controller, ui, BROWSER_VERSION};
use std::cell::RefCell;
use windows_sys::Win32::System::Com::CoTaskMemFree;
use wv_com::strings::from_wide;
use wv_com::wv2::*;
use wv_com::*;

/// 앱이 넘긴 ICoreWebView2EnvironmentOptions 에서 읽은 값
#[derive(Debug, Default, Clone)]
pub struct Options {
    pub additional_browser_arguments: String,
    pub language: String,
    pub target_compatible_browser_version: String,
}

impl Options {
    pub unsafe fn read(p: *mut c_void) -> Options {
        let mut o = Options::default();
        let Some(unk) = ComPtr::from_borrowed(p) else { return o };
        let Some(opt) = unk.query(&ICoreWebView2EnvironmentOptions::IID) else {
            wvlog!("환경 옵션이 ICoreWebView2EnvironmentOptions 가 아님");
            return o;
        };
        let get = |r: HRESULT, s: LPWSTR| -> String {
            let v = if r >= 0 { from_wide(s) } else { String::new() };
            if !s.is_null() {
                CoTaskMemFree(s as _);
            }
            v
        };
        let mut s: LPWSTR = std::ptr::null_mut();
        let r = com_call!(opt.as_ptr(), ICoreWebView2EnvironmentOptions, get_AdditionalBrowserArguments, &mut s);
        o.additional_browser_arguments = get(r, s);
        let mut s: LPWSTR = std::ptr::null_mut();
        let r = com_call!(opt.as_ptr(), ICoreWebView2EnvironmentOptions, get_Language, &mut s);
        o.language = get(r, s);
        let mut s: LPWSTR = std::ptr::null_mut();
        let r = com_call!(opt.as_ptr(), ICoreWebView2EnvironmentOptions, get_TargetCompatibleBrowserVersion, &mut s);
        o.target_compatible_browser_version = get(r, s);
        o
    }
}

pub struct Environment {
    pub user_data_folder: RefCell<String>,
    pub options: Options,
    /// 엔진 호스트 연결 (없으면 엔진 없이 흉내만)
    pub conn: Option<std::rc::Rc<crate::host::HostConn>>,
    events: Events,
}

impl EventSource for Environment {
    fn events(&self) -> &Events {
        &self.events
    }
}

impl Environment {
    /// 참조 하나를 가진 새 환경
    pub fn create(user_data_folder: String, options: Options, conn: Option<crate::host::HostConn>) -> ComPtr {
        let p = Obj::new(Environment {
            user_data_folder: RefCell::new(user_data_folder),
            options,
            conn: conn.map(std::rc::Rc::new),
            events: Default::default(),
        });
        if let Some(c) = &unsafe { Obj::<Environment>::from_this(p) }.inner.conn {
            ENVS.with(|e| e.borrow_mut().insert(c.id, p as usize));
        }
        unsafe { ComPtr::from_owned(p).unwrap() }
    }
}

thread_local! {
    /// 호스트 연결 번호 → 환경 COM 포인터 (참조 없음, 환경이 없어질 때 지운다). 호스트가 죽으면 BrowserProcessExited 를 낸다
    static ENVS: std::cell::RefCell<std::collections::HashMap<u32, usize>> = Default::default();
}

impl Drop for Environment {
    fn drop(&mut self) {
        if let Some(c) = &self.conn {
            ENVS.with(|e| e.borrow_mut().remove(&c.id));
        }
    }
}

/// 호스트(우리의 "브라우저 프로세스")가 끝남
pub fn browser_exited(conn: u32, failed: bool, pid: u32) {
    let Some(p) = ENVS.with(|e| e.borrow().get(&conn).copied()) else { return };
    let env = unsafe { ComPtr::from_borrowed(p as *mut c_void).unwrap() };
    let a = unsafe { ComPtr::from_owned(Obj::new(crate::args::BrowserExited { failed, pid })).unwrap() };
    let me = unsafe { &Obj::<Environment>::from_this(env.as_ptr()).inner };
    fire!(me.events, "BrowserProcessExited", ICoreWebView2BrowserProcessExitedEventHandler, env.as_ptr(), a.as_ptr());
}

com_class!(Environment, ICoreWebView2Environment15, |vt| {
    ICoreWebView2Environment15::fill_events::<Environment>(vt);
    set!(vt, ICoreWebView2Environment15, CreateCoreWebView2Controller, create_controller);
    set!(vt, ICoreWebView2Environment15, CreateCoreWebView2ControllerWithOptions, create_controller_with_options);
    set!(vt, ICoreWebView2Environment15, CreateWebResourceResponse, create_web_resource_response);
    str_getter!(vt, ICoreWebView2Environment15, Environment, get_BrowserVersionString, |_me| BROWSER_VERSION);
    str_getter!(vt, ICoreWebView2Environment15, Environment, get_UserDataFolder, |me| me.user_data_folder.borrow().clone());
});

unsafe extern "system" fn create_controller(this: *mut c_void, parent: HWND, handler: *mut c_void) -> HRESULT {
    wvlog!("CreateCoreWebView2Controller(parent={parent:?})");
    guard("CreateCoreWebView2Controller", || {
        let Some(handler) = ComPtr::from_borrowed(handler) else { return E_POINTER };
        let env = ComPtr::from_borrowed(this).unwrap();
        ui::post(move || {
            let (hr, ctl) = match controller::Controller::create(env, parent, None) {
                Ok(c) => (S_OK, Some(c)),
                Err(hr) => (hr, None),
            };
            let p = ctl.as_ref().map_or(std::ptr::null_mut(), |c| c.as_ptr());
            let r = com_call!(handler.as_ptr(), ICoreWebView2CreateCoreWebView2ControllerCompletedHandler, Invoke, hr, p);
            wvlog!("컨트롤러 생성 완료 처리기({hr:#x}) → {r:#x}");
        });
        S_OK
    })
}

unsafe extern "system" fn create_controller_with_options(
    this: *mut c_void,
    parent: HWND,
    options: *mut c_void,
    handler: *mut c_void,
) -> HRESULT {
    // 프로필 이름·InPrivate 등은 아직 무시
    wvlog!("CreateCoreWebView2ControllerWithOptions(options={options:?}) → 옵션 무시");
    create_controller(this, parent, handler)
}

unsafe extern "system" fn create_web_resource_response(
    _this: *mut c_void,
    content: *mut c_void,
    status: i32,
    reason: LPCWSTR,
    headers: LPCWSTR,
    out: *mut *mut c_void,
) -> HRESULT {
    wv_com::strings::out_val(out, crate::resource::create_response(content, status, reason, headers))
}
