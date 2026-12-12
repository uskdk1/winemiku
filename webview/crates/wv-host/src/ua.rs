//! 앱이 정한 User-Agent (ICoreWebView2Settings2::put_UserAgent).
//!
//! WebKit 은 HTTP 형식에 안 맞는 UA 를 거부한다 (`webkit_settings_set_user_agent` 의 `isValidUserAgentHeaderValue`).
//! Chromium 은 아무 문자열이나 받으므로 앱이 그런 UA 를 쓰기도 한다 (교보: "...Safari/537.36; Android" 로 모바일 화면을 받음).
//! 그럴 때는 WebKit 설정은 기본 UA 로 두고
//!   - 웹 확장("wm-ua" 페이지 메시지)이 모든 요청의 User-Agent 머리글을 바꾸고
//!   - 문서 시작 스크립트가 navigator.userAgent / appVersion 을 맞춘다.

use crate::ffi::*;
use crate::with;
use wv_proto::{conv, ViewId};

extern "C" {
    fn webkit_web_view_send_message_to_page(wv: Ptr, msg: Ptr, c: Ptr, cb: Ptr, data: Ptr);
    fn webkit_user_message_new(name: *const std::ffi::c_char, params: Ptr) -> Ptr;
}

/// 뷰의 UA 를 정한다. 빈 문자열이면 기본값
pub unsafe fn set(view: ViewId, ua: &str) {
    let Some((wv, ucm, default)) = with(|h| h.views.get(&view).map(|v| (v.wv, v.ucm, h.user_agent.clone()))).flatten() else { return };
    let ua = if ua.is_empty() { default.clone() } else { ua.to_string() };
    let settings = webkit_web_view_get_settings(wv);
    let over = if conv::is_valid_user_agent(&ua) {
        let s = c(&ua);
        webkit_settings_set_user_agent(settings, s.as_ptr());
        None
    } else {
        log!("뷰 {view:#x}: WebKit 이 받지 않는 UA 형식 → 요청 머리글·navigator 로 직접 적용: {ua}");
        let s = c(&default);
        webkit_settings_set_user_agent(settings, s.as_ptr());
        Some(ua)
    };
    let old = with(|h| {
        h.views.get_mut(&view).map(|v| {
            v.ua_override = over.clone();
            std::mem::replace(&mut v.ua_script, std::ptr::null_mut())
        })
    })
    .flatten()
    .unwrap_or(std::ptr::null_mut());
    if !old.is_null() {
        webkit_user_content_manager_remove_script(ucm, old);
        webkit_user_script_unref(old);
    }
    if let Some(ua) = &over {
        let js = c(&navigator_js(ua));
        let us = webkit_user_script_new(
            js.as_ptr(),
            WEBKIT_USER_CONTENT_INJECT_ALL_FRAMES,
            WEBKIT_USER_SCRIPT_INJECT_AT_DOCUMENT_START,
            std::ptr::null(),
            std::ptr::null(),
        );
        webkit_user_content_manager_add_script(ucm, us);
        with(|h| h.views.get_mut(&view).map(|v| v.ua_script = us));
    }
    push(wv, over.as_deref().unwrap_or(""));
    set_init_data(over.as_deref());
}

/// 웹 확장에 바꿀 UA 를 알린다 (빈 문자열 = 안 바꿈). 바뀔 때와 로드 시작 때마다 (새 웹 프로세스도 받게)
pub unsafe fn push(wv: Ptr, ua: &str) {
    let s = c(ua);
    let msg = webkit_user_message_new(c"wm-ua".as_ptr(), g_variant_new_string(s.as_ptr()));
    webkit_web_view_send_message_to_page(wv, msg, std::ptr::null_mut(), std::ptr::null_mut(), std::ptr::null_mut());
}

/// navigator.userAgent / appVersion 을 바꾸는 문서 시작 스크립트 (워커 안의 navigator 는 못 바꾼다)
fn navigator_js(ua: &str) -> String {
    let j = conv::json_string(ua);
    format!(
        r#"(() => {{
  const ua = {j}, av = ua.replace(/^Mozilla\//, "");
  const def = (p, k, v) => {{ try {{ Object.defineProperty(p, k, {{ get: () => v, configurable: true }}); }} catch (e) {{}} }};
  def(Navigator.prototype, "userAgent", ua);
  def(Navigator.prototype, "appVersion", av);
}})();"#
    )
}

/// 웹 프로세스 확장 초기화 데이터: Client Hints 머리글 줄 + (있으면) `wm-ua: <UA>` 줄.
/// 이후 새로 뜨는 웹 프로세스가 받는다. 사이트가 바뀌어 새 웹 프로세스로 옮길 때 "wm-ua" 페이지 메시지는
/// 문서 요청보다 늦게 닿을 수 있어서, 마지막으로 정한 UA 를 여기에도 넣는다 (교보는 문서 요청의 UA 로 화면을 고른다)
pub unsafe fn set_init_data(ua: Option<&str>) {
    let mut lines: String = wv_proto::identity::client_hint_headers().iter().map(|(n, v)| format!("{n}: {v}\n")).collect();
    if let Some(ua) = ua {
        lines.push_str(&format!("{}: {ua}\n", wv_proto::identity::INIT_UA_KEY));
    }
    let s = c(&lines);
    webkit_web_context_set_web_process_extensions_initialization_user_data(webkit_web_context_get_default(), g_variant_new_string(s.as_ptr()));
}
