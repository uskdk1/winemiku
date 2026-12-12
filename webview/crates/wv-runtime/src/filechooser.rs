//! `<input type=file>`: Windows 파일 열기 대화 상자를 띄워 고른 파일을 유닉스 경로로 돌려준다
//! (엔진은 리눅스 쪽이라 유닉스 경로가 필요하다). WebView2 에는 이것을 바꾸는 API 가 없어 늘 기본 동작.

use windows_sys::Win32::Foundation::HWND;
use windows_sys::Win32::UI::Controls::Dialogs::*;
use wv_com::strings::wide;

/// 대화 상자를 띄우고 고른 파일들의 유닉스 경로를 돌려준다 (취소면 빈 목록).
/// 끝날 때까지 이 스레드의 메시지 루프가 돈다
pub fn choose(owner: HWND, multiple: bool, accept: &str) -> Vec<String> {
    let accept: Vec<String> = accept.lines().map(str::to_string).collect();
    // 필터: "이름\0패턴\0...\0\0"
    let mut filter: Vec<u16> = Vec::new();
    for (name, pat) in wv_proto::conv::file_filters(&accept) {
        filter.extend(name.encode_utf16());
        filter.push(0);
        filter.extend(pat.encode_utf16());
        filter.push(0);
    }
    filter.push(0);
    let mut buf = vec![0u16; 64 * 1024];
    let title = wide(if multiple { "파일 선택 (여러 개)" } else { "파일 선택" });
    let mut ofn: OPENFILENAMEW = unsafe { std::mem::zeroed() };
    ofn.lStructSize = std::mem::size_of::<OPENFILENAMEW>() as u32;
    ofn.hwndOwner = owner;
    ofn.lpstrFilter = filter.as_ptr();
    ofn.nFilterIndex = 1;
    ofn.lpstrFile = buf.as_mut_ptr();
    ofn.nMaxFile = buf.len() as u32;
    ofn.lpstrTitle = title.as_ptr();
    ofn.Flags = OFN_EXPLORER | OFN_FILEMUSTEXIST | OFN_PATHMUSTEXIST | OFN_HIDEREADONLY | OFN_NOCHANGEDIR;
    if multiple {
        ofn.Flags |= OFN_ALLOWMULTISELECT;
    }
    if unsafe { GetOpenFileNameW(&mut ofn) } == 0 {
        return Vec::new();
    }
    split_result(&buf)
        .into_iter()
        .filter_map(|p| crate::host::unix_path(&p))
        .collect()
}

/// 결과 버퍼: 하나면 "전체 경로\0\0", 여럿이면 "폴더\0이름1\0이름2\0\0"
fn split_result(buf: &[u16]) -> Vec<String> {
    let parts: Vec<String> = buf.split(|&c| c == 0).take_while(|s| !s.is_empty()).map(String::from_utf16_lossy).collect();
    match parts.as_slice() {
        [] => Vec::new(),
        [one] => vec![one.clone()],
        [dir, names @ ..] => names.iter().map(|n| format!("{}\\{n}", dir.trim_end_matches('\\'))).collect(),
    }
}
