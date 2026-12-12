//! 콘텐츠 창: 호스트가 보낸 프레임을 그리고, 마우스·키보드·포커스를 호스트로 보낸다.
//!
//! `Surface` 는 WebView 가 Box 로 갖고, 콘텐츠 창의 GWLP_USERDATA 에 그 주소를 둔다.
//! 프레임은 호스트가 `/dev/shm` 에 쓴 BGRA 파일을 `Z:\dev\shm\…` 로 매핑해 SetDIBitsToDevice 로 그린다.

use crate::host::{z_path, HostConn};
use std::cell::{Cell, RefCell};
use std::ffi::c_void;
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

// IME (imm32). 조합은 Wine 의 IME 가 하고, 우리는 조합·확정 문자열만 호스트(WPE 입력기 컨텍스트)로 넘긴다
const WM_IME_STARTCOMPOSITION: u32 = 0x010d;
const WM_IME_ENDCOMPOSITION: u32 = 0x010e;
const WM_IME_COMPOSITION: u32 = 0x010f;
const WM_IME_SETCONTEXT: u32 = 0x0281;
const WM_IME_CHAR: u32 = 0x0286;
const GCS_COMPSTR: u32 = 0x0008;
const GCS_CURSORPOS: u32 = 0x0080;
const GCS_RESULTSTR: u32 = 0x0800;
const ISC_SHOWUICOMPOSITIONWINDOW: isize = 0x8000_0000u32 as isize;
const VK_PROCESSKEY: u32 = 0xe5;
const CFS_POINT: u32 = 0x0002;
const CFS_EXCLUDE: u32 = 0x0080;

#[repr(C)]
struct CompositionForm {
    style: u32,
    pos: POINT,
    area: RECT,
}

#[repr(C)]
struct CandidateForm {
    index: u32,
    style: u32,
    pos: POINT,
    area: RECT,
}

#[link(name = "imm32")]
extern "system" {
    fn ImmGetContext(hwnd: HWND) -> *mut c_void;
    fn ImmReleaseContext(hwnd: HWND, himc: *mut c_void) -> i32;
    fn ImmGetCompositionStringW(himc: *mut c_void, index: u32, buf: *mut c_void, len: u32) -> i32;
    fn ImmSetCompositionWindow(himc: *mut c_void, form: *const CompositionForm) -> i32;
    fn ImmSetCandidateWindow(himc: *mut c_void, form: *const CandidateForm) -> i32;
}

fn char_index(s: &str, u16_off: u32) -> u32 {
    conv::utf16_to_char_index(s, u16_off)
}

/// 조합 문자열 하나 읽기 (GCS_COMPSTR / GCS_RESULTSTR)
unsafe fn ime_string(himc: *mut c_void, index: u32) -> String {
    let bytes = ImmGetCompositionStringW(himc, index, std::ptr::null_mut(), 0);
    if bytes <= 0 {
        return String::new();
    }
    let mut buf = vec![0u16; bytes as usize / 2];
    ImmGetCompositionStringW(himc, index, buf.as_mut_ptr() as *mut c_void, bytes as u32);
    String::from_utf16_lossy(&buf)
}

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

/// 엔진에 넘기기 전에 묻는 입력
pub enum Input {
    /// WM_KEYDOWN·KEYUP·SYSKEYDOWN·SYSKEYUP. is_char = 글자를 만드는 키
    Key { msg: u32, vk: u32, lp: isize, is_char: bool },
    /// 마우스 X 버튼 (1 뒤로, 2 앞으로)
    XButton(u16),
}

pub struct Surface {
    hwnd: Cell<HWND>,
    pub conn: Option<Rc<HostConn>>,
    pub view: Cell<ViewId>,
    frame: RefCell<Option<Frame>>,
    cursor: Cell<u16>,
    tracking: Cell<bool>,
    /// 키·마우스 앞뒤 버튼을 엔진에 넘기기 전에 묻는다 (컨트롤러: AcceleratorKeyPressed, 브라우저 단축키). TRUE = 처리함
    pub on_input: RefCell<Option<Box<dyn Fn(Input) -> bool>>>,
}

impl Surface {
    pub fn new(conn: Option<Rc<HostConn>>, view: ViewId) -> Box<Surface> {
        Box::new(Surface {
            hwnd: Cell::new(std::ptr::null_mut()),
            conn,
            view: Cell::new(view),
            frame: RefCell::new(None),
            cursor: Cell::new(32512),
            tracking: Cell::new(false),
            on_input: RefCell::new(None),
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
        self.send(ToHost::FrameDone { view: self.view.get(), seq });
    }

    /// 입력 중인 곳(뷰 기준) → IME 조합·후보 창 위치
    pub fn set_ime_area(&self, x: i32, y: i32, width: i32, height: i32) {
        let h = self.hwnd.get();
        if h.is_null() {
            return;
        }
        unsafe {
            let himc = ImmGetContext(h);
            if himc.is_null() {
                return;
            }
            let area = RECT { left: x, top: y, right: x + width.max(1), bottom: y + height.max(1) };
            let comp = CompositionForm { style: CFS_POINT, pos: POINT { x, y }, area };
            ImmSetCompositionWindow(himc, &comp);
            // 후보 창은 입력 줄 아래 (입력 줄을 가리지 않게)
            let cand = CandidateForm { index: 0, style: CFS_EXCLUDE, pos: POINT { x, y: y + height }, area };
            ImmSetCandidateWindow(himc, &cand);
            ImmReleaseContext(h, himc);
        }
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
    let view = s.view.get();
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
            // WPE(WebCore)는 Windows 휠과 같은 부호: 양수 = 위로 / 왼쪽으로. 가로 휠(WM_MOUSEHWHEEL)은 양수가 오른쪽이라 뒤집는다
            // Shift+세로 휠 = 가로 스크롤 (Chromium 의 Windows 동작. 위로 = 왼쪽으로)
            let shift = (wp & 0x0004) != 0; // MK_SHIFT
            let (dx, dy) = match (msg == WM_MOUSEWHEEL, shift) {
                (true, false) => (0.0, delta),
                (true, true) => (delta, 0.0),
                (false, _) => (-delta, 0.0),
            };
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
        // IME: 기본 조합 창을 숨긴다 (조합 중 글자는 웹 페이지 안에 그린다)
        WM_IME_SETCONTEXT => Some(DefWindowProcW(hwnd, msg, wp, lp & !ISC_SHOWUICOMPOSITIONWINDOW)),
        WM_IME_STARTCOMPOSITION => Some(0),
        WM_IME_COMPOSITION => {
            let himc = ImmGetContext(hwnd);
            if !himc.is_null() {
                let flags = lp as u32;
                // 한글 IME 는 한 메시지에 "확정 + 새 조합"을 같이 보낸다: 확정을 먼저
                if flags & GCS_RESULTSTR != 0 {
                    let text = ime_string(himc, GCS_RESULTSTR);
                    if !text.is_empty() {
                        s.send(ToHost::ImeCommit { view, text });
                    }
                }
                if flags & GCS_COMPSTR != 0 {
                    let text = ime_string(himc, GCS_COMPSTR);
                    let cursor = if flags & GCS_CURSORPOS != 0 {
                        ImmGetCompositionStringW(himc, GCS_CURSORPOS, std::ptr::null_mut(), 0).max(0) as u32
                    } else {
                        text.encode_utf16().count() as u32
                    };
                    // 커서 위치는 UTF-16 단위 → 글자 단위
                    let cursor = char_index(&text, cursor);
                    s.send(ToHost::ImePreedit { view, text, cursor });
                } else if flags & GCS_RESULTSTR != 0 {
                    s.send(ToHost::ImePreedit { view, text: String::new(), cursor: 0 });
                }
                ImmReleaseContext(hwnd, himc);
            }
            Some(0) // DefWindowProc 로 넘기면 WM_IME_CHAR → WM_CHAR 로 한 번 더 들어간다
        }
        WM_IME_ENDCOMPOSITION => {
            s.send(ToHost::ImePreedit { view, text: String::new(), cursor: 0 });
            Some(0)
        }
        WM_IME_CHAR => Some(0),
        // IME 가 처리한 키는 웹 페이지에 보내지 않는다 (조합 결과는 위에서 따로 온다)
        WM_KEYDOWN | WM_KEYUP if wp as u32 == VK_PROCESSKEY => Some(0),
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
            // 붙여넣기: 엔진은 자기 클립보드에서 붙여넣으므로 Windows 클립보드를 먼저 넘긴다
            let ctrl = GetKeyState(VK_CONTROL as i32) < 0;
            let shift = GetKeyState(VK_SHIFT as i32) < 0;
            if down && ((ctrl && vk == b'V' as u32) || (shift && vk == VK_INSERT as u32)) {
                if let Some(c) = &s.conn {
                    crate::clipboard::sync_to_host(c);
                }
            }
            // 단축키는 앱(AcceleratorKeyPressed)·브라우저 동작이 먼저
            let hook = s.on_input.borrow();
            if hook.as_ref().is_some_and(|f| f(Input::Key { msg, vk, lp, is_char: ch.is_some_and(|c| !c.is_control()) })) {
                return Some(0);
            }
            drop(hook);
            s.send(ToHost::Key { view, down, keyval, keycode, modifiers: key_modifiers(), time });
            if msg == WM_SYSKEYDOWN || msg == WM_SYSKEYUP {
                None // Alt+F4 등은 기본 처리
            } else {
                Some(0)
            }
        }
        // 마우스 뒤로·앞으로 버튼 (TRUE 를 돌려줘야 WM_APPCOMMAND 가 다시 오지 않는다)
        WM_XBUTTONDOWN | WM_XBUTTONDBLCLK => Some(1),
        WM_XBUTTONUP => {
            let b = ((wp >> 16) & 0xffff) as u16;
            if let Some(f) = s.on_input.borrow().as_ref() {
                f(Input::XButton(b));
            }
            Some(1)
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
