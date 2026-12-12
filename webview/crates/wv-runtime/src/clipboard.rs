//! Windows 클립보드 ⇄ 엔진 클립보드 (텍스트).
//!
//! - 페이지가 복사하면 호스트가 ToClient::ClipboardText 를 보낸다 → [`write_text`] 로 Windows 클립보드에.
//! - 붙여넣기 키(Ctrl+V, Shift+Insert)를 엔진에 넘기기 직전에 [`sync_to_host`] 가 Windows 클립보드가 바뀌었으면
//!   텍스트를 호스트에 보낸다 (엔진은 자기 클립보드에서 붙여넣는다).
//!
//! 줄바꿈: Windows 는 CRLF, 웹은 LF.

use crate::host::HostConn;
use std::cell::RefCell;
use std::collections::HashMap;
use windows_sys::Win32::Foundation::*;
use windows_sys::Win32::System::DataExchange::*;
use windows_sys::Win32::System::Memory::*;
use windows_sys::Win32::System::Ole::CF_UNICODETEXT;
use wv_com::wvlog;
use wv_proto::ToHost;

thread_local! {
    /// 연결별로 마지막에 보낸 클립보드 순번 (같은 내용을 다시 보내지 않게)
    static SENT: RefCell<HashMap<u32, u32>> = RefCell::new(HashMap::new());
}

/// 클립보드의 텍스트 (CRLF → LF). 없으면 None
pub fn read_text() -> Option<String> {
    unsafe {
        if OpenClipboard(std::ptr::null_mut()) == 0 {
            return None;
        }
        let h = GetClipboardData(CF_UNICODETEXT as u32);
        let text = if h.is_null() {
            None
        } else {
            let p = GlobalLock(h as HGLOBAL) as *const u16;
            let t = if p.is_null() {
                None
            } else {
                let max = GlobalSize(h as HGLOBAL) / 2;
                let mut n = 0;
                while n < max && *p.add(n) != 0 {
                    n += 1;
                }
                Some(String::from_utf16_lossy(std::slice::from_raw_parts(p, n)).replace("\r\n", "\n"))
            };
            GlobalUnlock(h as HGLOBAL);
            t
        };
        CloseClipboard();
        text
    }
}

/// 텍스트를 클립보드에 (LF → CRLF). `owner` 는 이 스레드의 창 (NULL 이면 SetClipboardData 가 실패한다)
pub fn write_text(owner: HWND, text: &str) -> bool {
    let wide: Vec<u16> = text.replace("\r\n", "\n").replace('\n', "\r\n").encode_utf16().chain(std::iter::once(0)).collect();
    unsafe {
        if OpenClipboard(owner) == 0 {
            return false;
        }
        EmptyClipboard();
        let h = GlobalAlloc(GMEM_MOVEABLE, wide.len() * 2);
        let mut ok = false;
        if !h.is_null() {
            let p = GlobalLock(h) as *mut u16;
            if !p.is_null() {
                std::ptr::copy_nonoverlapping(wide.as_ptr(), p, wide.len());
                GlobalUnlock(h);
                ok = !SetClipboardData(CF_UNICODETEXT as u32, h as HANDLE).is_null();
            }
            if !ok {
                GlobalFree(h);
            }
        }
        CloseClipboard();
        ok
    }
}

/// 붙여넣기 직전: Windows 클립보드가 이 연결에 마지막으로 보낸 뒤 바뀌었으면 텍스트를 보낸다
pub fn sync_to_host(conn: &HostConn) {
    let seq = unsafe { GetClipboardSequenceNumber() };
    let same = SENT.with(|s| s.borrow().get(&conn.id) == Some(&seq));
    if same {
        return;
    }
    if let Some(text) = read_text() {
        conn.send(ToHost::ClipboardText { text });
    }
    SENT.with(|s| s.borrow_mut().insert(conn.id, seq));
}

/// 페이지가 복사함
pub fn copied(conn_id: u32, text: &str) {
    if write_text(crate::ui::dispatch_hwnd(), text) {
        // 방금 넣은 것은 엔진이 이미 갖고 있다
        let seq = unsafe { GetClipboardSequenceNumber() };
        SENT.with(|s| s.borrow_mut().insert(conn_id, seq));
    } else {
        wvlog!("클립보드에 넣지 못함");
    }
}
