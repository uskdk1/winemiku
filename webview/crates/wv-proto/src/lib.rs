//! wv-runtime(Wine 안 EmbeddedBrowserWebView.dll) ↔ wm-webview-host(리눅스, WPE WebKit) 통신 규약.
//!
//! # 연결
//! - DLL 이 환경을 만들 때 호스트를 `CreateProcess` 로 띄운다 (Wine 은 리눅스 ELF 도 실행한다).
//!   인자: `wm-webview-host <소켓 경로> <userDataFolder(유닉스 경로)>`
//! - 호스트가 AF_UNIX SOCK_STREAM 을 열고 기다리면 DLL 이 `Z:\…` 경로로 연결한다.
//! - 첫 메시지는 DLL → 호스트 [`ToHost::Hello`], 답은 [`ToClient::Ready`].
//!
//! # 틀
//! 메시지 하나 = `u32 길이(LE, 뒤따르는 바이트 수)` + `u16 종류` + 본문.
//! 본문 필드는 순서대로: 정수는 LE, bool 은 u8, f64 는 비트 LE, 문자열은 `u32 바이트 수 + UTF-8`.
//!
//! # 프레임
//! 뷰마다 호스트가 `/dev/shm/wm-webview-<호스트pid>-<view>-<n>` 파일에 BGRA 픽셀을 쓰고 [`ToClient::Frame`] 을 보낸다.
//! 파일은 크기가 바뀔 때만 새로 만든다 (`n` 증가). DLL 은 `Z:\dev\shm\…` 를 매핑해 창에 그린 뒤
//! [`ToHost::FrameDone`] 을 보낸다. 호스트는 FrameDone 전에는 같은 뷰의 다음 프레임을 쓰지 않는다.

pub mod conv;
pub mod identity;
pub mod hostobj;
pub mod json;

use std::io::{self, Read, Write};

pub const VERSION: u32 = 1;

/// 뷰 식별자 (DLL 이 정한다, 컨트롤러마다 하나)
pub type ViewId = u32;

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum MouseKind {
    Move = 0,
    Down = 1,
    Up = 2,
    Leave = 3,
}

#[derive(Debug, Clone, PartialEq)]
pub enum ToHost {
    Hello { version: u32, user_agent: String, language: String, args: String },
    CreateView { view: ViewId, width: u32, height: u32, scale: f64 },
    DestroyView { view: ViewId },
    Resize { view: ViewId, width: u32, height: u32, scale: f64 },
    SetVisible { view: ViewId, visible: bool },
    Focus { view: ViewId, focused: bool },
    Navigate { view: ViewId, nav: u64, uri: String },
    LoadHtml { view: ViewId, nav: u64, html: String },
    Reload { view: ViewId },
    Stop { view: ViewId },
    GoBack { view: ViewId },
    GoForward { view: ViewId },
    /// NavigationStarting 등 앱의 결정 (취소 여부)
    Decide { view: ViewId, decision: u64, allow: bool },
    ExecuteScript { view: ViewId, req: u64, script: String },
    AddUserScript { view: ViewId, id: String, script: String },
    RemoveUserScript { view: ViewId, id: String },
    PostWebMessage { view: ViewId, json: String },
    SetUserAgent { view: ViewId, user_agent: String },
    SetScriptEnabled { view: ViewId, enabled: bool },
    SetZoom { view: ViewId, zoom: f64 },
    /// 좌표는 뷰 기준 픽셀. buttons: 1=왼쪽 2=가운데 3=오른쪽 (WPE 와 같음). modifiers: WPEModifiers 비트
    Mouse { view: ViewId, kind: MouseKind, button: u32, x: f64, y: f64, modifiers: u32, time: u32 },
    Wheel { view: ViewId, x: f64, y: f64, dx: f64, dy: f64, modifiers: u32, time: u32 },
    /// keyval: XKB keysym, keycode: 하드웨어 키코드(evdev+8)
    Key { view: ViewId, down: bool, keyval: u32, keycode: u32, modifiers: u32, time: u32 },
    /// IME 조합 중 문자열 / 확정 문자열
    ImePreedit { view: ViewId, text: String, cursor: u32 },
    ImeCommit { view: ViewId, text: String },
    FrameDone { view: ViewId, seq: u64 },
    /// 그 URI 로 보낼 쿠키들 → ToClient::Cookies. uri 가 비면 모든 쿠키
    GetCookies { view: ViewId, req: u64, uri: String },
    /// 추가 또는 같은 (이름, 도메인, 경로) 덮어쓰기
    SetCookie { view: ViewId, cookie: Cookie },
    /// 조건에 맞는 쿠키 삭제. 빈 문자열은 조건 없음. uri 는 그 URI 로 보내지는 쿠키만
    DeleteCookies { view: ViewId, name: String, uri: String, domain: String, path: String },
    DeleteAllCookies { view: ViewId },
    /// ToClient::HostCall 에 대한 답 (json 은 [`hostobj`] 응답 형식)
    HostReply { view: ViewId, req: u64, json: String },
    /// WebResourceRequested 필터 (한 줄에 하나, `*` 와일드카드). 가상 호스트 매핑도 여기 넣는다
    SetResourceFilters { view: ViewId, filters: String },
    /// ToClient::ResourceRequest 에 대한 앱의 응답
    /// headers 는 "이름: 값" 줄들
    ResourceResponse { view: ViewId, req: u64, status: i32, reason: String, headers: String, body: Vec<u8> },
    /// 앱이 응답을 안 줌 → (앱이 고쳤을 수 있는) 이 요청으로 원래대로 받아라
    ResourceContinue { view: ViewId, req: u64, uri: String, method: String, headers: String, body: Vec<u8> },
    /// Windows 클립보드의 텍스트 (붙여넣기 직전에, 바뀌었을 때만). 엔진 클립보드를 이것으로 바꾼다
    ClipboardText { text: String },
    /// ToClient::ScriptDialog 의 답. accept = 확인(confirm·beforeunload) / prompt 의 확인(text 가 답)
    ScriptDialogReply { view: ViewId, req: u64, accept: bool, text: String },
    /// ToClient::FileChooser 의 답: 고른 파일의 유닉스 경로들 (줄 단위). 비면 취소
    FileChooserReply { view: ViewId, req: u64, files: String },
    /// 다운로드 저장 위치 (유닉스 경로). 비면 취소
    DownloadDecide { id: u64, path: String },
    /// 진행 중인 다운로드 취소
    DownloadCancel { id: u64 },
    /// 오른쪽 클릭 메뉴에서 고른 명령: back, forward, reload, cut, copy, paste, selectall
    ContextCommand { view: ViewId, cmd: String },
    /// ToClient::PermissionRequest 의 답
    PermissionReply { req: u64, allow: bool },
}

/// 쿠키 (WebView2 ICoreWebView2Cookie 와 같은 뜻)
#[derive(Debug, Clone, PartialEq, Default)]
pub struct Cookie {
    pub name: String,
    pub value: String,
    pub domain: String,
    pub path: String,
    /// 유닉스 초. 세션 쿠키는 -1
    pub expires: f64,
    pub http_only: bool,
    pub secure: bool,
    /// COREWEBVIEW2_COOKIE_SAME_SITE_KIND (NONE=0, LAX=1, STRICT=2), libsoup 의 SoupSameSitePolicy 와 같다
    pub same_site: u32,
}

#[derive(Debug, Clone, PartialEq)]
pub enum ToClient {
    Ready { version: u32, engine: String },
    Frame { view: ViewId, seq: u64, shm: String, width: u32, height: u32, stride: u32 },
    /// 앱 결정이 필요하면 decision != 0 (Decide 로 답해야 진행)
    NavigationStarting { view: ViewId, nav: u64, decision: u64, uri: String, user_initiated: bool, redirected: bool },
    SourceChanged { view: ViewId, uri: String, new_document: bool },
    ContentLoading { view: ViewId, nav: u64 },
    DomContentLoaded { view: ViewId, nav: u64 },
    NavigationCompleted { view: ViewId, nav: u64, success: bool, http_status: i32, error: i32 },
    TitleChanged { view: ViewId, title: String },
    HistoryChanged { view: ViewId, can_go_back: bool, can_go_forward: bool },
    ScriptResult { view: ViewId, req: u64, ok: bool, json: String },
    WebMessage { view: ViewId, source: String, json: String },
    /// window.open 등. `decision` 은 호스트가 이미 만든 새 엔진 뷰 번호 (0x8000_0000 이상).
    /// DLL 은 그 뷰를 WebView 에 붙이거나(그 뒤로 그 번호로 메시지가 온다) DestroyView 로 버린다.
    /// 그 전에 그 번호로 오는 메시지는 DLL 이 모아 두었다가 붙일 때 재생한다
    NewWindowRequested { view: ViewId, decision: u64, uri: String, user_initiated: bool },
    WindowCloseRequested { view: ViewId },
    Cursor { view: ViewId, name: String },
    ProcessFailed { view: ViewId, reason: String },
    Cookies { view: ViewId, req: u64, cookies: Vec<Cookie> },
    /// 페이지 JS 가 호스트 객체를 불렀다 (동기 XHR 로 기다리는 중). json 은 [`hostobj`] 요청 형식.
    /// DLL 은 HostReply 로 답해야 페이지가 계속된다
    HostCall { view: ViewId, req: u64, json: String },
    /// 입력 중인 곳(캐럿)의 뷰 기준 사각형. IME 조합·후보 창 위치에 쓴다
    ImeCursorArea { view: ViewId, x: i32, y: i32, width: i32, height: i32 },
    /// 필터에 걸린 요청. DLL 은 WebResourceRequested 를 거쳐 ResourceResponse 로 답한다.
    /// main = 문서(메인 프레임) 요청
    ResourceRequest { view: ViewId, req: u64, uri: String, method: String, headers: String, main: bool, body: Vec<u8> },
    /// 페이지가 복사한 텍스트 → Windows 클립보드에 넣어라
    ClipboardText { text: String },
    /// alert·confirm·prompt·beforeunload. kind = COREWEBVIEW2_SCRIPT_DIALOG_KIND (0 alert, 1 confirm, 2 prompt, 3 beforeunload).
    /// 페이지 JS 는 ScriptDialogReply 가 올 때까지 멈춘다
    ScriptDialog { view: ViewId, req: u64, kind: u32, uri: String, message: String, default_text: String },
    /// `<input type=file>`: 파일 대화 상자를 띄워 FileChooserReply 로 답한다. accept = MIME·확장자 (줄 단위)
    FileChooser { view: ViewId, req: u64, multiple: bool, accept: String },
    /// 다운로드 시작: DLL 이 저장 위치를 정해 DownloadDecide 로 답한다 (그때까지 받기를 기다린다).
    /// total = Content-Length (모르면 u64::MAX)
    DownloadStarting { view: ViewId, id: u64, uri: String, mime: String, disposition: String, suggested: String, total: u64 },
    /// 받은 양 (자주 보내지 않는다)
    DownloadProgress { id: u64, received: u64, total: u64 },
    /// 끝. ok 가 아니면 reason = COREWEBVIEW2_DOWNLOAD_INTERRUPT_REASON
    DownloadDone { id: u64, ok: bool, reason: i32 },
    /// 오른쪽 클릭: context = WEBKIT_HIT_TEST_RESULT_CONTEXT_* 비트 (링크 4, 그림 8, 미디어 16, 입력칸 32, 선택 128)
    ContextMenu { view: ViewId, context: u32, link: String, image: String, can_back: bool, can_forward: bool },
    /// 권한 요청. kinds = COREWEBVIEW2_PERMISSION_KIND 들 (쉼표, 카메라+마이크면 둘), uri = 요청한 페이지
    PermissionRequest { view: ViewId, req: u64, kinds: String, uri: String },
}

// ---- 부호화 ----

struct W(Vec<u8>);

impl W {
    fn u8(&mut self, v: u8) {
        self.0.push(v);
    }
    fn u32(&mut self, v: u32) {
        self.0.extend_from_slice(&v.to_le_bytes());
    }
    fn i32(&mut self, v: i32) {
        self.0.extend_from_slice(&v.to_le_bytes());
    }
    fn u64(&mut self, v: u64) {
        self.0.extend_from_slice(&v.to_le_bytes());
    }
    fn f64(&mut self, v: f64) {
        self.u64(v.to_bits());
    }
    fn bool(&mut self, v: bool) {
        self.u8(v as u8);
    }
    fn str(&mut self, s: &str) {
        self.u32(s.len() as u32);
        self.0.extend_from_slice(s.as_bytes());
    }
    fn cookie(&mut self, c: &Cookie) {
        self.str(&c.name);
        self.str(&c.value);
        self.str(&c.domain);
        self.str(&c.path);
        self.f64(c.expires);
        self.bool(c.http_only);
        self.bool(c.secure);
        self.u32(c.same_site);
    }
    fn bytes(&mut self, b: &[u8]) {
        self.u32(b.len() as u32);
        self.0.extend_from_slice(b);
    }
    fn cookies(&mut self, v: &[Cookie]) {
        self.u32(v.len() as u32);
        for c in v {
            self.cookie(c);
        }
    }
}

struct R<'a>(&'a [u8]);

fn bad(m: &str) -> io::Error {
    io::Error::new(io::ErrorKind::InvalidData, m.to_string())
}

impl R<'_> {
    fn take(&mut self, n: usize) -> io::Result<&[u8]> {
        if self.0.len() < n {
            return Err(bad("메시지가 짧음"));
        }
        let (a, b) = self.0.split_at(n);
        self.0 = b;
        Ok(a)
    }
    fn u8(&mut self) -> io::Result<u8> {
        Ok(self.take(1)?[0])
    }
    fn u16(&mut self) -> io::Result<u16> {
        Ok(u16::from_le_bytes(self.take(2)?.try_into().unwrap()))
    }
    fn u32(&mut self) -> io::Result<u32> {
        Ok(u32::from_le_bytes(self.take(4)?.try_into().unwrap()))
    }
    fn i32(&mut self) -> io::Result<i32> {
        Ok(i32::from_le_bytes(self.take(4)?.try_into().unwrap()))
    }
    fn u64(&mut self) -> io::Result<u64> {
        Ok(u64::from_le_bytes(self.take(8)?.try_into().unwrap()))
    }
    fn f64(&mut self) -> io::Result<f64> {
        Ok(f64::from_bits(self.u64()?))
    }
    fn bool(&mut self) -> io::Result<bool> {
        Ok(self.u8()? != 0)
    }
    fn str(&mut self) -> io::Result<String> {
        let n = self.u32()? as usize;
        String::from_utf8(self.take(n)?.to_vec()).map_err(|_| bad("UTF-8 아님"))
    }
    fn cookie(&mut self) -> io::Result<Cookie> {
        Ok(Cookie {
            name: self.str()?,
            value: self.str()?,
            domain: self.str()?,
            path: self.str()?,
            expires: self.f64()?,
            http_only: self.bool()?,
            secure: self.bool()?,
            same_site: self.u32()?,
        })
    }
    fn bytes(&mut self) -> io::Result<Vec<u8>> {
        let n = self.u32()? as usize;
        Ok(self.take(n)?.to_vec())
    }
    fn cookies(&mut self) -> io::Result<Vec<Cookie>> {
        let n = self.u32()? as usize;
        if n > 100_000 {
            return Err(bad("쿠키가 너무 많음"));
        }
        (0..n).map(|_| self.cookie()).collect()
    }
    fn mouse_kind(&mut self) -> io::Result<MouseKind> {
        Ok(match self.u8()? {
            0 => MouseKind::Move,
            1 => MouseKind::Down,
            2 => MouseKind::Up,
            3 => MouseKind::Leave,
            _ => return Err(bad("MouseKind")),
        })
    }
}

/// 필드 목록 하나로 부호화·복호화를 같이 만든다.
/// 필드 타입 표기: u32 i32 u64 f64 bool str kind(MouseKind)
macro_rules! messages {
    ($ty:ident { $( $tag:literal $var:ident { $( $f:ident : $k:ident ),* } )* }) => {
        impl $ty {
            pub fn encode(&self) -> Vec<u8> {
                let mut w = W(vec![0; 4]);
                match self {
                    $( $ty::$var { $( $f ),* } => {
                        w.0.extend_from_slice(&($tag as u16).to_le_bytes());
                        $( messages!(@w w, $k, $f); )*
                    } )*
                }
                let n = (w.0.len() - 4) as u32;
                w.0[..4].copy_from_slice(&n.to_le_bytes());
                w.0
            }

            /// 길이 머리 뒤의 본문(종류 포함)에서
            pub fn decode(body: &[u8]) -> io::Result<Self> {
                let mut r = R(body);
                let m = match r.u16()? {
                    $( $tag => $ty::$var { $( $f: messages!(@r r, $k) ),* }, )*
                    t => return Err(bad(&format!("모르는 메시지 {t}"))),
                };
                if !r.0.is_empty() {
                    return Err(bad("메시지 끝에 남는 바이트"));
                }
                Ok(m)
            }

            pub fn write_to(&self, w: &mut impl Write) -> io::Result<()> {
                w.write_all(&self.encode())
            }

            /// 메시지 하나 읽기 (연결이 닫히면 UnexpectedEof)
            pub fn read_from(r: &mut impl Read) -> io::Result<Self> {
                let mut n = [0u8; 4];
                r.read_exact(&mut n)?;
                let n = u32::from_le_bytes(n) as usize;
                if n > 64 << 20 {
                    return Err(bad("메시지가 너무 큼"));
                }
                let mut b = vec![0; n];
                r.read_exact(&mut b)?;
                Self::decode(&b)
            }
        }
    };
    (@w $w:ident, u32, $f:ident) => { $w.u32(*$f) };
    (@w $w:ident, i32, $f:ident) => { $w.i32(*$f) };
    (@w $w:ident, u64, $f:ident) => { $w.u64(*$f) };
    (@w $w:ident, f64, $f:ident) => { $w.f64(*$f) };
    (@w $w:ident, bool, $f:ident) => { $w.bool(*$f) };
    (@w $w:ident, str, $f:ident) => { $w.str($f) };
    (@w $w:ident, kind, $f:ident) => { $w.u8(*$f as u8) };
    (@w $w:ident, cookie, $f:ident) => { $w.cookie($f) };
    (@w $w:ident, cookies, $f:ident) => { $w.cookies($f) };
    (@w $w:ident, bytes, $f:ident) => { $w.bytes($f) };
    (@r $r:ident, u32) => { $r.u32()? };
    (@r $r:ident, i32) => { $r.i32()? };
    (@r $r:ident, u64) => { $r.u64()? };
    (@r $r:ident, f64) => { $r.f64()? };
    (@r $r:ident, bool) => { $r.bool()? };
    (@r $r:ident, str) => { $r.str()? };
    (@r $r:ident, kind) => { $r.mouse_kind()? };
    (@r $r:ident, cookie) => { $r.cookie()? };
    (@r $r:ident, cookies) => { $r.cookies()? };
    (@r $r:ident, bytes) => { $r.bytes()? };
}

messages!(ToHost {
    1 Hello { version: u32, user_agent: str, language: str, args: str }
    2 CreateView { view: u32, width: u32, height: u32, scale: f64 }
    3 DestroyView { view: u32 }
    4 Resize { view: u32, width: u32, height: u32, scale: f64 }
    5 SetVisible { view: u32, visible: bool }
    6 Focus { view: u32, focused: bool }
    7 Navigate { view: u32, nav: u64, uri: str }
    8 LoadHtml { view: u32, nav: u64, html: str }
    9 Reload { view: u32 }
    10 Stop { view: u32 }
    11 GoBack { view: u32 }
    12 GoForward { view: u32 }
    13 Decide { view: u32, decision: u64, allow: bool }
    14 ExecuteScript { view: u32, req: u64, script: str }
    15 AddUserScript { view: u32, id: str, script: str }
    16 RemoveUserScript { view: u32, id: str }
    17 PostWebMessage { view: u32, json: str }
    18 SetUserAgent { view: u32, user_agent: str }
    19 SetScriptEnabled { view: u32, enabled: bool }
    20 SetZoom { view: u32, zoom: f64 }
    21 Mouse { view: u32, kind: kind, button: u32, x: f64, y: f64, modifiers: u32, time: u32 }
    22 Wheel { view: u32, x: f64, y: f64, dx: f64, dy: f64, modifiers: u32, time: u32 }
    23 Key { view: u32, down: bool, keyval: u32, keycode: u32, modifiers: u32, time: u32 }
    24 ImePreedit { view: u32, text: str, cursor: u32 }
    25 ImeCommit { view: u32, text: str }
    26 FrameDone { view: u32, seq: u64 }
    27 GetCookies { view: u32, req: u64, uri: str }
    28 SetCookie { view: u32, cookie: cookie }
    29 DeleteCookies { view: u32, name: str, uri: str, domain: str, path: str }
    30 DeleteAllCookies { view: u32 }
    31 HostReply { view: u32, req: u64, json: str }
    32 SetResourceFilters { view: u32, filters: str }
    33 ResourceResponse { view: u32, req: u64, status: i32, reason: str, headers: str, body: bytes }
    34 ResourceContinue { view: u32, req: u64, uri: str, method: str, headers: str, body: bytes }
    35 ClipboardText { text: str }
    36 ScriptDialogReply { view: u32, req: u64, accept: bool, text: str }
    37 FileChooserReply { view: u32, req: u64, files: str }
    38 DownloadDecide { id: u64, path: str }
    39 DownloadCancel { id: u64 }
    40 ContextCommand { view: u32, cmd: str }
    41 PermissionReply { req: u64, allow: bool }
});

messages!(ToClient {
    1 Ready { version: u32, engine: str }
    2 Frame { view: u32, seq: u64, shm: str, width: u32, height: u32, stride: u32 }
    3 NavigationStarting { view: u32, nav: u64, decision: u64, uri: str, user_initiated: bool, redirected: bool }
    4 SourceChanged { view: u32, uri: str, new_document: bool }
    5 ContentLoading { view: u32, nav: u64 }
    6 DomContentLoaded { view: u32, nav: u64 }
    7 NavigationCompleted { view: u32, nav: u64, success: bool, http_status: i32, error: i32 }
    8 TitleChanged { view: u32, title: str }
    9 HistoryChanged { view: u32, can_go_back: bool, can_go_forward: bool }
    10 ScriptResult { view: u32, req: u64, ok: bool, json: str }
    11 WebMessage { view: u32, source: str, json: str }
    12 NewWindowRequested { view: u32, decision: u64, uri: str, user_initiated: bool }
    13 WindowCloseRequested { view: u32 }
    14 Cursor { view: u32, name: str }
    15 ProcessFailed { view: u32, reason: str }
    16 Cookies { view: u32, req: u64, cookies: cookies }
    17 HostCall { view: u32, req: u64, json: str }
    18 ImeCursorArea { view: u32, x: i32, y: i32, width: i32, height: i32 }
    19 ResourceRequest { view: u32, req: u64, uri: str, method: str, headers: str, main: bool, body: bytes }
    20 ClipboardText { text: str }
    21 ScriptDialog { view: u32, req: u64, kind: u32, uri: str, message: str, default_text: str }
    22 FileChooser { view: u32, req: u64, multiple: bool, accept: str }
    23 DownloadStarting { view: u32, id: u64, uri: str, mime: str, disposition: str, suggested: str, total: u64 }
    24 DownloadProgress { id: u64, received: u64, total: u64 }
    25 DownloadDone { id: u64, ok: bool, reason: i32 }
    26 ContextMenu { view: u32, context: u32, link: str, image: str, can_back: bool, can_forward: bool }
    27 PermissionRequest { view: u32, req: u64, kinds: str, uri: str }
});

#[cfg(test)]
mod tests {
    use super::*;

    fn round_host(m: ToHost) {
        let b = m.encode();
        let back = ToHost::read_from(&mut &b[..]).unwrap();
        assert_eq!(back, m);
    }

    fn round_client(m: ToClient) {
        let b = m.encode();
        let back = ToClient::read_from(&mut &b[..]).unwrap();
        assert_eq!(back, m);
    }

    #[test]
    fn roundtrip() {
        round_host(ToHost::Hello { version: VERSION, user_agent: "UA".into(), language: "ko-KR".into(), args: "".into() });
        round_host(ToHost::Mouse { view: 3, kind: MouseKind::Down, button: 1, x: 1.5, y: -2.0, modifiers: 4, time: 99 });
        round_host(ToHost::ImeCommit { view: 1, text: "한글 입력".into() });
        round_host(ToHost::Navigate { view: 1, nav: u64::MAX, uri: "https://예시.한국/".into() });
        round_client(ToClient::Frame { view: 1, seq: 7, shm: "/dev/shm/x".into(), width: 800, height: 600, stride: 3200 });
        round_host(ToHost::SetCookie { view: 1, cookie: Cookie { name: "accessToken".into(), value: "x=y".into(), domain: ".kyobobook.co.kr".into(), path: "/".into(), expires: -1.0, http_only: true, secure: true, same_site: 1 } });
        round_client(ToClient::Cookies { view: 1, req: 3, cookies: vec![Cookie::default(), Cookie { name: "a".into(), expires: 1.7e9, ..Default::default() }] });
        round_client(ToClient::NavigationCompleted { view: 2, nav: 5, success: false, http_status: 404, error: -3 });
        round_host(ToHost::ResourceResponse {
            view: 1,
            req: 9,
            status: 200,
            reason: "OK".into(),
            headers: "Content-Type: image/png\n".into(),
            body: vec![0, 1, 2, 255],
        });
        round_host(ToHost::ResourceContinue { view: 1, req: 10, uri: "https://a.b/x".into(), method: "POST".into(), headers: "A: b\n".into(), body: b"{}".to_vec() });
        round_client(ToClient::ResourceRequest {
            view: 1,
            req: 10,
            uri: "https://a.b/x".into(),
            method: "POST".into(),
            headers: String::new(),
            main: false,
            body: vec![1, 2],
        });
    }

    #[test]
    fn stream_of_messages() {
        let mut buf = Vec::new();
        ToClient::Ready { version: 1, engine: "WPE".into() }.write_to(&mut buf).unwrap();
        ToClient::TitleChanged { view: 1, title: "제목".into() }.write_to(&mut buf).unwrap();
        let mut r = &buf[..];
        assert!(matches!(ToClient::read_from(&mut r).unwrap(), ToClient::Ready { .. }));
        assert!(matches!(ToClient::read_from(&mut r).unwrap(), ToClient::TitleChanged { .. }));
        assert_eq!(ToClient::read_from(&mut r).unwrap_err().kind(), io::ErrorKind::UnexpectedEof);
    }

    #[test]
    fn rejects_garbage() {
        let mut b = ToHost::Reload { view: 1 }.encode();
        b.push(0); // 본문 끝에 남는 바이트 (길이 머리도 맞춰 늘린다)
        let n = (b.len() - 4) as u32;
        b[..4].copy_from_slice(&n.to_le_bytes());
        assert!(ToHost::read_from(&mut &b[..]).is_err());
        assert!(ToHost::decode(&[0xff, 0xff]).is_err());
    }
}
