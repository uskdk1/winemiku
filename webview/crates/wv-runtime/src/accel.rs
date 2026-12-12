//! 단축키: WebView2 처럼 엔진보다 먼저
//! 1. 단축키(Ctrl·Alt 를 누른 채이거나 글자를 만들지 않는 키)면 컨트롤러의 AcceleratorKeyPressed 를 낸다.
//!    앱이 Handled 면 엔진에 넘기지 않는다.
//! 2. 브라우저 단축키(AreBrowserAcceleratorKeysEnabled, 그 키의 IsBrowserAcceleratorKeyEnabled)면 그 동작을 한다:
//!    Alt+←/→·브라우저 뒤로/앞으로 키 = 뒤로/앞으로, F5·Ctrl+R = 새로 고침.
//! 마우스 뒤로·앞으로 버튼은 늘 뒤로/앞으로.

use crate::surface::Input;
use std::cell::Cell;
use windows_sys::Win32::UI::Input::KeyboardAndMouse::*;
use windows_sys::Win32::UI::WindowsAndMessaging::*;
use wv_com::wv2::*;
use wv_com::*;

pub struct AccelArgs {
    kind: COREWEBVIEW2_KEY_EVENT_KIND,
    vk: u32,
    lp: i32,
    handled: Cell<BOOL>,
    browser: Cell<BOOL>,
}

com_class!(AccelArgs, ICoreWebView2AcceleratorKeyPressedEventArgs2, |vt| {
    getter!(vt, ICoreWebView2AcceleratorKeyPressedEventArgs2, AccelArgs, get_KeyEventKind: COREWEBVIEW2_KEY_EVENT_KIND, |me| me.kind);
    getter!(vt, ICoreWebView2AcceleratorKeyPressedEventArgs2, AccelArgs, get_VirtualKey: u32, |me| me.vk);
    getter!(vt, ICoreWebView2AcceleratorKeyPressedEventArgs2, AccelArgs, get_KeyEventLParam: i32, |me| me.lp);
    getter!(vt, ICoreWebView2AcceleratorKeyPressedEventArgs2, AccelArgs, get_PhysicalKeyStatus: COREWEBVIEW2_PHYSICAL_KEY_STATUS, |me| physical(me.lp, me.kind));
    prop!(vt, ICoreWebView2AcceleratorKeyPressedEventArgs2, AccelArgs, get_Handled, put_Handled, handled: BOOL);
    prop!(vt, ICoreWebView2AcceleratorKeyPressedEventArgs2, AccelArgs, get_IsBrowserAcceleratorKeyEnabled, put_IsBrowserAcceleratorKeyEnabled, browser: BOOL);
});

/// lParam → PhysicalKeyStatus
fn physical(lp: i32, kind: COREWEBVIEW2_KEY_EVENT_KIND) -> COREWEBVIEW2_PHYSICAL_KEY_STATUS {
    let lp = lp as u32;
    COREWEBVIEW2_PHYSICAL_KEY_STATUS {
        RepeatCount: lp & 0xffff,
        ScanCode: (lp >> 16) & 0xff,
        IsExtendedKey: ((lp >> 24) & 1) as BOOL,
        IsMenuKeyDown: ((lp >> 29) & 1) as BOOL,
        WasKeyDown: ((lp >> 30) & 1) as BOOL,
        IsKeyReleased: matches!(kind, COREWEBVIEW2_KEY_EVENT_KIND_KEY_UP | COREWEBVIEW2_KEY_EVENT_KIND_SYSTEM_KEY_UP) as BOOL,
    }
}

fn held(vk: VIRTUAL_KEY) -> bool {
    unsafe { GetKeyState(vk as i32) < 0 }
}

/// Surface 가 엔진에 넘기기 전에 부른다. TRUE = 처리함 (엔진에 넘기지 않음)
pub unsafe fn handle(ctl: *mut c_void, input: Input) -> bool {
    let c = &Obj::<crate::controller::Controller>::from_this(ctl).inner;
    let Some(wv) = c.webview.borrow().clone() else { return false };
    match input {
        Input::XButton(b) => {
            match b {
                1 => com_call!(wv.as_ptr(), ICoreWebView2, GoBack),
                2 => com_call!(wv.as_ptr(), ICoreWebView2, GoForward),
                _ => S_OK,
            };
            true
        }
        Input::Key { msg, vk, lp, is_char } => {
            let (ctrl, alt, shift) = (held(VK_CONTROL), held(VK_MENU), held(VK_SHIFT));
            if !(ctrl || alt || !is_char) {
                return false;
            }
            let kind = match msg {
                WM_KEYDOWN => COREWEBVIEW2_KEY_EVENT_KIND_KEY_DOWN,
                WM_KEYUP => COREWEBVIEW2_KEY_EVENT_KIND_KEY_UP,
                WM_SYSKEYDOWN => COREWEBVIEW2_KEY_EVENT_KIND_SYSTEM_KEY_DOWN,
                _ => COREWEBVIEW2_KEY_EVENT_KIND_SYSTEM_KEY_UP,
            };
            let args = ComPtr::from_owned(Obj::new(AccelArgs { kind, vk, lp: lp as i32, handled: Cell::new(0), browser: Cell::new(1) })).unwrap();
            fire!(c.events, "AcceleratorKeyPressed", ICoreWebView2AcceleratorKeyPressedEventHandler, ctl, args.as_ptr());
            let a = &Obj::<AccelArgs>::from_this(args.as_ptr()).inner;
            if a.handled.get() != 0 {
                return true;
            }
            let down = msg == WM_KEYDOWN || msg == WM_SYSKEYDOWN;
            if !down || a.browser.get() == 0 || !browser_keys_enabled(&wv) {
                return false;
            }
            let action = match (vk as VIRTUAL_KEY, ctrl, alt, shift) {
                (VK_LEFT, false, true, false) | (VK_BROWSER_BACK, _, _, _) => Some("back"),
                (VK_RIGHT, false, true, false) | (VK_BROWSER_FORWARD, _, _, _) => Some("forward"),
                (VK_F5, _, false, _) | (VK_BROWSER_REFRESH, _, _, _) => Some("reload"),
                (k, true, false, _) if k == b'R' as VIRTUAL_KEY => Some("reload"),
                _ => None,
            };
            match action {
                Some("back") => com_call!(wv.as_ptr(), ICoreWebView2, GoBack),
                Some("forward") => com_call!(wv.as_ptr(), ICoreWebView2, GoForward),
                Some(_) => com_call!(wv.as_ptr(), ICoreWebView2, Reload),
                None => return false,
            };
            true
        }
    }
}

unsafe fn browser_keys_enabled(wv: &ComPtr) -> bool {
    let mut s = std::ptr::null_mut();
    com_call!(wv.as_ptr(), ICoreWebView2, get_Settings, &mut s);
    let Some(s) = ComPtr::from_owned(s) else { return true };
    let mut v: BOOL = 1;
    com_call!(s.as_ptr(), ICoreWebView2Settings3, get_AreBrowserAcceleratorKeysEnabled, &mut v);
    v != 0
}
