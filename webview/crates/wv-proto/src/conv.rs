//! 양쪽 표현 사이의 변환 (순수 함수, 리눅스에서 단위 테스트).

/// Windows 가상 키 → XKB keysym. `ch` 는 그 키가 만드는 문자 (ToUnicode 결과, 없으면 None).
/// 문자를 만드는 키는 문자에서, 아니면 표에서 정한다. 모르면 0.
pub fn vk_to_keysym(vk: u32, ch: Option<char>) -> u32 {
    let named = match vk {
        0x08 => 0xff08, // BackSpace
        0x09 => 0xff09, // Tab
        0x0d => 0xff0d, // Return
        0x13 => 0xff13, // Pause
        0x14 => 0xffe5, // Caps_Lock
        0x15 => 0xff31, // VK_HANGUL → Hangul
        0x19 => 0xff34, // VK_HANJA → Hangul_Hanja
        0x1b => 0xff1b, // Escape
        0x20 => 0x0020, // space
        0x21 => 0xff55, // Prior
        0x22 => 0xff56, // Next
        0x23 => 0xff57, // End
        0x24 => 0xff50, // Home
        0x25 => 0xff51, // Left
        0x26 => 0xff52, // Up
        0x27 => 0xff53, // Right
        0x28 => 0xff54, // Down
        0x2c => 0xff61, // Print
        0x2d => 0xff63, // Insert
        0x2e => 0xffff, // Delete
        0x5b => 0xffeb, // Super_L
        0x5c => 0xffec, // Super_R
        0x5d => 0xff67, // Menu
        0x70..=0x87 => 0xffbe + (vk - 0x70), // F1..F24
        0x90 => 0xff7f, // Num_Lock
        0x91 => 0xff14, // Scroll_Lock
        0x10 | 0xa0 => 0xffe1, // Shift_L
        0xa1 => 0xffe2,        // Shift_R
        0x11 | 0xa2 => 0xffe3, // Control_L
        0xa3 => 0xffe4,        // Control_R
        0x12 | 0xa4 => 0xffe9, // Alt_L
        0xa5 => 0xffea,        // Alt_R
        _ => 0,
    };
    if named != 0 && !(vk == 0x20 && ch.is_some()) {
        return named;
    }
    match ch {
        Some(c) if !c.is_control() => char_to_keysym(c),
        _ => match vk {
            0x30..=0x39 => vk,          // 0-9
            0x41..=0x5a => vk + 0x20,   // a-z (Ctrl+문자 등 문자가 없을 때)
            _ => 0,
        },
    }
}

/// 문자 → keysym (Latin-1 은 그대로, 나머지는 0x01000000 + 코드포인트)
pub fn char_to_keysym(c: char) -> u32 {
    let u = c as u32;
    if (0x20..=0x7e).contains(&u) || (0xa0..=0xff).contains(&u) {
        u
    } else {
        0x0100_0000 | u
    }
}

/// Windows 스캔 코드(set 1, lParam 16-23 + 확장 비트) → XKB 키코드 (evdev + 8)
pub fn scancode_to_keycode(scan: u32, extended: bool) -> u32 {
    let evdev = if extended {
        match scan {
            0x1c => 96,  // KP_Enter
            0x1d => 97,  // Control_R
            0x35 => 98,  // KP_Divide
            0x38 => 100, // Alt_R
            0x47 => 102, // Home
            0x48 => 103, // Up
            0x49 => 104, // Prior
            0x4b => 105, // Left
            0x4d => 106, // Right
            0x4f => 107, // End
            0x50 => 108, // Down
            0x51 => 109, // Next
            0x52 => 110, // Insert
            0x53 => 111, // Delete
            0x5b => 125, // Super_L
            0x5c => 126, // Super_R
            0x5d => 127, // Menu
            _ => scan,
        }
    } else {
        scan // set 1 의 기본 키는 evdev 번호와 같다
    };
    if evdev == 0 {
        0
    } else {
        evdev + 8
    }
}

/// CSS 커서 이름 → Win32 IDC_* 번호
pub fn cursor_to_idc(name: &str) -> u16 {
    match name {
        "pointer" => 32649,                                           // IDC_HAND
        "text" | "vertical-text" => 32513,                            // IDC_IBEAM
        "wait" => 32514,                                              // IDC_WAIT
        "progress" => 32650,                                          // IDC_APPSTARTING
        "crosshair" | "cell" => 32515,                                // IDC_CROSS
        "move" | "all-scroll" | "grab" | "grabbing" => 32646,         // IDC_SIZEALL
        "ew-resize" | "col-resize" | "e-resize" | "w-resize" => 32644, // IDC_SIZEWE
        "ns-resize" | "row-resize" | "n-resize" | "s-resize" => 32645, // IDC_SIZENS
        "nwse-resize" | "nw-resize" | "se-resize" => 32642,           // IDC_SIZENWSE
        "nesw-resize" | "ne-resize" | "sw-resize" => 32643,           // IDC_SIZENESW
        "not-allowed" | "no-drop" => 32648,                           // IDC_NO
        "help" => 32651,                                              // IDC_HELP
        _ => 32512,                                                   // IDC_ARROW
    }
}

/// 문자열 → JSON 문자열 리터럴
pub fn json_string(s: &str) -> String {
    let mut o = String::with_capacity(s.len() + 2);
    o.push('"');
    for c in s.chars() {
        match c {
            '"' => o.push_str("\\\""),
            '\\' => o.push_str("\\\\"),
            '\n' => o.push_str("\\n"),
            '\r' => o.push_str("\\r"),
            '\t' => o.push_str("\\t"),
            c if (c as u32) < 0x20 || c == '\u{2028}' || c == '\u{2029}' => {
                o.push_str(&format!("\\u{:04x}", c as u32))
            }
            c => o.push(c),
        }
    }
    o.push('"');
    o
}

/// JSON 이 문자열 리터럴 하나면 그 값 (앞뒤 공백 허용)
pub fn json_string_value(json: &str) -> Option<String> {
    let s = json.trim();
    let inner = s.strip_prefix('"')?.strip_suffix('"')?;
    let mut out = String::new();
    let mut it = inner.chars();
    while let Some(c) = it.next() {
        match c {
            '"' => return None, // 리터럴 하나가 아님
            '\\' => match it.next()? {
                '"' => out.push('"'),
                '\\' => out.push('\\'),
                '/' => out.push('/'),
                'b' => out.push('\u{8}'),
                'f' => out.push('\u{c}'),
                'n' => out.push('\n'),
                'r' => out.push('\r'),
                't' => out.push('\t'),
                'u' => {
                    let hex = |it: &mut std::str::Chars| -> Option<u32> {
                        let h: String = it.by_ref().take(4).collect();
                        if h.len() != 4 {
                            return None;
                        }
                        u32::from_str_radix(&h, 16).ok()
                    };
                    let hi = hex(&mut it)?;
                    let cp = if (0xd800..0xdc00).contains(&hi) {
                        if it.next()? != '\\' || it.next()? != 'u' {
                            return None;
                        }
                        let lo = hex(&mut it)?;
                        0x10000 + ((hi - 0xd800) << 10) + (lo.checked_sub(0xdc00)?)
                    } else {
                        hi
                    };
                    out.push(char::from_u32(cp)?);
                }
                _ => return None,
            },
            c => out.push(c),
        }
    }
    Some(out)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn keysyms() {
        assert_eq!(vk_to_keysym(0x41, Some('a')), 0x61);
        assert_eq!(vk_to_keysym(0x41, Some('A')), 0x41);
        assert_eq!(vk_to_keysym(0x41, None), 0x61);
        assert_eq!(vk_to_keysym(0x0d, Some('\r')), 0xff0d);
        assert_eq!(vk_to_keysym(0x25, None), 0xff51);
        assert_eq!(vk_to_keysym(0x70, None), 0xffbe);
        assert_eq!(vk_to_keysym(0x20, Some(' ')), 0x20);
        assert_eq!(vk_to_keysym(0x31, Some('!')), 0x21);
        assert_eq!(vk_to_keysym(0x00, Some('가')), 0x0100_ac00);
    }

    #[test]
    fn keycodes() {
        assert_eq!(scancode_to_keycode(0x1e, false), 38); // A → KEY_A(30)+8
        assert_eq!(scancode_to_keycode(0x4b, true), 113); // Left → KEY_LEFT(105)+8
        assert_eq!(scancode_to_keycode(0, false), 0);
    }

    #[test]
    fn json_roundtrip() {
        for s in ["", "abc", "줄\n바꿈 \"따옴표\" \\ 탭\t", "😀", "\u{1}"] {
            assert_eq!(json_string_value(&json_string(s)).as_deref(), Some(s));
        }
        assert_eq!(json_string_value(r#""😀""#).as_deref(), Some("😀"));
        assert_eq!(json_string_value("{\"a\":1}"), None);
        assert_eq!(json_string_value(r#""a" + "b""#), None);
    }
}
