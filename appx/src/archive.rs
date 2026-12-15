//! MSIX/AppX 는 zip(OPC) 이다. 항목 이름은 퍼센트 인코딩되어 있다 (`Assets/My%20Logo.png`).

use std::fs::{self, File};
use std::io::{self, Read, Seek, Write};
use std::path::{Path, PathBuf};

use zip::ZipArchive;

/// 설치 폴더에 두지 않는 OPC 부속 파일
const SKIP: &[&str] = &["[Content_Types].xml"];

fn percent_decode(s: &str) -> Option<String> {
    let bytes = s.as_bytes();
    let mut out = Vec::with_capacity(bytes.len());
    let mut i = 0;
    while i < bytes.len() {
        if bytes[i] == b'%' {
            let hex = std::str::from_utf8(bytes.get(i + 1..i + 3)?).ok()?;
            out.push(u8::from_str_radix(hex, 16).ok()?);
            i += 3;
        } else {
            out.push(bytes[i]);
            i += 1;
        }
    }
    String::from_utf8(out).ok()
}

/// zip 항목 이름 → 대상 폴더 아래 상대 경로. 폴더 밖을 가리키거나 이상한 이름이면 None.
pub fn safe_relative_path(entry_name: &str) -> Option<PathBuf> {
    let decoded = percent_decode(entry_name)?;
    let mut path = PathBuf::new();
    for comp in decoded.split(['/', '\\']) {
        if comp.is_empty() {
            continue;
        }
        if comp == "." || comp == ".." || comp.contains(':') || comp.contains('\0') {
            return None;
        }
        path.push(comp);
    }
    if path.as_os_str().is_empty() {
        None
    } else {
        Some(path)
    }
}

pub fn open(path: &Path) -> io::Result<ZipArchive<File>> {
    ZipArchive::new(File::open(path)?).map_err(io::Error::other)
}

/// 이름으로 항목 하나를 문자열로 읽는다 (매니페스트). 없으면 Ok(None).
pub fn read_text<R: Read + Seek>(zip: &mut ZipArchive<R>, name: &str) -> io::Result<Option<String>> {
    let mut entry = match zip.by_name(name) {
        Ok(e) => e,
        Err(zip::result::ZipError::FileNotFound) => return Ok(None),
        Err(e) => return Err(io::Error::other(e)),
    };
    let mut s = String::new();
    entry.read_to_string(&mut s)?;
    // UTF-8 BOM
    Ok(Some(s.trim_start_matches('\u{feff}').to_string()))
}

/// 번들 안의 패키지 파일 하나를 `dest` 로 꺼낸다
pub fn extract_entry<R: Read + Seek>(zip: &mut ZipArchive<R>, name: &str, dest: &Path) -> io::Result<()> {
    let mut entry = zip.by_name(name).map_err(|e| io::Error::other(format!("{name}: {e}")))?;
    let mut out = File::create(dest)?;
    io::copy(&mut entry, &mut out)?;
    out.flush()
}

/// 모든 항목을 `dest` 아래로 푼다. 이상한 이름의 항목이 하나라도 있으면 실패한다.
pub fn extract_all<R: Read + Seek>(zip: &mut ZipArchive<R>, dest: &Path) -> io::Result<usize> {
    let mut count = 0;
    for i in 0..zip.len() {
        let mut entry = zip.by_index(i).map_err(io::Error::other)?;
        let raw = entry.name().to_string();
        if SKIP.contains(&raw.as_str()) {
            continue;
        }
        let rel = safe_relative_path(&raw)
            .ok_or_else(|| io::Error::new(io::ErrorKind::InvalidData, format!("안전하지 않은 항목 이름: {raw}")))?;
        let target = dest.join(&rel);
        if entry.is_dir() {
            fs::create_dir_all(&target)?;
            continue;
        }
        if let Some(parent) = target.parent() {
            fs::create_dir_all(parent)?;
        }
        let mut out = File::create(&target)?;
        io::copy(&mut entry, &mut out)?;
        count += 1;
    }
    Ok(count)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn decodes_and_rejects() {
        assert_eq!(safe_relative_path("Assets/My%20Logo.png"), Some(PathBuf::from("Assets/My Logo.png")));
        assert_eq!(safe_relative_path("%ED%95%9C.txt"), Some(PathBuf::from("한.txt")));
        assert_eq!(safe_relative_path("a\\b.dll"), Some(PathBuf::from("a/b.dll")));
        assert_eq!(safe_relative_path("../evil"), None);
        assert_eq!(safe_relative_path("a/%2E%2E/evil"), None);
        assert_eq!(safe_relative_path("C:/x"), None);
        assert_eq!(safe_relative_path("bad%zz"), None);
        assert_eq!(safe_relative_path("/"), None);
    }
}
