//! 기본 JS 대화 상자 (AreDefaultScriptDialogsEnabled 가 켜졌을 때, WebView2 기본값).
//! alert·confirm·beforeunload 는 MessageBox, prompt 는 입력칸 있는 대화 상자(메모리 템플릿).
//! 제목은 Chromium 처럼 "<호스트> 내용:".

use windows_sys::Win32::Foundation::*;
use windows_sys::Win32::UI::Input::KeyboardAndMouse::SetFocus;
use windows_sys::Win32::UI::WindowsAndMessaging::*;
use wv_com::strings::{from_wide, wide};
use wv_com::wv2::*;

/// 대화 상자를 띄우고 (확인했는가, prompt 의 입력) 를 돌려준다. 끝날 때까지 이 스레드의 메시지 루프가 돈다
pub fn show(owner: HWND, kind: COREWEBVIEW2_SCRIPT_DIALOG_KIND, uri: &str, message: &str, default_text: &str) -> (bool, String) {
    let title = format!("{} 내용:", origin_label(uri));
    unsafe {
        match kind {
            COREWEBVIEW2_SCRIPT_DIALOG_KIND_ALERT => {
                MessageBoxW(owner, wide(message).as_ptr(), wide(&title).as_ptr(), MB_OK);
                (true, String::new())
            }
            COREWEBVIEW2_SCRIPT_DIALOG_KIND_CONFIRM => {
                let r = MessageBoxW(owner, wide(message).as_ptr(), wide(&title).as_ptr(), MB_OKCANCEL);
                (r == IDOK, String::new())
            }
            COREWEBVIEW2_SCRIPT_DIALOG_KIND_BEFOREUNLOAD => {
                let r = MessageBoxW(
                    owner,
                    wide("변경사항이 저장되지 않을 수 있습니다.").as_ptr(),
                    wide("사이트에서 나가시겠습니까?").as_ptr(),
                    MB_OKCANCEL | MB_ICONWARNING,
                );
                (r == IDOK, String::new())
            }
            _ => prompt(owner, &title, message, default_text),
        }
    }
}

/// "https://a.b.c/x" → "a.b.c". 호스트가 없으면 "이 페이지"
pub fn origin_label(uri: &str) -> String {
    let host = uri.split_once("://").map(|(_, r)| r.split(['/', '?', '#']).next().unwrap_or("")).unwrap_or("");
    let host = host.rsplit('@').next().unwrap_or("");
    if host.is_empty() {
        "이 페이지".into()
    } else {
        host.to_string()
    }
}

const ID_EDIT: u16 = 100;
// Win32_UI_Controls 기능을 켜지 않으려고 직접 둔다
const SS_LEFT: u32 = 0;
const SS_NOPREFIX: u32 = 0x80;
const EM_SETSEL: u32 = 0xB1;

struct PromptState {
    default: Vec<u16>,
    result: Option<String>,
}

/// DLGTEMPLATE 을 메모리에 만든다 (WORD 배열, 항목은 DWORD 정렬)
struct Template(Vec<u16>);

impl Template {
    fn u16(&mut self, v: u16) {
        self.0.push(v);
    }
    fn u32(&mut self, v: u32) {
        self.0.push(v as u16);
        self.0.push((v >> 16) as u16);
    }
    fn str(&mut self, s: &str) {
        self.0.extend(s.encode_utf16());
        self.0.push(0);
    }
    fn align(&mut self) {
        if self.0.len() % 2 != 0 {
            self.0.push(0);
        }
    }
    #[allow(clippy::too_many_arguments)]
    fn item(&mut self, style: u32, x: i16, y: i16, cx: i16, cy: i16, id: u16, class: u16, text: &str) {
        self.align();
        self.u32(style | WS_CHILD | WS_VISIBLE);
        self.u32(0);
        for v in [x, y, cx, cy] {
            self.u16(v as u16);
        }
        self.u16(id);
        self.u16(0xFFFF);
        self.u16(class);
        self.str(text);
        self.u16(0);
    }
}

unsafe fn prompt(owner: HWND, title: &str, message: &str, default_text: &str) -> (bool, String) {
    // 대략적인 줄 수 (대화 상자 단위로 폭 246 ≈ 한 줄 45자)
    let lines: usize = message.lines().map(|l| l.chars().count() / 45 + 1).sum::<usize>().clamp(1, 20);
    let msg_h = (lines * 9) as i16;
    let edit_y = 7 + msg_h + 4;
    let btn_y = edit_y + 20;
    let mut t = Template(Vec::new());
    t.u32((DS_MODALFRAME | DS_CENTER | DS_SETFONT) as u32 | WS_POPUP | WS_CAPTION | WS_SYSMENU);
    t.u32(0);
    t.u16(4);
    for v in [0i16, 0, 260, btn_y + 14 + 7] {
        t.u16(v as u16);
    }
    t.u16(0); // 메뉴
    t.u16(0); // 클래스
    t.str(title);
    t.u16(9);
    t.str("Segoe UI");
    t.item(SS_LEFT | SS_NOPREFIX, 7, 7, 246, msg_h, 0xFFFF, 0x0082, message);
    t.item(ES_AUTOHSCROLL as u32 | WS_BORDER | WS_TABSTOP, 7, edit_y, 246, 14, ID_EDIT, 0x0081, "");
    t.item(BS_DEFPUSHBUTTON as u32 | WS_TABSTOP, 148, btn_y, 50, 14, IDOK as u16, 0x0080, "확인");
    t.item(BS_PUSHBUTTON as u32 | WS_TABSTOP, 203, btn_y, 50, 14, IDCANCEL as u16, 0x0080, "취소");
    let mut st = PromptState { default: wide(default_text), result: None };
    let r = DialogBoxIndirectParamW(
        std::ptr::null_mut(),
        t.0.as_ptr() as *const DLGTEMPLATE,
        owner,
        Some(prompt_proc),
        &mut st as *mut PromptState as LPARAM,
    );
    match (r, st.result) {
        (1, Some(s)) => (true, s),
        _ => (false, String::new()),
    }
}

/// DWLP_USER (DWLP_MSGRESULT 다음 LRESULT, DLGPROC 다음)
const DWLP_USER: i32 = (2 * std::mem::size_of::<isize>()) as i32;

unsafe extern "system" fn prompt_proc(hwnd: HWND, msg: u32, wp: WPARAM, lp: LPARAM) -> isize {
    match msg {
        WM_INITDIALOG => {
            SetWindowLongPtrW(hwnd, DWLP_USER, lp as _);
            let st = &*(lp as *const PromptState);
            SetDlgItemTextW(hwnd, ID_EDIT as i32, st.default.as_ptr());
            SendDlgItemMessageW(hwnd, ID_EDIT as i32, EM_SETSEL, 0, -1);
            let edit = GetDlgItem(hwnd, ID_EDIT as i32);
            // 한 줄 입력칸은 Ctrl+A 를 처리하지 않는다 (Chromium 의 prompt 는 된다) → 하위 클래스로 전체 선택
            let old = SetWindowLongPtrW(edit, GWLP_WNDPROC, edit_proc as *const () as usize as _);
            SetPropW(edit, wide("wm-old-proc").as_ptr(), old as usize as HANDLE);
            SetFocus(edit);
            0 // 초점을 직접 정함
        }
        WM_COMMAND => {
            let id = (wp & 0xFFFF) as i32;
            let st = GetWindowLongPtrW(hwnd, DWLP_USER) as *mut PromptState;
            if id == IDOK && !st.is_null() {
                let edit = GetDlgItem(hwnd, ID_EDIT as i32);
                let n = GetWindowTextLengthW(edit).max(0) as usize;
                let mut buf = vec![0u16; n + 1];
                let got = GetWindowTextW(edit, buf.as_mut_ptr(), buf.len() as i32).max(0) as usize;
                buf.truncate(got);
                buf.push(0);
                (*st).result = Some(from_wide(buf.as_ptr()));
                EndDialog(hwnd, 1);
                1
            } else if id == IDCANCEL {
                EndDialog(hwnd, 0);
                1
            } else {
                0
            }
        }
        _ => 0,
    }
}


/// prompt 입력칸: Ctrl+A = 전체 선택 (그 WM_CHAR(0x01)는 삼켜 삑 소리를 막는다)
unsafe extern "system" fn edit_proc(hwnd: HWND, msg: u32, wp: WPARAM, lp: LPARAM) -> LRESULT {
    let ctrl = windows_sys::Win32::UI::Input::KeyboardAndMouse::GetKeyState(0x11 /* VK_CONTROL */) < 0;
    match msg {
        WM_KEYDOWN if ctrl && wp == b'A' as WPARAM => {
            SendMessageW(hwnd, EM_SETSEL, 0, -1);
            return 0;
        }
        WM_CHAR if wp == 0x01 => return 0,
        _ => {}
    }
    let old = GetPropW(hwnd, wide("wm-old-proc").as_ptr()) as usize;
    if msg == WM_NCDESTROY {
        RemovePropW(hwnd, wide("wm-old-proc").as_ptr());
    }
    if old == 0 {
        return DefWindowProcW(hwnd, msg, wp, lp);
    }
    CallWindowProcW(Some(std::mem::transmute::<usize, OrigProc>(old)), hwnd, msg, wp, lp)
}


type OrigProc = unsafe extern "system" fn(HWND, u32, WPARAM, LPARAM) -> LRESULT;
#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn labels() {
        assert_eq!(origin_label("https://www.example.com/a?b"), "www.example.com");
        assert_eq!(origin_label("http://u:p@h:8080/x"), "h:8080");
        assert_eq!(origin_label("about:blank"), "이 페이지");
        assert_eq!(origin_label("file:///C:/a.html"), "이 페이지");
    }
}
