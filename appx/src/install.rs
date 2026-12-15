//! prefix 에 패키지를 풀고 레지스트리 항목을 만든다.
//!
//! 설치 폴더: `<prefix>/drive_c/Program Files/WindowsApps/<FullName>`. 먼저 같은 폴더 안의
//! 임시 폴더에 다 푼 뒤 이름을 바꿔서, 중간에 실패해도 반쯤 풀린 패키지가 남지 않게 한다.

use std::fs;
use std::io;
use std::path::{Path, PathBuf};

use crate::archive;
use crate::bundle;
use crate::manifest::{self, Dependency, Manifest};
use crate::registry::{self, RegFile};

pub type Result<T> = std::result::Result<T, Box<dyn std::error::Error>>;

const MANIFEST: &str = "AppxManifest.xml";
const BUNDLE_MANIFEST: &str = "AppxMetadata/AppxBundleManifest.xml";

pub struct Options {
    pub prefix: PathBuf,
    /// resource 패키지를 고를 언어 (`ko-KR` 등)
    pub languages: Vec<String>,
    /// 같은 full name 이 이미 있으면 지우고 다시 푼다
    pub force: bool,
}

#[derive(Debug)]
pub struct Installed {
    pub manifest: Manifest,
    pub dir: PathBuf,
    /// 이미 있어서 파일은 그대로 두었다
    pub existed: bool,
}

pub fn windows_apps(prefix: &Path) -> PathBuf {
    prefix.join("drive_c").join("Program Files").join("WindowsApps")
}

fn temp_name(dir: &Path, what: &str) -> PathBuf {
    dir.join(format!(".wm-appx-{}-{what}", std::process::id()))
}

/// `.msix/.appx/.msixbundle/.appxbundle` 하나를 설치하고 `.reg` 에 등록 내용을 더한다
pub fn install(file: &Path, opts: &Options, reg: &mut RegFile) -> Result<Vec<Installed>> {
    let apps_dir = windows_apps(&opts.prefix);
    fs::create_dir_all(&apps_dir)?;
    let mut zip = archive::open(file).map_err(|e| format!("{}: {e}", file.display()))?;

    let Some(bundle_xml) = archive::read_text(&mut zip, BUNDLE_MANIFEST)? else {
        return Ok(vec![install_package(file, opts, reg)?]);
    };
    let bundle = bundle::parse(&bundle_xml)?;
    let mut out = Vec::new();
    for (n, pkg) in bundle::select(&bundle, &opts.languages)?.into_iter().enumerate() {
        let tmp = temp_name(&apps_dir, &format!("{n}.msix"));
        let result = archive::extract_entry(&mut zip, &pkg.file_name, &tmp)
            .map_err(Into::into)
            .and_then(|()| install_package(&tmp, opts, reg));
        let _ = fs::remove_file(&tmp);
        out.push(result.map_err(|e| format!("{}: {e}", pkg.file_name))?);
    }
    Ok(out)
}

fn install_package(file: &Path, opts: &Options, reg: &mut RegFile) -> Result<Installed> {
    let mut zip = archive::open(file)?;
    let xml = archive::read_text(&mut zip, MANIFEST)?.ok_or("AppxManifest.xml 이 없음 (MSIX/AppX 패키지가 아님)")?;
    let manifest = manifest::parse(&xml)?;
    let full = manifest.id.full_name();
    let apps_dir = windows_apps(&opts.prefix);
    let dir = apps_dir.join(&full);

    let existed = dir.exists();
    if !existed || opts.force {
        let staging = temp_name(&apps_dir, &full);
        if staging.exists() {
            fs::remove_dir_all(&staging)?;
        }
        if let Err(e) = archive::extract_all(&mut zip, &staging) {
            let _ = fs::remove_dir_all(&staging);
            return Err(e.into());
        }
        if dir.exists() {
            fs::remove_dir_all(&dir)?;
        }
        fs::rename(&staging, &dir)?;
    }
    registry::register(reg, &manifest);
    Ok(Installed { manifest, dir, existed: existed && !opts.force })
}

/// prefix 에 풀려 있는 패키지 전부 (설치 폴더의 매니페스트를 읽는다)
pub fn installed(prefix: &Path) -> io::Result<Vec<Manifest>> {
    let dir = windows_apps(prefix);
    let mut out = Vec::new();
    let Ok(entries) = fs::read_dir(&dir) else { return Ok(out) };
    for entry in entries {
        let path = entry?.path();
        if path.file_name().and_then(|n| n.to_str()).is_some_and(|n| n.starts_with('.')) {
            continue;
        }
        let Ok(xml) = fs::read_to_string(path.join(MANIFEST)) else { continue };
        if let Ok(m) = manifest::parse(xml.trim_start_matches('\u{feff}')) {
            out.push(m);
        }
    }
    out.sort_by_key(|m| m.id.full_name());
    Ok(out)
}

/// 아직 설치되지 않은 의존 패키지 (가족이 없거나 버전이 낮다)
pub fn missing_dependencies<'a>(m: &'a Manifest, installed: &[Manifest]) -> Vec<&'a Dependency> {
    m.dependencies
        .iter()
        .filter(|d| {
            let family = d.family_name();
            !installed.iter().any(|i| {
                i.id.family_name() == family && i.id.version >= d.min_version && i.id.arch.host_rank().is_some()
            })
        })
        .collect()
}

/// full name 으로 패키지를 지우고 레지스트리 삭제 항목을 더한다
pub fn remove(prefix: &Path, full_name: &str, reg: &mut RegFile) -> Result<()> {
    if full_name.is_empty() || full_name.contains(['/', '\\']) || full_name.starts_with('.') {
        return Err(format!("full name 이 이상함: {full_name}").into());
    }
    let dir = windows_apps(prefix).join(full_name);
    let xml = fs::read_to_string(dir.join(MANIFEST)).map_err(|e| format!("{}: {e}", dir.display()))?;
    let m = manifest::parse(xml.trim_start_matches('\u{feff}'))?;
    if m.id.full_name() != full_name {
        return Err(format!("폴더 이름과 매니페스트가 다름: {full_name} / {}", m.id.full_name()).into());
    }
    fs::remove_dir_all(&dir)?;
    registry::unregister(reg, full_name, &m.id.family_name());
    Ok(())
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::io::Write;
    use zip::write::SimpleFileOptions;

    const MANIFEST_XML: &str = r#"<Package xmlns="http://schemas.microsoft.com/appx/manifest/foundation/windows10">
  <Identity Name="T.App" Publisher="CN=T" Version="1.0.0.0" ProcessorArchitecture="x64"/>
  <Dependencies><PackageDependency Name="T.Framework" Publisher="CN=T" MinVersion="2.0.0.0"/></Dependencies>
  <Applications><Application Id="App" Executable="t.exe" EntryPoint="Windows.FullTrustApplication"/></Applications>
</Package>"#;

    fn scratch(name: &str) -> PathBuf {
        let dir = std::env::temp_dir().join(format!("wm-appx-test-{}-{name}", std::process::id()));
        let _ = fs::remove_dir_all(&dir);
        fs::create_dir_all(&dir).unwrap();
        dir
    }

    fn make_zip(path: &Path, entries: &[(&str, &[u8])]) {
        let mut w = zip::ZipWriter::new(fs::File::create(path).unwrap());
        for (name, data) in entries {
            w.start_file(*name, SimpleFileOptions::default()).unwrap();
            w.write_all(data).unwrap();
        }
        w.finish().unwrap();
    }

    #[test]
    fn installs_lists_and_removes() {
        let dir = scratch("install");
        let msix = dir.join("t.msix");
        make_zip(
            &msix,
            &[
                ("[Content_Types].xml", b"<Types/>"),
                ("AppxManifest.xml", MANIFEST_XML.as_bytes()),
                ("t.exe", b"MZ"),
                ("Assets/My%20Logo.png", b"png"),
            ],
        );
        let prefix = dir.join("prefix");
        let opts = Options { prefix: prefix.clone(), languages: vec![], force: false };
        let mut reg = RegFile::default();
        let done = install(&msix, &opts, &mut reg).unwrap();
        assert_eq!(done.len(), 1);
        let full = done[0].manifest.id.full_name();
        let root = windows_apps(&prefix).join(&full);
        assert!(root.join("t.exe").is_file());
        assert!(root.join("Assets/My Logo.png").is_file());
        assert!(!root.join("[Content_Types].xml").exists());
        assert!(reg.text().contains(&full));

        let list = installed(&prefix).unwrap();
        assert_eq!(list.len(), 1);
        let missing = missing_dependencies(&list[0], &list);
        assert_eq!(missing.len(), 1);
        assert_eq!(missing[0].name, "T.Framework");

        // 다시 깔면 파일은 그대로
        let again = install(&msix, &opts, &mut RegFile::default()).unwrap();
        assert!(again[0].existed);

        let mut reg = RegFile::default();
        remove(&prefix, &full, &mut reg).unwrap();
        assert!(!root.exists());
        assert!(reg.text().contains(&format!("[-{}\\Packages\\{full}]", registry::REPOSITORY)));
        assert!(remove(&prefix, "../x", &mut RegFile::default()).is_err());
        fs::remove_dir_all(&dir).unwrap();
    }

    #[test]
    fn installs_bundle() {
        let dir = scratch("bundle");
        let inner = dir.join("inner.msix");
        make_zip(&inner, &[("AppxManifest.xml", MANIFEST_XML.as_bytes()), ("t.exe", b"MZ")]);
        let inner_bytes = fs::read(&inner).unwrap();
        let bundle_xml = r#"<Bundle xmlns="http://schemas.microsoft.com/appx/2013/bundle">
  <Identity Name="T.App" Publisher="CN=T" Version="1.0.0.0"/>
  <Packages>
    <Package Type="application" Architecture="arm64" FileName="arm.msix"/>
    <Package Type="application" Architecture="x64" FileName="T_x64.msix"/>
  </Packages>
</Bundle>"#;
        let bundle = dir.join("t.msixbundle");
        make_zip(&bundle, &[(BUNDLE_MANIFEST, bundle_xml.as_bytes()), ("T_x64.msix", &inner_bytes)]);
        let prefix = dir.join("prefix");
        let opts = Options { prefix: prefix.clone(), languages: vec![], force: false };
        let done = install(&bundle, &opts, &mut RegFile::default()).unwrap();
        assert_eq!(done.len(), 1);
        assert!(done[0].dir.join("t.exe").is_file());
        // 임시 파일이 남지 않는다
        let leftovers: Vec<_> = fs::read_dir(windows_apps(&prefix)).unwrap().filter_map(|e| e.ok()).filter(|e| e.file_name().to_string_lossy().starts_with('.')).collect();
        assert!(leftovers.is_empty());
        fs::remove_dir_all(&dir).unwrap();
    }
}
