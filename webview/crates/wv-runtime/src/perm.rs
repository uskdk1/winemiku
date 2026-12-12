//! 권한 요청: 종류마다 PermissionRequested 를 내고 (지연 지원), 앱이 정하지 않으면(State DEFAULT)
//! Edge 처럼 허용/차단을 묻는다. 기본 대화 상자의 답은 이 프로세스가 끝날 때까지 (사이트, 종류)별로 기억한다.
//! 카메라+마이크처럼 여럿이면 차례로 묻고, 하나라도 거부면 거부.

use crate::args::Deferral;
use crate::host::HostConn;
use std::cell::{Cell, RefCell};
use std::collections::HashMap;
use std::rc::Rc;
use windows_sys::Win32::Foundation::HWND;
use windows_sys::Win32::UI::WindowsAndMessaging::*;
use wv_com::strings::wide;
use wv_com::wv2::*;
use wv_com::*;
use wv_proto::ToHost;

thread_local! {
    /// (사이트, 종류) → 기본 대화 상자에서 고른 답
    static REMEMBERED: RefCell<HashMap<(String, COREWEBVIEW2_PERMISSION_KIND), bool>> = RefCell::new(HashMap::new());
}

pub struct PermArgs {
    uri: String,
    kind: COREWEBVIEW2_PERMISSION_KIND,
    state: Cell<COREWEBVIEW2_PERMISSION_STATE>,
    handled: Cell<BOOL>,
    saves: Cell<BOOL>,
    deferral: RefCell<Option<ComPtr>>,
}

com_class!(PermArgs, ICoreWebView2PermissionRequestedEventArgs3, |vt| {
    str_getter!(vt, ICoreWebView2PermissionRequestedEventArgs3, PermArgs, get_Uri, |me| me.uri.clone());
    getter!(vt, ICoreWebView2PermissionRequestedEventArgs3, PermArgs, get_PermissionKind: COREWEBVIEW2_PERMISSION_KIND, |me| me.kind);
    getter!(vt, ICoreWebView2PermissionRequestedEventArgs3, PermArgs, get_IsUserInitiated: BOOL, |_me| 1);
    prop!(vt, ICoreWebView2PermissionRequestedEventArgs3, PermArgs, get_State, put_State, state: COREWEBVIEW2_PERMISSION_STATE);
    set!(vt, ICoreWebView2PermissionRequestedEventArgs3, GetDeferral, perm_get_deferral);
    prop!(vt, ICoreWebView2PermissionRequestedEventArgs3, PermArgs, get_Handled, put_Handled, handled: BOOL);
    prop!(vt, ICoreWebView2PermissionRequestedEventArgs3, PermArgs, get_SavesInProfile, put_SavesInProfile, saves: BOOL);
});

unsafe extern "system" fn perm_get_deferral(this: *mut c_void, out: *mut *mut c_void) -> HRESULT {
    let me = &Obj::<PermArgs>::from_this(this).inner;
    let mut d = me.deferral.borrow_mut();
    if d.is_none() {
        *d = ComPtr::from_owned(Obj::new(Deferral { on_complete: Default::default() }));
    }
    wv_com::strings::out_val(out, d.as_ref().unwrap().clone().into_raw())
}

fn kind_name(k: COREWEBVIEW2_PERMISSION_KIND) -> &'static str {
    match k {
        COREWEBVIEW2_PERMISSION_KIND_MICROPHONE => "마이크 사용",
        COREWEBVIEW2_PERMISSION_KIND_CAMERA => "카메라 사용",
        COREWEBVIEW2_PERMISSION_KIND_GEOLOCATION => "위치 정보 사용",
        COREWEBVIEW2_PERMISSION_KIND_NOTIFICATIONS => "알림 표시",
        _ => "기타 권한",
    }
}

/// 요청 하나 (종류 여럿일 수 있음)
pub struct Request {
    /// PermissionRequested 를 낸다 (인자 객체를 받는다. WebView 를 붙잡고 있다)
    pub fire: Box<dyn Fn(*mut c_void)>,
    pub owner: HWND,
    pub conn: Rc<HostConn>,
    pub req: u64,
    pub uri: String,
    pub kinds: Vec<COREWEBVIEW2_PERMISSION_KIND>,
}

/// 종류를 차례로 묻는다
pub fn ask(r: Rc<Request>, idx: usize) {
    let Some(&kind) = r.kinds.get(idx) else {
        r.conn.send(ToHost::PermissionReply { req: r.req, allow: true });
        return;
    };
    let args = unsafe {
        ComPtr::from_owned(Obj::new(PermArgs {
            uri: r.uri.clone(),
            kind,
            state: Cell::new(COREWEBVIEW2_PERMISSION_STATE_DEFAULT),
            handled: Cell::new(0),
            saves: Cell::new(1),
            deferral: RefCell::new(None),
        }))
        .unwrap()
    };
    (r.fire)(args.as_ptr());
    let r2 = r.clone();
    let finish = move |args: &ComPtr| {
        let a = unsafe { &Obj::<PermArgs>::from_this(args.as_ptr()).inner };
        let allow = match a.state.get() {
            COREWEBVIEW2_PERMISSION_STATE_ALLOW => true,
            COREWEBVIEW2_PERMISSION_STATE_DENY => false,
            _ => default_ui(r2.owner, &r2.uri, kind),
        };
        wvlog!("권한 {} {} → {}", kind_name(kind), r2.uri, if allow { "허용" } else { "거부" });
        if allow {
            ask(r2.clone(), idx + 1);
        } else {
            r2.conn.send(ToHost::PermissionReply { req: r2.req, allow: false });
        }
    };
    let deferral = unsafe { Obj::<PermArgs>::from_this(args.as_ptr()) }.inner.deferral.borrow().clone();
    match deferral {
        Some(d) => {
            let a2 = args.clone();
            let slot = &unsafe { Obj::<Deferral>::from_this(d.as_ptr()) }.inner.on_complete;
            *slot.borrow_mut() = Some(Box::new(move || finish(&a2)));
        }
        None => finish(&args),
    }
}

/// Edge 의 권한 묻기 대신: 예/아니요 (사이트·종류별로 기억)
fn default_ui(owner: HWND, uri: &str, kind: COREWEBVIEW2_PERMISSION_KIND) -> bool {
    let site = crate::jsdialog::origin_label(uri);
    if let Some(v) = REMEMBERED.with(|m| m.borrow().get(&(site.clone(), kind)).copied()) {
        return v;
    }
    let text = format!("{site}에서 다음 권한을 요청합니다:\n\n    {}\n\n허용하시겠습니까?", kind_name(kind));
    let r = unsafe { MessageBoxW(owner, wide(&text).as_ptr(), wide("권한 요청").as_ptr(), MB_YESNO | MB_ICONQUESTION) };
    let allow = r == IDYES;
    REMEMBERED.with(|m| m.borrow_mut().insert((site, kind), allow));
    allow
}
