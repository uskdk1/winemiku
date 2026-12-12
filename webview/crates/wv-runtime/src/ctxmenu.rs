//! 기본 오른쪽 클릭 메뉴 (AreDefaultContextMenusEnabled 가 켜졌을 때, WebView2 기본값). Edge 와 비슷한 항목·한글 이름.
//! 앱이 메뉴를 바꾸는 ContextMenuRequested 는 아직 없다.

use windows_sys::Win32::Foundation::*;
use windows_sys::Win32::UI::WindowsAndMessaging::*;
use wv_com::strings::wide;

// WEBKIT_HIT_TEST_RESULT_CONTEXT_*
const LINK: u32 = 1 << 2;
const IMAGE: u32 = 1 << 3;
const EDITABLE: u32 = 1 << 5;
const SELECTION: u32 = 1 << 7;

/// 고른 일
pub enum Choice {
    /// 엔진 명령 (back, forward, reload, cut, copy, paste, selectall)
    Engine(&'static str),
    /// 클립보드에 넣을 글 (링크·이미지 주소)
    CopyText(String),
}

/// 메뉴를 커서 위치에 띄워 고른 것을 돌려준다 (취소면 None)
pub fn show(owner: HWND, context: u32, link: &str, image: &str, can_back: bool, can_forward: bool) -> Option<Choice> {
    let mut items: Vec<Option<(&str, Choice, bool)>> = Vec::new(); // None = 구분선
    let sep = |items: &mut Vec<Option<(&str, Choice, bool)>>| {
        if items.last().is_some_and(|i| i.is_some()) {
            items.push(None);
        }
    };
    if context & LINK != 0 && !link.is_empty() {
        items.push(Some(("링크 복사", Choice::CopyText(link.to_string()), true)));
    }
    if context & IMAGE != 0 && !image.is_empty() {
        items.push(Some(("이미지 주소 복사", Choice::CopyText(image.to_string()), true)));
    }
    if context & EDITABLE != 0 {
        sep(&mut items);
        items.push(Some(("잘라내기\tCtrl+X", Choice::Engine("cut"), true)));
        items.push(Some(("복사\tCtrl+C", Choice::Engine("copy"), true)));
        items.push(Some(("붙여넣기\tCtrl+V", Choice::Engine("paste"), true)));
        sep(&mut items);
        items.push(Some(("모두 선택\tCtrl+A", Choice::Engine("selectall"), true)));
    } else if context & SELECTION != 0 {
        sep(&mut items);
        items.push(Some(("복사\tCtrl+C", Choice::Engine("copy"), true)));
    } else if context & (LINK | IMAGE) == 0 {
        items.push(Some(("뒤로\tAlt+←", Choice::Engine("back"), can_back)));
        items.push(Some(("앞으로\tAlt+→", Choice::Engine("forward"), can_forward)));
        items.push(Some(("새로 고침\tCtrl+R", Choice::Engine("reload"), true)));
        items.push(None);
        items.push(Some(("모두 선택\tCtrl+A", Choice::Engine("selectall"), true)));
    }
    while items.last().is_some_and(|i| i.is_none()) {
        items.pop();
    }
    if items.is_empty() {
        return None;
    }
    unsafe {
        let menu = CreatePopupMenu();
        for (i, it) in items.iter().enumerate() {
            match it {
                None => {
                    AppendMenuW(menu, MF_SEPARATOR, 0, std::ptr::null());
                }
                Some((label, _, enabled)) => {
                    let flags = MF_STRING | if *enabled { MF_ENABLED } else { MF_GRAYED };
                    AppendMenuW(menu, flags, i + 1, wide(label).as_ptr());
                }
            }
        }
        let mut pt = POINT { x: 0, y: 0 };
        GetCursorPos(&mut pt);
        let id = TrackPopupMenuEx(menu, TPM_RETURNCMD | TPM_RIGHTBUTTON | TPM_NONOTIFY, pt.x, pt.y, owner, std::ptr::null());
        DestroyMenu(menu);
        if id <= 0 {
            return None;
        }
        items.into_iter().nth(id as usize - 1).flatten().map(|(_, c, _)| c)
    }
}
