//! 콘텐츠 창: 호스트가 보낸 프레임을 그리고, 마우스·키보드·포커스를 호스트로 보낸다.
//!
//! `Surface` 는 WebView 가 Box 로 갖고, 콘텐츠 창의 GWLP_USERDATA 에 그 주소를 둔다.
//! 프레임은 호스트가 `/dev/shm` 에 쓴 BGRA 파일을 `Z:\dev\shm\…` 로 매핑해 SetDIBitsToDevice 로 그린다.

use crate::host::{z_path, HostConn};
use std::cell::{Cell, RefCell};
use std::rc::Rc;
use windows_sys::Win32::Foundation::*;
use windows_sys::Win32::Graphics::Gdi::*;
use windows_sys::Win32::Storage::FileSystem::*;
use windows_sys::Win32::System::Memory::*;
use windows_sys::Win32::UI::Input::KeyboardAndMouse::*;
use windows_sys::Win32::UI::WindowsAndMessaging::*;
use wv_com::strings::wide;
use wv_com::wvlog;
use wv_proto::conv;
use wv_proto::{MouseKind, ToHost, ViewId};

// windows-sys 에서 다른 기능 묶음에 있는 상수
const WM_MOUSELEAVE: u32 = 0x02a3;
const MK_LBUTTON: u32 = 0x0001;
const MK_RBUTTON: u32 = 0x0002;
const MK_MBUTTON: u32 = 0x0010;

struct Frame {
    path: String,
    file: HANDLE,
    mapping: HANDLE,
    view: MEMORY_MAPPED_VIEW_ADDRESS,
    width: i32,
    height: i32,
    stride: i32,
}

impl Drop for Frame {
    fn drop(&mut self) {
        unsafe {
            UnmapViewOfFile(self.view);
            CloseHandle(self.mapping);
            CloseHandle(self.file);
        }
    }
}

impl Frame {
    fn open(path: &str, width: i32, height: i32, stride: i32) -> Option<Frame> {
        unsafe {
            let file = CreateFileW(
                wide(&z_path(path)).as_ptr(),
                GENERIC_READ,
                FILE_SHARE_READ | FILE_SHARE_WRITE | FILE_SHARE_DELETE,
                std::ptr::null(),
                OPEN_EXISTING,
                0,
                std::ptr::null_mut(),
            );
            if file == INVALID_HANDLE_VALUE {
                wvlog!("프레임 파일 열기 실패 {path}: {}", GetLastError());
                return None;
            }
            let mapping = CreateFileMappingW(file, std::ptr::null(), PAGE_READONLY, 0, 0, std::ptr::null());
            if mapping.is_null() {
                wvlog!("프레임 매핑 실패 {path}: {}", GetLastError());
                CloseHandle(file);
                return None;
            }
            let view = MapViewOfFile(mapping, FILE_MAP_READ, 0, 0, 0);
            if view.Value.is_null() {
                wvlog!("프레임 MapViewOfFile 실패 {path}: {}", GetLastError());
                CloseHandle(mapping);
                CloseHandle(file);
                return None;
            }
            Some(Frame { path: path.into(), file, mapping, view, width, height, stride })
        }
    }
}

pub struct Surface {
    hwnd: Cell<HWND>,
    pub conn: Option<Rc<HostConn>>,
    pub view: ViewId,
    frame: RefCell<Option<Frame>>,
    cursor: Cell<u16>,
    tracking: Cell<bool>,
}

impl Surface {
    pub fn new(conn: Option<Rc<HostConn>>, view: ViewId) -> Box<Surface> {
        Box::new(Surface {
            hwnd: Cell::new(std::ptr::null_mut()),
            conn,
            view,
            frame: RefCell::new(None),
            cursor: Cell::new(32512),
            tracking: Cell::new(false),
        })
    }

    /// 콘텐츠 창에 붙이기 (Surface 는 Box 안이라 주소가 고정)
    pub fn attach(&self, hwnd: HWND) {
        self.hwnd.set(hwnd);
        unsafe { SetWindowLongPtrW(hwnd, GWLP_USERDATA, self as *const Surface as _) };
    }

    /// 창이 없어짐 (컨트롤러 Close)
    pub fn detach(&self) {
        let h = self.hwnd.replace(std::ptr::null_mut());
        if !h.is_null() {
            unsafe { SetWindowLongPtrW(h, GWLP_USERDATA, 0) };
        }
    }

    fn send(&self, m: ToHost) {
        if let Some(c) = &self.conn {
            c.send(m);
        }
    }

    /// 호스트의 새 프레임: 매핑하고 바로 그린 뒤 FrameDone
    pub fn show_frame(&self, seq: u64, path: &str, width: u32, height: u32, stride: u32) {
        {
            let mut f = self.frame.borrow_mut();
            let same = f.as_ref().is_some_and(|f| f.path == path);
            if !same {
                wvlog!("프레임 {width}x{height} stride={stride} {path}");
                *f = Frame::open(path, width as i32, height as i32, stride as i32);
            } else if let Some(fr) = f.as_mut() {
                fr.width = width as i32;
                fr.height = height as i32;
                fr.stride = stride as i32;
            }
        }
        let h = self.hwnd.get();
        if !h.is_null() {
            unsafe {
                InvalidateRect(h, std::ptr::null(), 0);
                UpdateWindow(h);
            }
        }
        self.send(ToHost::FrameDone { view: self.view, seq });
    }

    pub fn set_cursor(&self, name: &str) {
        self.cursor.set(conv::cursor_to_idc(name));
        // 포인터가 창 위에 있으면 바로 바꾼다
        unsafe {
            let mut p: POINT = std::mem::zeroed();
            GetCursorPos(&mut p);
            if WindowFromPoint(p) == self.hwnd.get() {
                SetCursor(LoadCursorW(std::ptr::null_mut(), self.cursor.get() as usize as *const u16));
            }
        }
    }

    unsafe fn paint(&self, hwnd: HWND) {
        let mut ps: PAINTSTRUCT = std::mem::zeroed();
        let dc = BeginPaint(hwnd, &mut ps);
        let mut rc: RECT = std::mem::zeroed();
        GetClientRect(hwnd, &mut rc);
        let mut drawn = (0, 0);
        if let Some(f) = self.frame.borrow().as_ref() {
            let bmi = BITMAPINFO {
                bmiHeader: BITMAPINFOHEADER {
                    biSize: std::mem::size_of::<BITMAPINFOHEADER>() as u32,
                    biWidth: f.stride / 4,
                    biHeight: -f.height, // 위에서 아래로
                    biPlanes: 1,
                    biBitCount: 32,
                    biCompression: BI_RGB,
                    ..std::mem::zeroed()
                },
                ..std::mem::zeroed()
            };
            SetDIBitsToDevice(
                dc,
                0,
                0,
                f.width as u32,
                f.height as u32,
                0,
                0,
                0,
                f.height as u32,
                f.view.Value,
                &bmi,
                DIB_RGB_COLORS,
            );
            drawn = (f.width, f.height);
        }
        // 프레임 밖은 흰색 (크기 바뀌는 중)
        let white = GetStockObject(WHITE_BRUSH) as HBRUSH;
        if drawn.0 < rc.right {
            let r = RECT { left: drawn.0, top: 0, right: rc.right, bottom: rc.bottom };
            FillRect(dc, &r, white);
        }
        if drawn.1 < rc.bottom {
            let r = RECT { left: 0, top: drawn.1, right: drawn.0.min(rc.right), bottom: rc.bottom };
            FillRect(dc, &r, white);
        }
        EndPaint(hwnd, &ps);
    }
}

fn key_modifiers() -> u32 {
    unsafe {
        let down = |vk: u16| GetKeyState(vk as i32) < 0;
        let mut m = 0;
        if down(VK_CONTROL) {
            m |= 1;
        }
        if down(VK_SHIFT) {
            m |= 2;
        }
        if down(VK_MENU) {
            m |= 4;
        }
        if down(VK_LWIN) || down(VK_RWIN) {
            m |= 8;
        }
        if GetKeyState(VK_CAPITAL as i32) & 1 != 0 {
            m |= 16;
        }
        m
    }
}

fn mouse_modifiers(wp: WPARAM) -> u32 {
    let mut m = key_modifiers();
    let mk = wp as u32;
    if mk & MK_LBUTTON != 0 {
        m |= 1 << 8;
    }
    if mk & MK_MBUTTON != 0 {
        m |= 1 << 9;
    }
    if mk & MK_RBUTTON != 0 {
        m |= 1 << 10;
    }
    m
}

fn xy(lp: LPARAM) -> (f64, f64) {
    ((lp & 0xffff) as i16 as f64, ((lp >> 16) & 0xffff) as i16 as f64)
}

/// 콘텐츠 창 메시지. 처리하면 Some(결과), 아니면 None (기본 처리로)
pub unsafe fn proc(hwnd: HWND, msg: u32, wp: WPARAM, lp: LPARAM) -> Option<LRESULT> {
    let p = GetWindowLongPtrW(hwnd, GWLP_USERDATA) as *const Surface;
    if p.is_null() {
        return None;
    }
    let s = &*p;
    if msg == WM_PAINT {
        if s.conn.is_none() {
            return None; // 엔진 없음: ui.rs 의 안내 그림
        }
        s.paint(hwnd);
        return Some(0);
    }
    if s.conn.is_none() {
        return None;
    }
    let time = GetMessageTime() as u32;
    let view = s.view;
    match msg {
        WM_ERASEBKGND => Some(1),
        WM_SETCURSOR if (lp & 0xffff) as u32 == HTCLIENT => {
            SetCursor(LoadCursorW(std::ptr::null_mut(), s.cursor.get() as usize as *const u16));
            Some(1)
        }
        WM_MOUSEMOVE => {
            if !s.tracking.replace(true) {
                let mut t = TRACKMOUSEEVENT {
                    cbSize: std::mem::size_of::<TRACKMOUSEEVENT>() as u32,
                    dwFlags: TME_LEAVE,
                    hwndTrack: hwnd,
                    dwHoverTime: 0,
                };
                TrackMouseEvent(&mut t);
            }
            let (x, y) = xy(lp);
            s.send(ToHost::Mouse { view, kind: MouseKind::Move, button: 0, x, y, modifiers: mouse_modifiers(wp), time });
            Some(0)
        }
        WM_MOUSELEAVE => {
            s.tracking.set(false);
            s.send(ToHost::Mouse { view, kind: MouseKind::Leave, button: 0, x: -1.0, y: -1.0, modifiers: 0, time });
            Some(0)
        }
        WM_LBUTTONDOWN | WM_MBUTTONDOWN | WM_RBUTTONDOWN | WM_LBUTTONDBLCLK | WM_MBUTTONDBLCLK | WM_RBUTTONDBLCLK => {
            let button = match msg {
                WM_LBUTTONDOWN | WM_LBUTTONDBLCLK => 1,
                WM_MBUTTONDOWN | WM_MBUTTONDBLCLK => 2,
                _ => 3,
            };
            SetFocus(hwnd);
            SetCapture(hwnd);
            let (x, y) = xy(lp);
            s.send(ToHost::Mouse { view, kind: MouseKind::Down, button, x, y, modifiers: mouse_modifiers(wp), time });
            Some(0)
        }
        WM_LBUTTONUP | WM_MBUTTONUP | WM_RBUTTONUP => {
            let button = match msg {
                WM_LBUTTONUP => 1,
                WM_MBUTTONUP => 2,
                _ => 3,
            };
            ReleaseCapture();
            let (x, y) = xy(lp);
            s.send(ToHost::Mouse { view, kind: MouseKind::Up, button, x, y, modifiers: mouse_modifiers(wp), time });
            Some(0)
        }
        WM_MOUSEWHEEL | WM_MOUSEHWHEEL => {
            let delta = ((wp >> 16) & 0xffff) as i16 as f64 / 120.0;
            let mut pt = POINT { x: (lp & 0xffff) as i16 as i32, y: ((lp >> 16) & 0xffff) as i16 as i32 };
            ScreenToClient(hwnd, &mut pt);
            let (dx, dy) = if msg == WM_MOUSEWHEEL { (0.0, -delta) } else { (delta, 0.0) };
            s.send(ToHost::Wheel {
                view,
                x: pt.x as f64,
                y: pt.y as f64,
                dx,
                dy,
                modifiers: mouse_modifiers(wp & 0xffff),
                time,
            });
            Some(0)
        }
        WM_KEYDOWN | WM_KEYUP | WM_SYSKEYDOWN | WM_SYSKEYUP => {
            let down = msg == WM_KEYDOWN || msg == WM_SYSKEYDOWN;
            let vk = wp as u32;
            let scan = ((lp >> 16) & 0xff) as u32;
            let ext = (lp >> 24) & 1 != 0;
            let mut state = [0u8; 256];
            GetKeyboardState(state.as_mut_ptr());
            let mut buf = [0u16; 8];
            let n = ToUnicode(vk, scan, state.as_ptr(), buf.as_mut_ptr(), buf.len() as i32, 0);
            let ch = if n == 1 { char::from_u32(buf[0] as u32) } else { None };
            let keyval = conv::vk_to_keysym(vk, ch);
            let keycode = conv::scancode_to_keycode(scan, ext);
            s.send(ToHost::Key { view, down, keyval, keycode, modifiers: key_modifiers(), time });
            if msg == WM_SYSKEYDOWN || msg == WM_SYSKEYUP {
                None // Alt+F4 등은 기본 처리
            } else {
                Some(0)
            }
        }
        WM_SETFOCUS => {
            s.send(ToHost::Focus { view, focused: true });
            Some(0)
        }
        WM_KILLFOCUS => {
            s.send(ToHost::Focus { view, focused: false });
            Some(0)
        }
        _ => None,
    }
}
