//! 권한 요청 ("permission-request"). Edge 가 사용자에게 묻는 것(위치·알림·카메라·마이크)은 DLL 에 넘기고
//! (PermissionRequested → 기본 허용/차단 대화 상자), 나머지는 Chromium 기본에 맞춰 여기서 정한다.

use crate::ffi::*;
use crate::{send, with};
use std::collections::HashMap;
use std::ffi::c_char;
use wv_proto::{ToClient, ViewId};

extern "C" {
    fn g_type_name_from_instance(inst: Ptr) -> *const c_char;
    fn webkit_permission_request_allow(r: Ptr);
    fn webkit_permission_request_deny(r: Ptr);
    fn webkit_user_media_permission_is_for_audio_device(r: Ptr) -> gboolean;
    fn webkit_user_media_permission_is_for_video_device(r: Ptr) -> gboolean;
}

// COREWEBVIEW2_PERMISSION_KIND
const MICROPHONE: u32 = 1;
const CAMERA: u32 = 2;
const GEOLOCATION: u32 = 3;
const NOTIFICATIONS: u32 = 4;

#[derive(Default)]
pub struct State {
    pending: HashMap<u64, (Ptr, ViewId)>,
    next: u64,
}

pub unsafe extern "C" fn on_permission(wv: Ptr, request: Ptr, data: Ptr) -> gboolean {
    let view = data as usize as ViewId;
    let ty = cstr(g_type_name_from_instance(request));
    let kinds: Vec<u32> = match ty.as_str() {
        "WebKitGeolocationPermissionRequest" => vec![GEOLOCATION],
        "WebKitNotificationPermissionRequest" => vec![NOTIFICATIONS],
        "WebKitUserMediaPermissionRequest" => {
            let mut k = Vec::new();
            if webkit_user_media_permission_is_for_audio_device(request) != 0 {
                k.push(MICROPHONE);
            }
            if webkit_user_media_permission_is_for_video_device(request) != 0 {
                k.push(CAMERA);
            }
            k
        }
        // Chromium 은 포인터 잠금을 묻지 않는다
        "WebKitPointerLockPermissionRequest" => {
            webkit_permission_request_allow(request);
            return 1;
        }
        _ => Vec::new(),
    };
    if kinds.is_empty() {
        log!("권한 요청 {ty} → 거부");
        webkit_permission_request_deny(request);
        return 1;
    }
    let Some(req) = with(|h| {
        h.perms.next += 1;
        let req = h.perms.next;
        h.perms.pending.insert(req, (g_object_ref(request), view));
        req
    }) else {
        return 0;
    };
    let kinds = kinds.iter().map(|k| k.to_string()).collect::<Vec<_>>().join(",");
    send(ToClient::PermissionRequest { view, req, kinds, uri: cstr(webkit_web_view_get_uri(wv)) });
    1
}

pub unsafe fn reply(req: u64, allow: bool) {
    let Some((r, _)) = with(|h| h.perms.pending.remove(&req)).flatten() else { return };
    if allow {
        webkit_permission_request_allow(r);
    } else {
        webkit_permission_request_deny(r);
    }
    g_object_unref(r);
}

/// 뷰가 닫힘: 남은 요청은 거부
pub unsafe fn drop_view(view: ViewId) {
    let gone: Vec<Ptr> = with(|h| {
        let ids: Vec<u64> = h.perms.pending.iter().filter(|(_, (_, v))| *v == view).map(|(k, _)| *k).collect();
        ids.into_iter().filter_map(|k| h.perms.pending.remove(&k)).map(|(r, _)| r).collect()
    })
    .unwrap_or_default();
    for r in gone {
        webkit_permission_request_deny(r);
        g_object_unref(r);
    }
}
