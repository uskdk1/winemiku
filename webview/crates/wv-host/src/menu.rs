//! 오른쪽 클릭 메뉴: WPE 는 메뉴 UI 가 없다. 클릭한 곳의 정보를 DLL 에 넘기면 DLL 이 Windows 메뉴를 띄우고
//! 고른 명령(ContextCommand)을 돌려준다.

use crate::ffi::*;
use crate::{send, view_ptrs};
use std::ffi::c_char;
use wv_proto::{ToClient, ViewId};

extern "C" {
    fn webkit_hit_test_result_get_context(h: Ptr) -> u32;
    fn webkit_hit_test_result_get_link_uri(h: Ptr) -> *const c_char;
    fn webkit_hit_test_result_get_image_uri(h: Ptr) -> *const c_char;
    fn webkit_web_view_execute_editing_command(wv: Ptr, cmd: *const c_char);
}

/// "context-menu" 시그널. TRUE: WebKit 기본 메뉴 없음 (WPE 는 어차피 없다)
pub unsafe extern "C" fn on_context_menu(wv: Ptr, _menu: Ptr, hit: Ptr, data: Ptr) -> gboolean {
    let view = data as usize as ViewId;
    send(ToClient::ContextMenu {
        view,
        context: webkit_hit_test_result_get_context(hit),
        link: cstr(webkit_hit_test_result_get_link_uri(hit)),
        image: cstr(webkit_hit_test_result_get_image_uri(hit)),
        can_back: webkit_web_view_can_go_back(wv) != 0,
        can_forward: webkit_web_view_can_go_forward(wv) != 0,
    });
    1
}

pub unsafe fn command(view: ViewId, cmd: &str) {
    let Some((wv, _)) = view_ptrs(view) else { return };
    match cmd {
        "back" => webkit_web_view_go_back(wv),
        "forward" => webkit_web_view_go_forward(wv),
        "reload" => webkit_web_view_reload(wv),
        "cut" => webkit_web_view_execute_editing_command(wv, c"Cut".as_ptr()),
        "copy" => webkit_web_view_execute_editing_command(wv, c"Copy".as_ptr()),
        "paste" => webkit_web_view_execute_editing_command(wv, c"Paste".as_ptr()),
        "selectall" => webkit_web_view_execute_editing_command(wv, c"SelectAll".as_ptr()),
        _ => log!("모르는 메뉴 명령 {cmd}"),
    }
}
