//! 쓰는 GLib/GObject/WebKit/WPE C 함수만 손으로 선언한다. 객체는 모두 불투명 포인터.
#![allow(non_camel_case_types, dead_code)]

use std::ffi::{c_char, c_int, c_uint, c_ulong, c_void};

pub type gboolean = c_int;
pub type Ptr = *mut c_void;

#[repr(C)]
pub struct GError {
    pub domain: u32,
    pub code: c_int,
    pub message: *mut c_char,
}

// WPEEventType
pub const WPE_EVENT_POINTER_DOWN: c_int = 1;
pub const WPE_EVENT_POINTER_UP: c_int = 2;
pub const WPE_EVENT_POINTER_MOVE: c_int = 3;
pub const WPE_EVENT_POINTER_LEAVE: c_int = 5;
pub const WPE_EVENT_KEYBOARD_KEY_DOWN: c_int = 7;
pub const WPE_EVENT_KEYBOARD_KEY_UP: c_int = 8;
// WPEInputSource
pub const WPE_INPUT_SOURCE_MOUSE: c_int = 0;
pub const WPE_INPUT_SOURCE_KEYBOARD: c_int = 2;
// WebKitLoadEvent
pub const WEBKIT_LOAD_STARTED: c_int = 0;
pub const WEBKIT_LOAD_COMMITTED: c_int = 2;
pub const WEBKIT_LOAD_FINISHED: c_int = 3;
// WebKitPolicyDecisionType
pub const WEBKIT_POLICY_DECISION_TYPE_NAVIGATION_ACTION: c_int = 0;
pub const WEBKIT_POLICY_DECISION_TYPE_NEW_WINDOW_ACTION: c_int = 1;
// WebKitUserContentInjectedFrames / WebKitUserScriptInjectionTime
pub const WEBKIT_USER_CONTENT_INJECT_ALL_FRAMES: c_int = 0;
pub const WEBKIT_USER_SCRIPT_INJECT_AT_DOCUMENT_START: c_int = 0;

pub type AsyncReady = unsafe extern "C" fn(source: Ptr, res: Ptr, data: Ptr);

extern "C" {
    pub fn g_quark_to_string(q: u32) -> *const c_char;
    // GLib
    pub fn g_main_loop_new(ctx: Ptr, running: gboolean) -> Ptr;
    pub fn g_main_loop_run(l: Ptr);
    pub fn g_main_loop_quit(l: Ptr);
    pub fn g_main_context_invoke(ctx: Ptr, f: unsafe extern "C" fn(Ptr) -> gboolean, data: Ptr);
    pub fn g_free(p: Ptr);
    pub fn g_error_free(e: *mut GError);

    // GObject
    pub fn g_object_new(t: usize, first: *const c_char, ...) -> Ptr;
    pub fn g_object_ref(o: Ptr) -> Ptr;
    pub fn g_object_unref(o: Ptr);
    pub fn g_signal_connect_data(
        inst: Ptr,
        sig: *const c_char,
        cb: *const c_void,
        data: Ptr,
        destroy: *const c_void,
        flags: c_int,
    ) -> c_ulong;

    // JavaScriptCore
    pub fn jsc_value_to_json(v: Ptr, indent: c_uint) -> *mut c_char;
    pub fn jsc_value_to_string(v: Ptr) -> *mut c_char;
    pub fn jsc_value_is_undefined(v: Ptr) -> gboolean;

    // WebKit
    pub fn webkit_web_view_get_type() -> usize;
    pub fn webkit_network_session_new(data: *const c_char, cache: *const c_char) -> Ptr;
    pub fn webkit_settings_new() -> Ptr;
    pub fn webkit_settings_set_user_agent(s: Ptr, ua: *const c_char);
    pub fn webkit_settings_set_enable_javascript(s: Ptr, on: gboolean);
    pub fn webkit_user_content_manager_new() -> Ptr;
    pub fn webkit_user_content_manager_add_script(m: Ptr, s: Ptr);
    pub fn webkit_user_content_manager_remove_script(m: Ptr, s: Ptr);
    pub fn webkit_user_content_manager_register_script_message_handler(
        m: Ptr,
        name: *const c_char,
        world: *const c_char,
    ) -> gboolean;
    pub fn webkit_user_script_new(
        src: *const c_char,
        frames: c_int,
        time: c_int,
        allow: *const *const c_char,
        block: *const *const c_char,
    ) -> Ptr;
    pub fn webkit_user_script_unref(s: Ptr);
    pub fn webkit_web_view_get_wpe_view(wv: Ptr) -> Ptr;
    pub fn webkit_web_view_load_uri(wv: Ptr, uri: *const c_char);
    pub fn webkit_web_view_load_html(wv: Ptr, html: *const c_char, base: *const c_char);
    pub fn webkit_web_view_reload(wv: Ptr);
    pub fn webkit_web_view_stop_loading(wv: Ptr);
    pub fn webkit_web_view_go_back(wv: Ptr);
    pub fn webkit_web_view_go_forward(wv: Ptr);
    pub fn webkit_web_view_can_go_back(wv: Ptr) -> gboolean;
    pub fn webkit_web_view_can_go_forward(wv: Ptr) -> gboolean;
    pub fn webkit_web_view_is_loading(wv: Ptr) -> gboolean;
    pub fn webkit_web_view_get_title(wv: Ptr) -> *const c_char;
    pub fn webkit_web_view_get_uri(wv: Ptr) -> *const c_char;
    pub fn webkit_web_view_get_settings(wv: Ptr) -> Ptr;
    pub fn webkit_web_view_set_zoom_level(wv: Ptr, z: f64);
    pub fn webkit_web_view_evaluate_javascript(
        wv: Ptr,
        script: *const c_char,
        len: isize,
        world: *const c_char,
        source_uri: *const c_char,
        cancellable: Ptr,
        cb: Option<AsyncReady>,
        data: Ptr,
    );
    pub fn webkit_web_view_evaluate_javascript_finish(wv: Ptr, res: Ptr, err: *mut *mut GError) -> Ptr;
    pub fn webkit_policy_decision_use(d: Ptr);
    pub fn webkit_policy_decision_ignore(d: Ptr);
    pub fn webkit_navigation_policy_decision_get_navigation_action(d: Ptr) -> Ptr;
    pub fn webkit_navigation_action_get_request(a: Ptr) -> Ptr;
    pub fn webkit_navigation_action_is_user_gesture(a: Ptr) -> gboolean;
    pub fn webkit_navigation_action_is_redirect(a: Ptr) -> gboolean;
    pub fn webkit_uri_request_get_uri(r: Ptr) -> *const c_char;

    // WPE Platform
    pub fn wpe_display_headless_new() -> Ptr;
    pub fn wpe_display_connect(d: Ptr, err: *mut *mut GError) -> gboolean;
    pub fn wpe_view_get_toplevel(v: Ptr) -> Ptr;
    pub fn wpe_toplevel_resize(t: Ptr, w: c_int, h: c_int) -> gboolean;
    pub fn wpe_view_set_visible(v: Ptr, visible: gboolean);
    pub fn wpe_view_focus_in(v: Ptr);
    pub fn wpe_view_focus_out(v: Ptr);
    pub fn wpe_view_event(v: Ptr, e: Ptr);
    pub fn wpe_event_unref(e: Ptr);
    pub fn wpe_view_compute_press_count(v: Ptr, x: f64, y: f64, button: c_uint, time: u32) -> c_uint;
    pub fn wpe_event_pointer_button_new(
        ty: c_int,
        v: Ptr,
        src: c_int,
        time: u32,
        mods: c_uint,
        button: c_uint,
        x: f64,
        y: f64,
        press_count: c_uint,
    ) -> Ptr;
    pub fn wpe_event_pointer_move_new(
        ty: c_int,
        v: Ptr,
        src: c_int,
        time: u32,
        mods: c_uint,
        x: f64,
        y: f64,
        dx: f64,
        dy: f64,
    ) -> Ptr;
    pub fn wpe_event_scroll_new(
        v: Ptr,
        src: c_int,
        time: u32,
        mods: c_uint,
        dx: f64,
        dy: f64,
        precise: gboolean,
        is_stop: gboolean,
        x: f64,
        y: f64,
    ) -> Ptr;
    pub fn wpe_event_keyboard_new(ty: c_int, v: Ptr, src: c_int, time: u32, mods: c_uint, keycode: c_uint, keyval: c_uint) -> Ptr;

    // glue.c
    pub fn wm_glue_install();
}

/// C 문자열 → String (널은 빈 문자열)
pub unsafe fn cstr(p: *const c_char) -> String {
    if p.is_null() {
        String::new()
    } else {
        std::ffi::CStr::from_ptr(p).to_string_lossy().into_owned()
    }
}

/// g_free 해야 하는 C 문자열 → String
pub unsafe fn cstr_free(p: *mut c_char) -> String {
    let s = cstr(p);
    if !p.is_null() {
        g_free(p as Ptr);
    }
    s
}

/// Rust 문자열 → C 문자열 (내부 NUL 은 버린다)
pub fn c(s: &str) -> std::ffi::CString {
    std::ffi::CString::new(s.replace('\0', "")).unwrap()
}

/// 시그널 연결
pub unsafe fn connect(inst: Ptr, sig: &std::ffi::CStr, cb: *const c_void, data: Ptr) {
    g_signal_connect_data(inst, sig.as_ptr(), cb, data, std::ptr::null(), 0);
}

// 웹 프로세스 확장 설정
extern "C" {
    pub fn webkit_web_context_get_default() -> Ptr;
    pub fn webkit_web_context_set_web_process_extensions_directory(ctx: Ptr, dir: *const c_char);
    pub fn webkit_web_context_set_web_process_extensions_initialization_user_data(ctx: Ptr, data: Ptr);
    pub fn g_variant_new_string(s: *const c_char) -> Ptr;
}

// 사용자 스킴 (호스트 객체 동기 호출)
pub type SchemeCallback = unsafe extern "C" fn(req: Ptr, data: Ptr);
extern "C" {
    pub fn webkit_web_context_register_uri_scheme(ctx: Ptr, scheme: *const c_char, cb: SchemeCallback, data: Ptr, destroy: Ptr);
    pub fn webkit_web_context_get_security_manager(ctx: Ptr) -> Ptr;
    pub fn webkit_security_manager_register_uri_scheme_as_cors_enabled(sm: Ptr, scheme: *const c_char);
    pub fn webkit_security_manager_register_uri_scheme_as_secure(sm: Ptr, scheme: *const c_char);
    pub fn webkit_uri_scheme_request_get_web_view(req: Ptr) -> Ptr;
    pub fn webkit_uri_scheme_request_get_http_body(req: Ptr) -> Ptr;
    pub fn webkit_uri_scheme_request_finish_with_response(req: Ptr, resp: Ptr);
    pub fn webkit_uri_scheme_response_new(stream: Ptr, len: i64) -> Ptr;
    pub fn webkit_uri_scheme_response_set_content_type(resp: Ptr, ct: *const c_char);
    pub fn webkit_uri_scheme_response_set_http_headers(resp: Ptr, headers: Ptr);
    pub fn soup_message_headers_new(ty: c_int) -> Ptr;
    pub fn soup_message_headers_append(h: Ptr, name: *const c_char, value: *const c_char);
    pub fn g_input_stream_read_all(s: Ptr, buf: *mut u8, count: usize, read: *mut usize, c: Ptr, err: *mut *mut GError) -> gboolean;
    pub fn g_bytes_new(data: *const u8, len: usize) -> Ptr;
    pub fn g_bytes_unref(b: Ptr);
    pub fn g_memory_input_stream_new_from_bytes(b: Ptr) -> Ptr;
}

// glue.c 입력기 컨텍스트
extern "C" {
    pub fn wm_im_set_preedit(view: Ptr, text: *const c_char, cursor: c_uint);
    pub fn wm_im_commit(view: Ptr, text: *const c_char);
    pub fn wm_clipboard_set_text(display: Ptr, text: *const c_char);
}

// WebKitNavigationType
pub const WEBKIT_NAVIGATION_TYPE_OTHER: c_int = 5;
extern "C" {
    pub fn webkit_navigation_action_get_navigation_type(a: Ptr) -> c_int;
}
