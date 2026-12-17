//! 다른 Wayland 앱에서 Wine 창으로 끌어 놓기 (`wl_data_device` 드래그 앤 드롭).
//!
//! C(`wayland_data_device.c`)는 Wayland 이벤트 수집, 파이프 읽기, DOS 경로 변환, Win32
//! 드롭 호출(`NtUserDragDropCall`)을 한다. 여기서는 `text/uri-list` 해석과 Win32
//! `DROPEFFECT_*` ↔ Wayland dnd action 변환, `wl_data_offer.finish` 를 보내도 되는지를 정한다.

use std::ffi::{c_char, CStr};

use wine_ffi::ffi_guard;

pub const DROPEFFECT_NONE: u32 = 0;
pub const DROPEFFECT_COPY: u32 = 1;
pub const DROPEFFECT_MOVE: u32 = 2;
pub const DROPEFFECT_LINK: u32 = 4;

/// `wl_data_device_manager.dnd_action`
pub const WL_DND_ACTION_NONE: u32 = 0;
pub const WL_DND_ACTION_COPY: u32 = 1;
pub const WL_DND_ACTION_MOVE: u32 = 2;
pub const WL_DND_ACTION_ASK: u32 = 4;

/// `%XX` 를 푼다. 뒤에 16진수 두 자리가 없는 `%` 는 그대로 둔다. 풀린 값에 NUL 이 있으면
/// C 문자열 경로가 잘리므로 버린다.
fn percent_decode(s: &[u8]) -> Option<Vec<u8>> {
    let hex = |c: u8| (c as char).to_digit(16).map(|d| d as u8);
    let mut out = Vec::with_capacity(s.len());
    let mut i = 0;
    while i < s.len() {
        if s[i] == b'%' && i + 2 < s.len() {
            if let (Some(h), Some(l)) = (hex(s[i + 1]), hex(s[i + 2])) {
                out.push(h << 4 | l);
                i += 3;
                continue;
            }
        }
        out.push(s[i]);
        i += 1;
    }
    if out.contains(&0) {
        None
    } else {
        Some(out)
    }
}

fn is_local_host(host: &[u8], hostname: &[u8]) -> bool {
    host.is_empty() || host.eq_ignore_ascii_case(b"localhost") || (!hostname.is_empty() && host.eq_ignore_ascii_case(hostname))
}

/// `file:` URI 하나를 이 컴퓨터의 Unix 경로로. 다른 스킴, 다른 호스트, 상대 경로는 `None`.
/// 받는 꼴: `file:///p`, `file://localhost/p`, `file://<이 호스트>/p`, `file:/p`.
pub fn uri_to_path(uri: &[u8], hostname: &[u8]) -> Option<Vec<u8>> {
    if uri.len() < 5 || !uri[..5].eq_ignore_ascii_case(b"file:") {
        return None;
    }
    let rest = &uri[5..];
    let path = if let Some(after) = rest.strip_prefix(b"//") {
        let slash = after.iter().position(|&c| c == b'/')?;
        let host = percent_decode(&after[..slash])?;
        if !is_local_host(&host, hostname) {
            return None;
        }
        &after[slash..]
    } else {
        rest
    };
    if path.first() != Some(&b'/') {
        return None;
    }
    percent_decode(path)
}

/// `text/uri-list` (RFC 2483) 에서 이 컴퓨터의 파일 경로만 순서대로 뽑는다. 줄 끝 CR,
/// 빈 줄, `#` 주석 줄은 건너뛴다. 끝에 NUL 을 붙여 보내는 앱이 있어 그것도 무시한다.
pub fn uri_list_paths(data: &[u8], hostname: &[u8]) -> Vec<Vec<u8>> {
    let end = data.iter().rposition(|&c| c != 0).map_or(0, |p| p + 1);
    data[..end]
        .split(|&c| c == b'\n')
        .map(|line| line.strip_suffix(b"\r").unwrap_or(line))
        .map(|line| line.trim_ascii())
        .filter(|line| !line.is_empty() && line[0] != b'#')
        .filter_map(|line| uri_to_path(line, hostname))
        .collect()
}

/// 소스가 허락한 Wayland action 으로 Win32 대상에게 허락할 효과. 한 가지만 준다.
/// 복사를 먼저 고른다: 이동을 주면 대상이 이동을 고를 수 있고, 그러면 소스(파일 관리자)가
/// 원본을 지운다. action 을 아직 모르거나 v3 미만이면 명세대로 복사로 본다.
pub fn allowed_effects(source_actions: u32) -> u32 {
    if source_actions == WL_DND_ACTION_NONE || source_actions & WL_DND_ACTION_COPY != 0 {
        DROPEFFECT_COPY
    } else if source_actions & WL_DND_ACTION_MOVE != 0 {
        DROPEFFECT_MOVE
    } else {
        DROPEFFECT_NONE
    }
}

/// Win32 대상이 고른 효과를 컴포지터에 알릴 action 으로. 0 이면 받지 않는다.
/// 결과는 비트 하나라서 `set_actions(a, a)` 의 preferred 가 dnd_actions 안에 있다.
pub fn action_for_effect(effect: u32, source_actions: u32) -> u32 {
    let chosen = effect & allowed_effects(source_actions);
    if chosen & DROPEFFECT_COPY != 0 {
        WL_DND_ACTION_COPY
    } else if chosen & DROPEFFECT_MOVE != 0 {
        WL_DND_ACTION_MOVE
    } else {
        WL_DND_ACTION_NONE
    }
}

/// 드롭 뒤 `wl_data_offer.finish` 를 보낼지. 보낼 수 있는 것은 v3 이상, mime 을 받아들였고
/// 컴포지터가 정한 action 이 copy 나 move 일 때뿐이다 (아니면 invalid_finish/invalid_offer
/// 프로토콜 오류). 복사는 Win32 대상의 효과와 상관없이 보낸다: 데이터는 들어올 때 이미 받았고,
/// 카카오톡처럼 파일을 받고도 `DROPEFFECT_NONE` 을 돌려주는 앱이 있어 안 보내면 소스가
/// 취소로 안다. 이동은 소스가 원본을 지우므로 대상이 이동했다고 답했을 때만.
pub fn should_finish(version: u32, accepted: bool, action: u32, effect: u32) -> bool {
    version >= 3
        && accepted
        && match action {
            WL_DND_ACTION_COPY => true,
            WL_DND_ACTION_MOVE => effect & DROPEFFECT_MOVE != 0,
            _ => false,
        }
}

/// 경로들을 NUL 로 끝나게 이어 `out` 에 쓰고 개수를 돌려준다. 들어가지 않는 경로부터는 버린다.
/// 경로는 원래 줄보다 짧으므로 `out_size >= size + 1` 이면 모두 들어간다.
#[no_mangle]
pub unsafe extern "C" fn winewayland_dnd_uri_list_paths(
    data: *const u8,
    size: usize,
    hostname: *const c_char,
    out: *mut u8,
    out_size: usize,
) -> u32 {
    ffi_guard("winewayland_dnd_uri_list_paths", 0, || {
        if data.is_null() || out.is_null() {
            return 0;
        }
        let data = std::slice::from_raw_parts(data, size);
        let hostname = if hostname.is_null() { &[][..] } else { CStr::from_ptr(hostname).to_bytes() };
        let out = std::slice::from_raw_parts_mut(out, out_size);
        let mut pos = 0;
        let mut count = 0;
        for path in uri_list_paths(data, hostname) {
            if pos + path.len() + 1 > out.len() {
                break;
            }
            out[pos..pos + path.len()].copy_from_slice(&path);
            out[pos + path.len()] = 0;
            pos += path.len() + 1;
            count += 1;
        }
        count
    })
}

#[no_mangle]
pub extern "C" fn winewayland_dnd_allowed_effects(source_actions: u32) -> u32 {
    ffi_guard("winewayland_dnd_allowed_effects", DROPEFFECT_NONE, || allowed_effects(source_actions))
}

#[no_mangle]
pub extern "C" fn winewayland_dnd_action_for_effect(effect: u32, source_actions: u32) -> u32 {
    ffi_guard("winewayland_dnd_action_for_effect", WL_DND_ACTION_NONE, || {
        action_for_effect(effect, source_actions)
    })
}

#[no_mangle]
pub extern "C" fn winewayland_dnd_should_finish(version: u32, accepted: u32, action: u32, effect: u32) -> u32 {
    ffi_guard("winewayland_dnd_should_finish", 0, || {
        u32::from(should_finish(version, accepted != 0, action, effect))
    })
}

#[cfg(test)]
mod tests {
    use super::*;

    fn p(s: &str) -> Option<Vec<u8>> {
        Some(s.as_bytes().to_vec())
    }

    #[test]
    fn file_uris_of_this_computer_become_paths() {
        assert_eq!(uri_to_path(b"file:///home/miku/a.txt", b"box"), p("/home/miku/a.txt"));
        assert_eq!(uri_to_path(b"FILE:///x", b"box"), p("/x"));
        assert_eq!(uri_to_path(b"file://localhost/x", b"box"), p("/x"));
        assert_eq!(uri_to_path(b"file://BOX/x", b"box"), p("/x"));
        assert_eq!(uri_to_path(b"file:/x", b"box"), p("/x"));
    }

    #[test]
    fn other_uris_are_dropped() {
        assert_eq!(uri_to_path(b"file://other/x", b"box"), None);
        assert_eq!(uri_to_path(b"file://other/x", b""), None);
        assert_eq!(uri_to_path(b"https://example.com/x", b"box"), None);
        assert_eq!(uri_to_path(b"file:relative", b"box"), None);
        assert_eq!(uri_to_path(b"file://hostonly", b"box"), None);
        assert_eq!(uri_to_path(b"file:", b"box"), None);
        assert_eq!(uri_to_path(b"", b"box"), None);
    }

    #[test]
    fn percent_escapes_are_decoded() {
        // "사진 1.png"
        assert_eq!(
            uri_to_path(b"file:///tmp/%EC%82%AC%EC%A7%84%201.png", b""),
            p("/tmp/사진 1.png")
        );
        assert_eq!(uri_to_path(b"file:///a%2fb%23c", b""), p("/a/b#c"));
    }

    #[test]
    fn broken_escapes_stay_as_is() {
        assert_eq!(uri_to_path(b"file:///100%", b""), p("/100%"));
        assert_eq!(uri_to_path(b"file:///100%2", b""), p("/100%2"));
        assert_eq!(uri_to_path(b"file:///a%zz", b""), p("/a%zz"));
    }

    #[test]
    fn nul_in_a_path_drops_it() {
        assert_eq!(uri_to_path(b"file:///a%00b", b""), None);
    }

    #[test]
    fn uri_list_keeps_order_and_skips_comments_and_others() {
        let list = b"# comment\r\nfile:///a\r\n\r\nhttps://x/y\r\nfile:///b%20c\r\n";
        assert_eq!(uri_list_paths(list, b""), vec![b"/a".to_vec(), b"/b c".to_vec()]);
    }

    #[test]
    fn uri_list_without_final_newline_or_with_trailing_nul() {
        assert_eq!(uri_list_paths(b"file:///a\nfile:///b", b""), vec![b"/a".to_vec(), b"/b".to_vec()]);
        assert_eq!(uri_list_paths(b"file:///a\n\0", b""), vec![b"/a".to_vec()]);
        assert!(uri_list_paths(b"", b"").is_empty());
        assert!(uri_list_paths(b"\0\0", b"").is_empty());
    }

    #[test]
    fn ffi_output_fits_in_input_size_plus_one() {
        let lists: [&[u8]; 4] = [b"file:/a", b"file:/a\nfile:/b", b"file:///%41\r\n", b"file://localhost/x\nfile:/y"];
        for list in lists {
            let mut out = vec![0xffu8; list.len() + 1];
            let n = unsafe {
                winewayland_dnd_uri_list_paths(list.as_ptr(), list.len(), std::ptr::null(), out.as_mut_ptr(), out.len())
            };
            assert_eq!(n as usize, uri_list_paths(list, b"").len(), "{:?}", String::from_utf8_lossy(list));
        }
    }

    #[test]
    fn ffi_stops_at_a_path_that_does_not_fit() {
        let list = b"file:/aa\nfile:/b";
        let mut out = vec![0u8; 4];
        let n = unsafe { winewayland_dnd_uri_list_paths(list.as_ptr(), list.len(), std::ptr::null(), out.as_mut_ptr(), out.len()) };
        assert_eq!(n, 1);
        assert_eq!(&out, b"/aa\0");
    }

    #[test]
    fn copy_is_preferred_so_sources_never_delete_files_behind_our_back() {
        assert_eq!(allowed_effects(WL_DND_ACTION_COPY | WL_DND_ACTION_MOVE | WL_DND_ACTION_ASK), DROPEFFECT_COPY);
        assert_eq!(allowed_effects(WL_DND_ACTION_MOVE), DROPEFFECT_MOVE);
        assert_eq!(allowed_effects(WL_DND_ACTION_NONE), DROPEFFECT_COPY);
        assert_eq!(allowed_effects(WL_DND_ACTION_ASK), DROPEFFECT_NONE);
    }

    #[test]
    fn effect_becomes_a_single_allowed_action() {
        let all = WL_DND_ACTION_COPY | WL_DND_ACTION_MOVE;
        assert_eq!(action_for_effect(DROPEFFECT_COPY, all), WL_DND_ACTION_COPY);
        assert_eq!(action_for_effect(DROPEFFECT_COPY | DROPEFFECT_MOVE, all), WL_DND_ACTION_COPY);
        // 대상이 이동만 고르면 허락한 효과(복사) 밖이므로 받지 않는다
        assert_eq!(action_for_effect(DROPEFFECT_MOVE, all), WL_DND_ACTION_NONE);
        assert_eq!(action_for_effect(DROPEFFECT_MOVE, WL_DND_ACTION_MOVE), WL_DND_ACTION_MOVE);
        assert_eq!(action_for_effect(DROPEFFECT_LINK, all), WL_DND_ACTION_NONE);
        assert_eq!(action_for_effect(DROPEFFECT_NONE, all), WL_DND_ACTION_NONE);
        assert_eq!(action_for_effect(DROPEFFECT_COPY, WL_DND_ACTION_ASK), WL_DND_ACTION_NONE);
    }

    #[test]
    fn every_action_is_a_valid_set_actions_argument() {
        for effect in 0..8 {
            for source in 0..8 {
                let a = action_for_effect(effect, source);
                assert!(a == 0 || a == WL_DND_ACTION_COPY || a == WL_DND_ACTION_MOVE);
                if a != 0 && source != 0 {
                    assert_ne!(a & source, 0, "action outside the source's actions");
                }
            }
        }
    }

    #[test]
    fn finish_only_where_the_protocol_allows_it() {
        for effect in 0..8 {
            assert!(!should_finish(2, true, WL_DND_ACTION_COPY, effect));
            assert!(!should_finish(3, false, WL_DND_ACTION_COPY, effect));
            assert!(!should_finish(3, true, WL_DND_ACTION_NONE, effect));
            assert!(!should_finish(3, true, WL_DND_ACTION_ASK, effect));
        }
    }

    #[test]
    fn copy_finishes_even_if_the_target_reports_none() {
        // 카카오톡: 파일을 첨부하고도 DROPEFFECT_NONE
        assert!(should_finish(3, true, WL_DND_ACTION_COPY, DROPEFFECT_NONE));
        assert!(should_finish(3, true, WL_DND_ACTION_COPY, DROPEFFECT_COPY));
    }

    #[test]
    fn move_finishes_only_if_the_target_moved() {
        assert!(should_finish(3, true, WL_DND_ACTION_MOVE, DROPEFFECT_MOVE));
        assert!(!should_finish(3, true, WL_DND_ACTION_MOVE, DROPEFFECT_NONE));
        assert!(!should_finish(3, true, WL_DND_ACTION_MOVE, DROPEFFECT_COPY));
    }
}
