//! Rust 상수가 C 헤더(winewayland_rs.h, waylanddrv.h)의 값과 같은지 확인한다.
//!
//! 헤더는 개발 트리(src/wine-*)에서 읽는다. 트리가 없으면(nix 빌드) 건너뛴다.

use crate::{frames, owner, policy, systray, window_state as ws};
use std::collections::HashMap;
use std::path::PathBuf;

/// 개발 트리마다 (경로, 두 헤더를 이어 붙인 내용)
fn headers() -> Vec<(PathBuf, String)> {
    let src = PathBuf::from(env!("CARGO_MANIFEST_DIR")).join("../../../src");
    let Ok(dirs) = std::fs::read_dir(src) else { return Vec::new() };
    dirs.filter_map(|d| {
        let dir = d.ok()?.path().join("dlls/winewayland.drv");
        let rs = std::fs::read_to_string(dir.join("winewayland_rs.h")).ok()?;
        let drv = std::fs::read_to_string(dir.join("waylanddrv.h")).ok()?;
        Some((dir, rs + "\n" + &drv))
    })
    .collect()
}

/// 10진수, 0x…, (a << b) 만 안다
fn value(s: &str) -> Option<u64> {
    let s = s.trim().trim_start_matches('(').trim_end_matches(')');
    if let Some((a, b)) = s.split_once("<<") {
        return Some(value(a)? << value(b)?);
    }
    match s.strip_prefix("0x") {
        Some(h) => u64::from_str_radix(h, 16).ok(),
        None => s.parse().ok(),
    }
}

fn strip_comments(s: &str) -> String {
    let mut out = String::new();
    let mut rest = s;
    while let Some((before, after)) = rest.split_once("/*") {
        out.push_str(before);
        out.push(' ');
        rest = after.split_once("*/").map_or("", |(_, r)| r);
    }
    out + rest
}

/// `#define 이름 숫자` 와 enum 항목
fn constants(header: &str) -> HashMap<String, u64> {
    let text = strip_comments(header);
    let mut out = HashMap::new();
    for l in text.lines() {
        let mut w = l.trim().splitn(2, char::is_whitespace);
        if w.next() != Some("#define") {
            continue;
        }
        if let Some((n, v)) = w.next().and_then(|r| r.trim().split_once(char::is_whitespace)) {
            if let Some(v) = value(v) {
                out.insert(n.to_string(), v);
            }
        }
    }
    for e in text.split("enum ").skip(1) {
        let Some((name, body)) = e.split_once('{') else { continue };
        // `enum x 변수;` 처럼 정의가 아닌 것
        if name.contains([';', '(', ')', ',']) {
            continue;
        }
        let mut next = Some(0);
        for item in body.split('}').next().unwrap_or("").split(',').map(str::trim).filter(|i| !i.is_empty()) {
            let (n, v) = match item.split_once('=') {
                Some((n, v)) => (n.trim(), value(v)),
                None => (item, next),
            };
            if let Some(v) = v {
                out.insert(n.to_string(), v);
            }
            next = v.map(|v| v + 1);
        }
    }
    out
}

#[test]
fn parses_defines_and_enums() {
    let c = constants("#define A 3 /* x */\n#define G_H\nenum e v;\nenum k\n{\n B, /* { */\n C = (1 << 3),\n D\n};\n#define E 0x10\n");
    let get = |n: &str| c.get(n).copied();
    assert_eq!([get("A"), get("B"), get("C"), get("D"), get("E")], [Some(3), Some(0), Some(8), Some(9), Some(16)]);
    assert_eq!(c.len(), 5);
}

#[test]
fn rust_constants_match_c_headers() {
    let expected: &[(&str, u64)] = &[
        ("RING_SIZE", frames::RING_SIZE as u64),
        ("MAX_PIECES", frames::MAX_PIECES as u64),
        ("MAX_HOLES", frames::MAX_HOLES as u64),
        ("ACTION_IGNORE", frames::ACTION_IGNORE.into()),
        ("ACTION_IMPORT", frames::ACTION_IMPORT.into()),
        ("ACTION_REUSE", frames::ACTION_REUSE.into()),
        ("SNI_BUTTON_LEFT", systray::SNI_BUTTON_LEFT.into()),
        ("SNI_BUTTON_MIDDLE", systray::SNI_BUTTON_MIDDLE.into()),
        ("SNI_BUTTON_RIGHT", systray::SNI_BUTTON_RIGHT.into()),
        ("SNI_MOD_STATE", systray::SNI_MOD_STATE.into()),
        ("SNI_MOD_ICON", systray::SNI_MOD_ICON.into()),
        ("SNI_MOD_MESSAGE", systray::SNI_MOD_MESSAGE.into()),
        ("SNI_MOD_TIP", systray::SNI_MOD_TIP.into()),
        ("WAYLAND_RS_POPUP_KEEP_OWNER", owner::POPUP_KEEP_OWNER.into()),
        ("WAYLAND_RS_POPUP_ATTACH_ACTIVE", owner::POPUP_ATTACH_ACTIVE.into()),
        ("WAYLAND_RS_POPUP_FIND_BELOW", owner::POPUP_FIND_BELOW.into()),
        ("WAYLAND_SURFACE_CONFIG_STATE_MAXIMIZED", ws::STATE_MAXIMIZED.into()),
        ("WAYLAND_SURFACE_CONFIG_STATE_RESIZING", ws::STATE_RESIZING.into()),
        ("WAYLAND_SURFACE_CONFIG_STATE_TILED", ws::STATE_TILED.into()),
        ("WAYLAND_SURFACE_CONFIG_STATE_FULLSCREEN", ws::STATE_FULLSCREEN.into()),
        ("WAYLAND_SURFACE_ROLE_NONE", policy::ROLE_NONE.into()),
        ("WAYLAND_SURFACE_ROLE_TOPLEVEL", policy::ROLE_TOPLEVEL.into()),
        ("WAYLAND_SURFACE_ROLE_SUBSURFACE", policy::ROLE_SUBSURFACE.into()),
        ("WAYLAND_SURFACE_ROLE_LAYER", policy::ROLE_LAYER.into()),
    ];
    let trees = headers();
    if trees.is_empty() {
        eprintln!("개발 트리가 없어 건너뜀");
    }
    for (dir, text) in trees {
        let c = constants(&text);
        for (name, v) in expected {
            assert_eq!(c.get(*name), Some(v), "{name} ({})", dir.display());
        }
    }
}
