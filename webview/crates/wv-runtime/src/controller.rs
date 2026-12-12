//! ICoreWebView2Controller (최신 4 까지 한 vtable). 앱 창 안의 자식 창(웹 콘텐츠 자리)을 관리한다.

use crate::{ui, webview};
use std::cell::{Cell, RefCell};
use windows_sys::Win32::UI::Input::KeyboardAndMouse::SetFocus;
use windows_sys::Win32::UI::WindowsAndMessaging::*;
use wv_com::strings::out_val;
use wv_com::wv2::*;
use wv_com::*;

pub struct Controller {
    pub webview: RefCell<Option<ComPtr>>,
    pub content: HWND,
    parent: Cell<HWND>,
    is_visible: Cell<BOOL>,
    bounds: Cell<RECT>,
    zoom: Cell<f64>,
    bg: Cell<COREWEBVIEW2_COLOR>,
    raster_scale: Cell<f64>,
    detect_scale: Cell<BOOL>,
    bounds_mode: Cell<COREWEBVIEW2_BOUNDS_MODE>,
    allow_drop: Cell<BOOL>,
    closed: Cell<bool>,
    pub events: Events,
}

impl Drop for Controller {
    fn drop(&mut self) {
        if let Some(wv) = self.webview.borrow().as_ref() {
            webview::WebView::set_input_hook(wv.as_ptr(), None);
        }
    }
}

impl EventSource for Controller {
    fn events(&self) -> &Events {
        &self.events
    }
}

impl Controller {
    /// `existing`: 호스트가 이미 만든 엔진 뷰(새 창)를 쓸 때
    pub fn create(env: ComPtr, parent: HWND, existing: Option<wv_proto::ViewId>) -> Result<ComPtr, HRESULT> {
        let content = ui::content_window(parent);
        if content.is_null() {
            wvlog!("콘텐츠 창 생성 실패 (parent={parent:?})");
            return Err(E_FAIL);
        }
        let wv = webview::WebView::create(env, content, existing);
        let wv_ptr = wv.as_ptr();
        let ctl = Controller {
            webview: RefCell::new(Some(wv)),
            content,
            parent: Cell::new(parent),
            is_visible: Cell::new(1),
            bounds: Cell::new(RECT::default()),
            zoom: Cell::new(1.0),
            bg: Cell::new(COREWEBVIEW2_COLOR { A: 255, R: 255, G: 255, B: 255 }),
            raster_scale: Cell::new(1.0),
            detect_scale: Cell::new(1),
            bounds_mode: Cell::new(COREWEBVIEW2_BOUNDS_MODE_USE_RAW_PIXELS),
            allow_drop: Cell::new(1),
            closed: Cell::new(false),
            events: Default::default(),
        };
        unsafe { ShowWindow(content, SW_SHOW) };
        let r = unsafe { ComPtr::from_owned(Obj::new(ctl)).unwrap() };
        // 단축키: AcceleratorKeyPressed·브라우저 동작 (컨트롤러가 없어지면 뗀다: Close, Drop)
        let ctl_ptr = r.as_ptr() as usize;
        webview::WebView::set_input_hook(wv_ptr, Some(Box::new(move |i| unsafe { crate::accel::handle(ctl_ptr as *mut c_void, i) })));
        Ok(r)
    }

    fn apply_bounds(&self) {
        let b = self.bounds.get();
        if let Some(wv) = self.webview.borrow().as_ref() {
            webview::WebView::resize(wv.as_ptr(), b.right - b.left, b.bottom - b.top);
        }
        unsafe {
            SetWindowPos(
                self.content,
                std::ptr::null_mut(),
                b.left,
                b.top,
                b.right - b.left,
                b.bottom - b.top,
                SWP_NOZORDER | SWP_NOACTIVATE,
            );
        }
    }
}

fn me<'a>(this: *mut c_void) -> &'a Controller {
    unsafe { &Obj::<Controller>::from_this(this).inner }
}

com_class!(Controller, ICoreWebView2Controller4, |vt| {
    ICoreWebView2Controller4::fill_events::<Controller>(vt);
    getter!(vt, ICoreWebView2Controller4, Controller, get_IsVisible: BOOL, |me| me.is_visible.get());
    set!(vt, ICoreWebView2Controller4, put_IsVisible, put_is_visible);
    getter!(vt, ICoreWebView2Controller4, Controller, get_Bounds: RECT, |me| me.bounds.get());
    set!(vt, ICoreWebView2Controller4, put_Bounds, put_bounds);
    getter!(vt, ICoreWebView2Controller4, Controller, get_ZoomFactor: f64, |me| me.zoom.get());
    set!(vt, ICoreWebView2Controller4, put_ZoomFactor, put_zoom);
    set!(vt, ICoreWebView2Controller4, SetBoundsAndZoomFactor, set_bounds_and_zoom);
    set!(vt, ICoreWebView2Controller4, MoveFocus, move_focus);
    getter!(vt, ICoreWebView2Controller4, Controller, get_ParentWindow: HWND, |me| me.parent.get());
    set!(vt, ICoreWebView2Controller4, put_ParentWindow, put_parent);
    set!(vt, ICoreWebView2Controller4, NotifyParentWindowPositionChanged, notify_parent_moved);
    set!(vt, ICoreWebView2Controller4, Close, close);
    set!(vt, ICoreWebView2Controller4, get_CoreWebView2, get_webview);
    prop!(vt, ICoreWebView2Controller4, Controller, get_DefaultBackgroundColor, put_DefaultBackgroundColor, bg: COREWEBVIEW2_COLOR);
    prop!(vt, ICoreWebView2Controller4, Controller, get_RasterizationScale, put_RasterizationScale, raster_scale: f64);
    prop!(vt, ICoreWebView2Controller4, Controller, get_ShouldDetectMonitorScaleChanges, put_ShouldDetectMonitorScaleChanges, detect_scale: BOOL);
    prop!(vt, ICoreWebView2Controller4, Controller, get_BoundsMode, put_BoundsMode, bounds_mode: COREWEBVIEW2_BOUNDS_MODE);
    prop!(vt, ICoreWebView2Controller4, Controller, get_AllowExternalDrop, put_AllowExternalDrop, allow_drop: BOOL);
});

unsafe extern "system" fn put_is_visible(this: *mut c_void, v: BOOL) -> HRESULT {
    let c = me(this);
    c.is_visible.set(v);
    if let Some(wv) = c.webview.borrow().as_ref() {
        webview::WebView::set_visible(wv.as_ptr(), v != 0);
    }
    ShowWindow(c.content, if v != 0 { SW_SHOWNA } else { SW_HIDE });
    S_OK
}

unsafe extern "system" fn put_bounds(this: *mut c_void, b: RECT) -> HRESULT {
    wvlog!("Controller::put_Bounds({},{} {}x{})", b.left, b.top, b.right - b.left, b.bottom - b.top);
    let c = me(this);
    c.bounds.set(b);
    c.apply_bounds();
    S_OK
}

unsafe extern "system" fn put_zoom(this: *mut c_void, z: f64) -> HRESULT {
    wvlog!("Controller::put_ZoomFactor({z})");
    let c = me(this);
    if c.zoom.get() != z {
        c.zoom.set(z);
        if let Some(wv) = c.webview.borrow().as_ref() {
            webview::WebView::set_zoom(wv.as_ptr(), z);
        }
        fire!(c.events, "ZoomFactorChanged", ICoreWebView2ZoomFactorChangedEventHandler, this, std::ptr::null_mut());
    }
    S_OK
}

unsafe extern "system" fn set_bounds_and_zoom(this: *mut c_void, b: RECT, z: f64) -> HRESULT {
    put_bounds(this, b);
    put_zoom(this, z)
}

unsafe extern "system" fn move_focus(this: *mut c_void, reason: COREWEBVIEW2_MOVE_FOCUS_REASON) -> HRESULT {
    let c = me(this);
    wvlog!("MoveFocus({reason})");
    SetFocus(c.content);
    S_OK
}

unsafe extern "system" fn put_parent(this: *mut c_void, parent: HWND) -> HRESULT {
    let c = me(this);
    c.parent.set(parent);
    SetParent(c.content, parent);
    c.apply_bounds();
    S_OK
}

unsafe extern "system" fn notify_parent_moved(_this: *mut c_void) -> HRESULT {
    S_OK
}

unsafe extern "system" fn close(this: *mut c_void) -> HRESULT {
    let c = me(this);
    if !c.closed.replace(true) {
        wvlog!("Controller::Close");
        if let Some(wv) = c.webview.borrow().as_ref() {
            webview::WebView::set_input_hook(wv.as_ptr(), None);
        }
        DestroyWindow(c.content);
        if let Some(wv) = c.webview.borrow_mut().take() {
            webview::WebView::closed(wv.as_ptr());
        }
    }
    S_OK
}

unsafe extern "system" fn get_webview(this: *mut c_void, out: *mut *mut c_void) -> HRESULT {
    match me(this).webview.borrow().as_ref() {
        Some(wv) => out_val(out, wv.clone().into_raw()),
        None => {
            if !out.is_null() {
                *out = std::ptr::null_mut();
            }
            E_UNEXPECTED
        }
    }
}
