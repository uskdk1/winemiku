//! wm-webview-host (리눅스) 실행과 연결. 환경마다 하나.
//!
//! 1. 호스트 경로: 환경 변수 `WM_WEBVIEW_HOST`(유닉스 경로), 없으면 이 DLL 옆 `wm-webview-host.path` 파일 내용
//! 2. `CreateProcessW("Z:\…\wm-webview-host" <소켓 유닉스 경로> <데이터 폴더 유닉스 경로>)` — Wine 은 ELF 를 그대로 실행한다
//! 3. AF_UNIX 로 `Z:\…` 경로에 연결 (호스트가 소켓을 열 때까지 재시도) → Hello / Ready
//! 4. 읽기 스레드가 받은 메시지를 UI 스레드로 넘긴다 ([`crate::webview::on_host`])

use crate::ui;
use std::cell::Cell;
use std::sync::atomic::{AtomicU32, Ordering};
use windows_sys::Win32::Foundation::*;
use windows_sys::Win32::Networking::WinSock::*;
use windows_sys::Win32::System::LibraryLoader::*;
use windows_sys::Win32::Storage::FileSystem::*;
use windows_sys::Win32::System::Memory::*;
use std::ffi::c_void;
use windows_sys::Win32::System::Threading::*;
use wv_com::strings::wide;
use wv_com::wvlog;
use wv_proto::{ToClient, ToHost, ViewId, VERSION};

static NEXT_CONN: AtomicU32 = AtomicU32::new(1);

/// 연결 하나. 보내기는 UI 스레드에서만 한다.
pub struct HostConn {
    pub id: u32,
    sock: SOCKET,
    next_view: Cell<ViewId>,
    /// 보내기가 한 번 실패하면 끊긴 것으로 본다 (기록 반복 방지)
    dead: Cell<bool>,
    /// 호스트 프로세스 (종료 코드·PID 용)
    process: HANDLE,
    pub pid: u32,
    /// 표시 파일 매핑 (MapViewOfFile 주소, 0 이면 없음)
    marker: usize,
}

// 연결을 만드는 동안만 작업 스레드에 있다가 UI 스레드로 넘어간다
unsafe impl Send for HostConn {}

impl HostConn {
    pub fn new_view_id(&self) -> ViewId {
        let v = self.next_view.get();
        self.next_view.set(v + 1);
        v
    }

    /// 호스트가 죽음: 더 보내지 않는다
    pub fn mark_dead(&self) {
        self.dead.set(true);
    }

    /// 호스트 프로세스의 종료 코드 (끝날 때까지 최대 1초 기다림, 아직 살아 있으면 None)
    pub fn exit_code(&self) -> Option<u32> {
        unsafe {
            WaitForSingleObject(self.process, 1000);
            let mut code = 0u32;
            (GetExitCodeProcess(self.process, &mut code) != 0 && code != 259 /* STILL_ACTIVE */).then_some(code)
        }
    }

    pub fn send(&self, m: ToHost) {
        if self.dead.get() {
            return;
        }
        if let Err(e) = (SockIo(self.sock)).write_all_msg(&m) {
            wvlog!("호스트로 보내기 실패: {e} (이후 보내지 않음)");
            self.dead.set(true);
        }
    }
}

impl Drop for HostConn {
    fn drop(&mut self) {
        unsafe {
            closesocket(self.sock);
            CloseHandle(self.process);
            if self.marker != 0 {
                UnmapViewOfFile(MEMORY_MAPPED_VIEW_ADDRESS { Value: self.marker as *mut c_void });
            }
        }
    }
}

struct SockIo(SOCKET);

impl SockIo {
    fn write_all_msg(&self, m: &ToHost) -> std::io::Result<()> {
        use std::io::Write;
        let mut s = SockIo(self.0);
        s.write_all(&m.encode())
    }
}

impl std::io::Read for SockIo {
    fn read(&mut self, buf: &mut [u8]) -> std::io::Result<usize> {
        let n = unsafe { recv(self.0, buf.as_mut_ptr(), buf.len().min(i32::MAX as usize) as i32, 0) };
        if n < 0 {
            return Err(std::io::Error::other(format!("recv {}", unsafe { WSAGetLastError() })));
        }
        Ok(n as usize)
    }
}

impl std::io::Write for SockIo {
    fn write(&mut self, buf: &[u8]) -> std::io::Result<usize> {
        let n = unsafe { send(self.0, buf.as_ptr(), buf.len().min(i32::MAX as usize) as i32, 0) };
        if n < 0 {
            return Err(std::io::Error::other(format!("send {}", unsafe { WSAGetLastError() })));
        }
        Ok(n as usize)
    }
    fn flush(&mut self) -> std::io::Result<()> {
        Ok(())
    }
}

#[repr(C)]
struct SockaddrUn {
    family: u16,
    path: [u8; 108],
}

/// Windows 경로 → 유닉스 경로 (Wine 의 wine_get_unix_file_name)
pub fn unix_path(win: &str) -> Option<String> {
    // Wine 에서 cdecl 로 내보낸다 (32비트에서 stdcall 로 부르면 스택이 어긋난다)
    type F = unsafe extern "C" fn(*const u16) -> *mut u8;
    unsafe {
        let k = GetModuleHandleW(wide("kernel32").as_ptr());
        let f: F = std::mem::transmute(GetProcAddress(k, c"wine_get_unix_file_name".as_ptr() as _)?);
        let p = f(wide(win).as_ptr());
        if p.is_null() {
            return None;
        }
        let s = std::ffi::CStr::from_ptr(p as _).to_string_lossy().into_owned();
        HeapFree(GetProcessHeap(), 0, p as _);
        Some(s)
    }
}

/// 이 prefix 의 드라이브 문자 → 유닉스 경로 (처음 쓸 때 한 번 만든다)
pub fn drive_map() -> &'static [(char, String)] {
    static MAP: std::sync::OnceLock<Vec<(char, String)>> = std::sync::OnceLock::new();
    MAP.get_or_init(|| {
        let mask = unsafe { windows_sys::Win32::Storage::FileSystem::GetLogicalDrives() };
        (0..26u8)
            .filter(|i| mask & (1 << i) != 0)
            .filter_map(|i| {
                let l = (b'A' + i) as char;
                unix_path(&format!("{l}:\\")).map(|p| (l, p))
            })
            .collect()
    })
}

/// 앱 URI → 엔진 URI (윈도 파일 URL 만 바뀐다)
pub fn uri_to_engine(uri: &str) -> String {
    wv_proto::conv::win_file_uri_to_unix(uri, drive_map()).unwrap_or_else(|| uri.to_string())
}

/// 엔진 URI → 앱 URI (유닉스 파일 URL 만 바뀐다)
pub fn uri_to_app(uri: &str) -> String {
    wv_proto::conv::unix_file_uri_to_win(uri, drive_map()).unwrap_or_else(|| uri.to_string())
}

/// 유닉스 경로 → Wine 의 Z: 경로
pub fn z_path(unix: &str) -> String {
    format!("Z:{}", unix.replace('/', "\\"))
}

/// 호스트 실행 파일 (유닉스 경로)
fn host_binary() -> Option<String> {
    if let Ok(p) = std::env::var("WM_WEBVIEW_HOST") {
        return Some(p);
    }
    // 이 DLL 옆의 wm-webview-host.path
    unsafe {
        let mut h = std::ptr::null_mut();
        GetModuleHandleExW(
            GET_MODULE_HANDLE_EX_FLAG_FROM_ADDRESS | GET_MODULE_HANDLE_EX_FLAG_UNCHANGED_REFCOUNT,
            host_binary as *const () as *const u16,
            &mut h,
        );
        let mut buf = [0u16; 1024];
        let n = GetModuleFileNameW(h, buf.as_mut_ptr(), buf.len() as u32) as usize;
        let dll = String::from_utf16_lossy(&buf[..n]);
        let dir = dll.rsplit_once('\\')?.0;
        let s = std::fs::read_to_string(format!("{dir}\\wm-webview-host.path")).ok()?;
        Some(s.trim().to_string())
    }
}

/// 호스트를 띄우고 연결한다 (작업 스레드에서 부른다). 실패하면 None.
/// `ui_hwnd`: 받은 메시지를 넘길 UI 스레드의 디스패치 창
pub fn start(user_data_folder: &str, user_agent: &str, language: &str, args: &str, ui_hwnd: HWND) -> Option<HostConn> {
    let Some(bin) = host_binary() else {
        wvlog!("호스트 경로 없음 (WM_WEBVIEW_HOST 나 wm-webview-host.path) → 엔진 없이 동작");
        return None;
    };
    let data_win = format!("{}\\EBWebView-wm", user_data_folder.trim_end_matches('\\'));
    let _ = std::fs::create_dir_all(&data_win);
    let data = unix_path(&data_win)?;
    let runtime_dir = std::env::var("XDG_RUNTIME_DIR").unwrap_or_else(|_| "/tmp".into());
    let id = NEXT_CONN.fetch_add(1, Ordering::Relaxed);
    let sock_path = format!("{runtime_dir}/wm-webview-{}-{id}.sock", std::process::id());

    // 실행
    let (process, pid): (HANDLE, u32);
    let mut cmd = wide(&format!("\"{}\" \"{sock_path}\" \"{data}\"", z_path(&bin)));
    unsafe {
        let si = STARTUPINFOW { cb: std::mem::size_of::<STARTUPINFOW>() as u32, ..std::mem::zeroed() };
        let mut pi: PROCESS_INFORMATION = std::mem::zeroed();
        let ok = CreateProcessW(
            std::ptr::null(),
            cmd.as_mut_ptr(),
            std::ptr::null(),
            std::ptr::null(),
            0,
            0,
            std::ptr::null(),
            std::ptr::null(),
            &si,
            &mut pi,
        );
        if ok == 0 {
            wvlog!("호스트 실행 실패 {bin}: {}", GetLastError());
            return None;
        }
        CloseHandle(pi.hThread);
        process = pi.hProcess;
        pid = pi.dwProcessId;
    }
    wvlog!("호스트 실행 {bin} (소켓 {sock_path})");

    // 연결 (최대 10초)
    let sock = unsafe {
        let mut wsa: WSADATA = std::mem::zeroed();
        WSAStartup(0x202, &mut wsa);
        let win = z_path(&sock_path);
        let mut addr = SockaddrUn { family: AF_UNIX, path: [0; 108] };
        if win.len() >= addr.path.len() {
            wvlog!("소켓 경로가 너무 김 {win}");
            return None;
        }
        addr.path[..win.len()].copy_from_slice(win.as_bytes());
        let mut connected = None;
        for _ in 0..200 {
            let s = socket(AF_UNIX as i32, SOCK_STREAM, 0);
            if s == INVALID_SOCKET {
                wvlog!("socket 실패 {}", WSAGetLastError());
                return None;
            }
            if connect(s, &addr as *const _ as *const SOCKADDR, std::mem::size_of::<SockaddrUn>() as i32) == 0 {
                connected = Some(s);
                break;
            }
            closesocket(s);
            Sleep(50);
        }
        connected.or_else(|| {
            wvlog!("호스트에 연결 못 함");
            None
        })?
    };

    // 호스트가 앱(이 프로세스)의 리눅스 PID 를 찾을 수 있게 표시 파일을 매핑해 둔다 (호스트는 앱이 끝나면 같이 끝난다).
    // 파일 열기·소켓은 wineserver 가 대신 하지만 매핑은 이 프로세스 주소 공간에 생겨 /proc/<pid>/maps 에 보인다
    let marker = map_marker(&format!("{sock_path}.app"));
    let conn = HostConn { id, sock, next_view: Cell::new(1), dead: Cell::new(false), process, pid, marker };
    conn.send(ToHost::Hello {
        version: VERSION,
        user_agent: user_agent.into(),
        language: language.into(),
        args: args.into(),
    });
    match ToClient::read_from(&mut SockIo(sock)) {
        Ok(ToClient::Ready { version, engine }) => wvlog!("호스트 준비 v{version} {engine}"),
        other => {
            wvlog!("호스트 첫 답이 Ready 가 아님: {other:?}");
            return None;
        }
    }

    // 읽기 스레드
    let hwnd = ui_hwnd as usize;
    std::thread::spawn(move || {
        let mut io = SockIo(sock);
        loop {
            match ToClient::read_from(&mut io) {
                Ok(m) => ui::post_to(hwnd as HWND, move || crate::webview::on_host(id, m)),
                Err(e) => {
                    wvlog!("호스트 연결 끝: {e}");
                    ui::post_to(hwnd as HWND, move || crate::webview::on_host_lost(id));
                    return;
                }
            }
        }
    });
    Some(conn)
}

/// 표시 파일을 읽기 전용으로 매핑하고 매핑 주소를 돌려준다 (실패하면 0: 앱 감시만 빠진다)
fn map_marker(unix: &str) -> usize {
    unsafe {
        let path = wide(&z_path(unix));
        let f = CreateFileW(path.as_ptr(), GENERIC_READ, FILE_SHARE_READ | FILE_SHARE_WRITE | FILE_SHARE_DELETE, std::ptr::null(), OPEN_EXISTING, 0, std::ptr::null_mut());
        if f == INVALID_HANDLE_VALUE {
            wvlog!("표시 파일 열기 실패 {unix}");
            return 0;
        }
        let m = CreateFileMappingW(f, std::ptr::null(), PAGE_READONLY, 0, 0, std::ptr::null());
        CloseHandle(f);
        if m.is_null() {
            return 0;
        }
        let v = MapViewOfFile(m, FILE_MAP_READ, 0, 0, 0);
        CloseHandle(m);
        v.Value as usize
    }
}
