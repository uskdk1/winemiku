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

/// WebView2 리소스 필터: `*` 는 아무 문자열(빈 것 포함). 대소문자는 구분 안 함 (스킴·호스트 때문에)
pub fn uri_matches(pattern: &str, uri: &str) -> bool {
    let p: Vec<char> = pattern.to_lowercase().chars().collect();
    let s: Vec<char> = uri.to_lowercase().chars().collect();
    // 반복 백트래킹 글롭 매칭
    let (mut i, mut j, mut star, mut mark) = (0usize, 0usize, None::<usize>, 0usize);
    while j < s.len() {
        if i < p.len() && p[i] != '*' && p[i] == s[j] {
            i += 1;
            j += 1;
        } else if i < p.len() && p[i] == '*' {
            star = Some(i);
            mark = j;
            i += 1;
        } else if let Some(st) = star {
            i = st + 1;
            mark += 1;
            j = mark;
        } else {
            return false;
        }
    }
    while i < p.len() && p[i] == '*' {
        i += 1;
    }
    i == p.len()
}

/// 가상 호스트 URI → 폴더 안 상대 경로 ("a/b.html"). 호스트가 다르거나 폴더 밖(..)으로 나가면 None
pub fn virtual_host_path(host: &str, uri: &str) -> Option<String> {
    let rest = uri.strip_prefix("https://").or_else(|| uri.strip_prefix("http://"))?;
    let (h, path) = rest.split_once('/').unwrap_or((rest, ""));
    let h = h.split('@').next_back()?.split(':').next()?;
    if !h.eq_ignore_ascii_case(host) {
        return None;
    }
    let path = path.split(['?', '#']).next().unwrap_or("");
    let path = percent_decode(path)?;
    let mut parts = Vec::new();
    for seg in path.split('/') {
        match seg {
            "" | "." => {}
            ".." => return None,
            s if s.contains('\\') => return None,
            s => parts.push(s),
        }
    }
    Some(if parts.is_empty() { "index.html".into() } else { parts.join("/") })
}

/// 파일 확장자 → Content-Type
pub fn mime_for(path: &str) -> &'static str {
    match path.rsplit('.').next().unwrap_or("").to_ascii_lowercase().as_str() {
        "html" | "htm" | "xhtml" => "text/html; charset=utf-8",
        "js" | "mjs" => "text/javascript; charset=utf-8",
        "css" => "text/css; charset=utf-8",
        "json" => "application/json",
        "svg" => "image/svg+xml",
        "png" => "image/png",
        "jpg" | "jpeg" => "image/jpeg",
        "gif" => "image/gif",
        "webp" => "image/webp",
        "ico" => "image/x-icon",
        "woff" => "font/woff",
        "woff2" => "font/woff2",
        "ttf" => "font/ttf",
        "otf" => "font/otf",
        "txt" => "text/plain; charset=utf-8",
        "xml" => "application/xml",
        "wasm" => "application/wasm",
        "mp4" => "video/mp4",
        "mp3" => "audio/mpeg",
        _ => "application/octet-stream",
    }
}

/// `<input accept>` 의 MIME 형식(·확장자) → 파일 대화 상자 필터 [(이름, "*.a;*.b")]. 끝에 늘 "모든 파일".
/// 알 수 없는 MIME 은 빼고, 아무것도 못 고르면 "모든 파일" 만.
pub fn file_filters(accept: &[String]) -> Vec<(String, String)> {
    const TABLE: &[(&str, &[&str])] = &[
        ("image/png", &["png"]),
        ("image/jpeg", &["jpg", "jpeg", "jfif"]),
        ("image/gif", &["gif"]),
        ("image/webp", &["webp"]),
        ("image/bmp", &["bmp"]),
        ("image/svg+xml", &["svg"]),
        ("image/heic", &["heic"]),
        ("video/mp4", &["mp4", "m4v"]),
        ("video/webm", &["webm"]),
        ("video/quicktime", &["mov"]),
        ("audio/mpeg", &["mp3"]),
        ("audio/wav", &["wav"]),
        ("audio/ogg", &["ogg", "oga"]),
        ("audio/flac", &["flac"]),
        ("text/plain", &["txt"]),
        ("text/csv", &["csv"]),
        ("text/html", &["html", "htm"]),
        ("application/pdf", &["pdf"]),
        ("application/json", &["json"]),
        ("application/zip", &["zip"]),
        ("application/msword", &["doc"]),
        ("application/vnd.openxmlformats-officedocument.wordprocessingml.document", &["docx"]),
        ("application/vnd.ms-excel", &["xls"]),
        ("application/vnd.openxmlformats-officedocument.spreadsheetml.sheet", &["xlsx"]),
        ("application/vnd.ms-powerpoint", &["ppt"]),
        ("application/vnd.openxmlformats-officedocument.presentationml.presentation", &["pptx"]),
        ("application/x-hwp", &["hwp"]),
        ("application/epub+zip", &["epub"]),
    ];
    let mut exts: Vec<String> = Vec::new();
    let mut push = |e: &str| {
        let e = e.trim_start_matches('.').to_ascii_lowercase();
        if !e.is_empty() && !exts.contains(&e) {
            exts.push(e);
        }
    };
    for a in accept.iter().map(|a| a.trim().to_ascii_lowercase()) {
        if let Some(e) = a.strip_prefix('.') {
            push(e);
        } else if let Some(group) = a.strip_suffix("/*") {
            for (m, es) in TABLE {
                if m.split('/').next() == Some(group) {
                    es.iter().for_each(|e| push(e));
                }
            }
        } else if let Some((_, es)) = TABLE.iter().find(|(m, _)| *m == a) {
            es.iter().for_each(|e| push(e));
        }
    }
    let mut out = Vec::new();
    if !exts.is_empty() {
        let pat = exts.iter().map(|e| format!("*.{e}")).collect::<Vec<_>>().join(";");
        out.push((format!("허용된 파일 ({pat})"), pat));
    }
    out.push(("모든 파일 (*.*)".into(), "*.*".into()));
    out
}

/// 다운로드 파일 이름을 Windows 에서 쓸 수 있게 (금지 문자 → `_`, 끝의 점·공백 제거, 비면 "download")
pub fn safe_file_name(name: &str) -> String {
    let base = name.rsplit(['/', '\\']).next().unwrap_or("");
    let s: String = base.chars().map(|c| if c.is_control() || "<>:\"/\\|?*".contains(c) { '_' } else { c }).collect();
    let s = s.trim().trim_end_matches(['.', ' ']).to_string();
    if s.is_empty() {
        "download".into()
    } else {
        s
    }
}

/// n 번째 겹침 이름 (Edge 처럼 "이름 (n).확장자")
pub fn numbered_file_name(name: &str, n: u32) -> String {
    match name.rsplit_once('.') {
        Some((stem, ext)) if !stem.is_empty() => format!("{stem} ({n}).{ext}"),
        _ => format!("{name} ({n})"),
    }
}

/// UTF-16 단위 위치 → 글자(char) 단위 위치 (IME 커서: Windows 는 UTF-16, WPE 는 글자)
pub fn utf16_to_char_index(s: &str, u16_off: u32) -> u32 {
    let mut n = 0u32;
    for (i, c) in s.chars().enumerate() {
        if n >= u16_off {
            return i as u32;
        }
        n += c.len_utf16() as u32;
    }
    s.chars().count() as u32
}

/// %XX 풀기 (UTF-8 이 아니면 None)
pub fn percent_decode(s: &str) -> Option<String> {
    let b = s.as_bytes();
    let mut out = Vec::with_capacity(b.len());
    let mut i = 0;
    while i < b.len() {
        if b[i] == b'%' {
            let h = s.get(i + 1..i + 3)?;
            out.push(u8::from_str_radix(h, 16).ok()?);
            i += 3;
        } else {
            out.push(b[i]);
            i += 1;
        }
    }
    String::from_utf8(out).ok()
}

/// "이름: 값" 줄들을 (이름, 값) 으로. 앞뒤 공백은 떼고, 이름이 빈 줄과 ':' 없는 줄은 건너뛴다
pub fn header_lines(s: &str) -> impl Iterator<Item = (&str, &str)> {
    s.lines().filter_map(|l| l.split_once(':')).map(|(n, v)| (n.trim(), v.trim())).filter(|(n, _)| !n.is_empty())
}

/// 파일 URL 경로 부분으로 쓸 수 있게 %XX 로 감싸기 ('/' 와 안전한 문자는 그대로)
pub fn percent_encode_path(s: &str) -> String {
    percent_encode(s, b"/-._~!$&'()*+,;=:@")
}

/// URL 구성 요소용 %XX (영숫자와 -_.~ 만 그대로)
pub fn percent_encode_component(s: &str) -> String {
    percent_encode(s, b"-_.~")
}

/// 영숫자와 `safe` 가 아닌 바이트를 %XX 로
fn percent_encode(s: &str, safe: &[u8]) -> String {
    let mut o = String::with_capacity(s.len());
    for &c in s.as_bytes() {
        if c.is_ascii_alphanumeric() || safe.contains(&c) {
            o.push(c as char);
        } else {
            o.push_str(&format!("%{c:02X}"));
        }
    }
    o
}

/// 윈도 드라이브 ↔ 유닉스 경로 대응 (Wine 의 dosdevices). 예: ('C', "/home/u/.wine/drive_c"), ('Z', "/")
pub type DriveMap = [(char, String)];

/// 앱의 `file:///C:/a%20b/x.html?q#f` → 엔진용 `file:///…/drive_c/a%20b/x.html?q#f`. 파일 URL 이 아니거나 모르는 드라이브면 None
pub fn win_file_uri_to_unix(uri: &str, drives: &DriveMap) -> Option<String> {
    let rest = uri.strip_prefix("file:///").or_else(|| uri.strip_prefix("file://localhost/"))?;
    let split = rest.find(['?', '#']).unwrap_or(rest.len());
    let (path, tail) = rest.split_at(split);
    let path = percent_decode(path)?;
    let mut ch = path.chars();
    let letter = ch.next()?.to_ascii_uppercase();
    if ch.next()? != ':' {
        return None;
    }
    let after = ch.as_str().replace('\\', "/");
    let root = &drives.iter().find(|(l, _)| *l == letter)?.1;
    let unix = format!("{}/{}", root.trim_end_matches('/'), after.trim_start_matches('/'));
    Some(format!("file://{}{tail}", percent_encode_path(&unix)))
}

/// 엔진의 `file:///…/drive_c/x.html` → 앱에 보여 줄 `file:///C:/x.html`. 대응하는 드라이브가 없으면 None
/// (가장 긴 유닉스 경로가 맞는 드라이브를 고른다: Z: 는 "/" 라 모든 경로에 맞으므로)
pub fn unix_file_uri_to_win(uri: &str, drives: &DriveMap) -> Option<String> {
    let rest = uri.strip_prefix("file://")?;
    let split = rest.find(['?', '#']).unwrap_or(rest.len());
    let (path, tail) = rest.split_at(split);
    let path = percent_decode(path)?;
    let (letter, root) = drives
        .iter()
        .filter(|(_, r)| {
            let r = r.trim_end_matches('/');
            path == r || path.starts_with(&format!("{r}/"))
        })
        .max_by_key(|(_, r)| r.trim_end_matches('/').len())?;
    let after = &path[root.trim_end_matches('/').len()..];
    Some(format!("file:///{letter}:{}{tail}", percent_encode_path(if after.is_empty() { "/" } else { after })))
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

/// WebKit 이 받아들이는 User-Agent 형식인가 (RFC 9110: product *( 공백 ( product / comment ) )).
/// WebKit 의 `isValidUserAgentHeaderValue` 와 같은 판단: 아니면 `webkit_settings_set_user_agent` 가 거부한다.
/// Chromium(WebView2)은 아무 문자열이나 받으므로, 앱이 준 UA 가 여기서 걸리면 우리가 따로 적용해야 한다
/// (예: 교보 "...Safari/537.36; Android" — 괄호 밖 `;`).
pub fn is_valid_user_agent(ua: &str) -> bool {
    fn tchar(c: char) -> bool {
        c.is_ascii_alphanumeric() || "!#$%&'*+-.^_`|~".contains(c)
    }
    let s: Vec<char> = ua.chars().collect();
    let mut i = 0;
    let mut products = 0;
    while i < s.len() {
        match s[i] {
            ' ' | '\t' => i += 1,
            '(' => {
                // 주석: 괄호 짝(중첩 허용), 안은 보이는 ASCII·공백·역슬래시 이스케이프
                let mut depth = 0;
                loop {
                    let Some(&c) = s.get(i) else { return false };
                    match c {
                        '(' => depth += 1,
                        ')' => depth -= 1,
                        '\\' => i += 1,
                        c if c == ' ' || c == '\t' || (c.is_ascii_graphic()) => {}
                        _ => return false,
                    }
                    i += 1;
                    if depth == 0 {
                        break;
                    }
                }
            }
            c if tchar(c) => {
                // product = token [ "/" token ]
                while i < s.len() && tchar(s[i]) {
                    i += 1;
                }
                if s.get(i) == Some(&'/') {
                    i += 1;
                    let start = i;
                    while i < s.len() && tchar(s[i]) {
                        i += 1;
                    }
                    if i == start {
                        return false;
                    }
                }
                products += 1;
                // 다음은 공백이거나 끝
                if i < s.len() && s[i] != ' ' && s[i] != '\t' {
                    return false;
                }
            }
            _ => return false,
        }
    }
    products > 0
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn headers_and_encoding() {
        let h: Vec<_> = header_lines("A: 1\r\n b :x:y\nEmpty:\n: no\nbad\n").collect();
        assert_eq!(h, [("A", "1"), ("b", "x:y"), ("Empty", "")]);
        assert_eq!(percent_encode_path("/a b&가"), "/a%20b&%EA%B0%80");
        assert_eq!(percent_encode_component("/a b&~"), "%2Fa%20b%26~");
    }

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
    fn filters() {
        assert!(uri_matches("http://book.local/*", "http://book.local/a/b.png"));
        assert!(uri_matches("HTTP://Book.Local/*", "http://book.local/"));
        assert!(uri_matches("*", "https://x/"));
        assert!(uri_matches("*.png", "https://x/y.png"));
        assert!(uri_matches("https://*/api/*", "https://a.b/api/v1"));
        assert!(!uri_matches("http://book.local/*", "https://book.local/a"));
        assert!(!uri_matches("http://book.local/*", "http://book.local.evil/a"));
        assert!(!uri_matches("*.png", "https://x/y.png?z"));
    }

    #[test]
    fn virtual_hosts() {
        assert_eq!(virtual_host_path("app.local", "https://app.local/a/b%20c.js?x#y").as_deref(), Some("a/b c.js"));
        assert_eq!(virtual_host_path("app.local", "http://APP.local/").as_deref(), Some("index.html"));
        assert_eq!(virtual_host_path("app.local", "https://app.local/../secret"), None);
        assert_eq!(virtual_host_path("app.local", "https://app.local/%2e%2e/secret"), None);
        assert_eq!(virtual_host_path("app.local", "https://other/x"), None);
        assert_eq!(mime_for("a/b.WOFF2"), "font/woff2");
    }

    #[test]
    fn ime_cursor() {
        assert_eq!(utf16_to_char_index("한글", 1), 1);
        assert_eq!(utf16_to_char_index("a😀b", 3), 2); // 😀 는 UTF-16 두 단위
        assert_eq!(utf16_to_char_index("가", 9), 1);
        assert_eq!(utf16_to_char_index("", 0), 0);
    }

    #[test]
    fn file_uris() {
        let d = vec![('C', "/p/drive_c".to_string()), ('Z', "/".to_string())];
        let app = "file:///C:/Program%20Files/Google/Drive%20File%20System/134.0.1.0/html/home_dialog_ko.html";
        let eng = win_file_uri_to_unix(app, &d).unwrap();
        assert_eq!(eng, "file:///p/drive_c/Program%20Files/Google/Drive%20File%20System/134.0.1.0/html/home_dialog_ko.html");
        assert_eq!(unix_file_uri_to_win(&eng, &d).unwrap(), app);
        // 쿼리·조각 보존, 역슬래시, 소문자 드라이브, 한글
        assert_eq!(
            win_file_uri_to_unix("file:///c:\\dir\\한글.html?x=1#y", &d).unwrap(),
            "file:///p/drive_c/dir/%ED%95%9C%EA%B8%80.html?x=1#y"
        );
        // drive_c 밖은 Z:
        assert_eq!(unix_file_uri_to_win("file:///tmp/a.html", &d).unwrap(), "file:///Z:/tmp/a.html");
        // 파일 URL 이 아니거나 모르는 드라이브
        assert_eq!(win_file_uri_to_unix("https://x/", &d), None);
        assert_eq!(win_file_uri_to_unix("file:///D:/x", &d), None);
        assert_eq!(unix_file_uri_to_win("https://x/", &d), None);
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

    #[test]
    fn user_agents() {
        assert!(is_valid_user_agent(crate::identity::USER_AGENT));
        assert!(is_valid_user_agent("Mozilla/5.0 (Windows NT 6.2; WOW64) AppleWebKit/537.36 (KHTML, like Gecko) Chrome/74 Safari/537.36"));
        assert!(is_valid_user_agent("MyApp"));
        assert!(is_valid_user_agent("A/1 (x (nested) y)"));
        // 교보: 괄호 밖 `;`
        assert!(!is_valid_user_agent("Mozilla/5.0 (Windows NT 6.2; WOW64) AppleWebKit/537.36 Safari/537.36; Android"));
        assert!(!is_valid_user_agent("Mozilla/5.0 시험"));
        assert!(!is_valid_user_agent(""));
        assert!(!is_valid_user_agent("A/"));
        assert!(!is_valid_user_agent("A (open"));
    }

    #[test]
    fn file_filter_list() {
        let f = file_filters(&["image/*".into(), ".PDF".into(), "application/x-unknown".into()]);
        assert_eq!(f.len(), 2);
        assert!(f[0].1.starts_with("*.png;*.jpg;*.jpeg;"));
        assert!(f[0].1.ends_with(";*.pdf"));
        assert_eq!(f[1].1, "*.*");
        assert_eq!(file_filters(&[]), vec![("모든 파일 (*.*)".to_string(), "*.*".to_string())]);
        assert_eq!(file_filters(&["text/csv".into(), ".csv".into()])[0].1, "*.csv");
    }

    #[test]
    fn download_names() {
        assert_eq!(safe_file_name("보고서: 1/2?.pdf"), "2_.pdf");
        assert_eq!(safe_file_name("a<b>c.txt"), "a_b_c.txt");
        assert_eq!(safe_file_name(" .. "), "download");
        assert_eq!(safe_file_name("x.txt. "), "x.txt");
        assert_eq!(numbered_file_name("책.epub", 2), "책 (2).epub");
        assert_eq!(numbered_file_name("README", 1), "README (1)");
        assert_eq!(numbered_file_name(".bashrc", 1), ".bashrc (1)");
    }
}
