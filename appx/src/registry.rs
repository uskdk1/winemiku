//! 설치한 패키지를 Wine 레지스트리에 알리는 `.reg` 를 만든다 (`regedit /S` 로 가져온다).
//!
//! 자리는 Windows 와 같은 이름을 쓴다. Windows 는 실제 상태를 StateRepository DB 에 두지만,
//! Wine 쪽 패키지 API 패치는 이 키만 읽는다.
//!
//! ```text
//! HKCU\Software\Classes\Local Settings\Software\Microsoft\Windows\CurrentVersion\AppModel\Repository
//!   Packages\<FullName>             PackageID, PackageRootFolder, DisplayName, Family, Version, ...
//!   Packages\<FullName>\<AppId>     Executable, EntryPoint, DisplayName, AppUserModelID, ...
//!   Families\<Family>\<FullName>    (빈 키: 가족의 설치된 버전 목록)
//! HKCU\Software\Classes\ActivatableClasses\Package\<FullName>
//!   ActivatableClassId\<ClassId>    DllPath | Server, Threading, ActivationType
//!   Server\<ServerName>             ExePath
//! ```

use crate::manifest::{ClassServer, Manifest};

pub const REPOSITORY: &str = "HKEY_CURRENT_USER\\Software\\Classes\\Local Settings\\Software\\Microsoft\\Windows\\CurrentVersion\\AppModel\\Repository";
pub const CLASSES: &str = "HKEY_CURRENT_USER\\Software\\Classes\\ActivatableClasses\\Package";
/// prefix 안의 설치 폴더 (Windows 경로)
pub const WINDOWS_APPS: &str = "C:\\Program Files\\WindowsApps";

#[derive(Default)]
pub struct RegFile {
    lines: Vec<String>,
}

fn escape(s: &str) -> String {
    s.replace('\\', "\\\\").replace('"', "\\\"")
}

impl RegFile {
    pub fn key(&mut self, path: &str) -> &mut Self {
        if !self.lines.is_empty() {
            self.lines.push(String::new());
        }
        self.lines.push(format!("[{path}]"));
        self
    }

    pub fn delete_key(&mut self, path: &str) -> &mut Self {
        if !self.lines.is_empty() {
            self.lines.push(String::new());
        }
        self.lines.push(format!("[-{path}]"));
        self
    }

    pub fn sz(&mut self, name: &str, value: &str) -> &mut Self {
        self.lines.push(format!("\"{}\"=\"{}\"", escape(name), escape(value)));
        self
    }

    pub fn dword(&mut self, name: &str, value: u32) -> &mut Self {
        self.lines.push(format!("\"{}\"=dword:{value:08x}", escape(name)));
        self
    }

    pub fn multi_sz(&mut self, name: &str, values: &[String]) -> &mut Self {
        let mut data: Vec<u8> = Vec::new();
        for v in values {
            data.extend(v.encode_utf16().flat_map(u16::to_le_bytes));
            data.extend([0, 0]);
        }
        data.extend([0, 0]);
        let hex: Vec<String> = data.iter().map(|b| format!("{b:02x}")).collect();
        self.lines.push(format!("\"{}\"=hex(7):{}", escape(name), hex.join(",")));
        self
    }

    /// regedit 가 읽는 형식: UTF-16LE + BOM, CRLF
    pub fn to_bytes(&self) -> Vec<u8> {
        let text = std::iter::once("Windows Registry Editor Version 5.00")
            .chain(std::iter::once(""))
            .chain(self.lines.iter().map(String::as_str))
            .chain(std::iter::once(""))
            .collect::<Vec<_>>()
            .join("\r\n");
        let mut out = vec![0xff, 0xfe];
        out.extend(text.encode_utf16().flat_map(u16::to_le_bytes));
        out
    }

    pub fn text(&self) -> String {
        self.lines.join("\n")
    }
}

pub fn package_root(full_name: &str) -> String {
    format!("{WINDOWS_APPS}\\{full_name}")
}

/// 패키지 안 상대 경로(매니페스트의 `a\b.dll`) → 설치 폴더 기준 Windows 경로
fn in_package(root: &str, rel: &str) -> String {
    format!("{root}\\{}", rel.replace('/', "\\"))
}

pub fn register(reg: &mut RegFile, m: &Manifest) {
    let full = m.id.full_name();
    let family = m.id.family_name();
    let root = package_root(&full);
    let pkg_key = format!("{REPOSITORY}\\Packages\\{full}");

    reg.key(&pkg_key)
        .sz("PackageID", &full)
        .sz("PackageRootFolder", &root)
        .sz("Family", &family)
        .sz("Name", &m.id.name)
        .sz("Publisher", &m.id.publisher)
        .sz("Version", &m.id.version.to_string())
        .sz("Architecture", m.id.arch.as_str())
        .sz("ResourceId", &m.id.resource_id)
        .dword("IsFramework", m.framework as u32)
        .dword("IsResource", (m.resource_package || !m.id.resource_id.is_empty()) as u32);
    if let Some(v) = &m.display_name {
        reg.sz("DisplayName", v);
    }
    if let Some(v) = &m.publisher_display_name {
        reg.sz("PublisherDisplayName", v);
    }
    if let Some(v) = &m.logo {
        reg.sz("Logo", &in_package(&root, v));
    }
    // 의존 패키지는 설치 때가 아니라 실행 때 가족에서 가장 높은 버전으로 고른다: "<Family> <MinVersion>"
    let deps: Vec<String> = m.dependencies.iter().map(|d| format!("{} {}", d.family_name(), d.min_version)).collect();
    reg.multi_sz("Dependencies", &deps);
    reg.multi_sz("Capabilities", &m.capabilities);

    for app in &m.applications {
        reg.key(&format!("{pkg_key}\\{}", app.id)).sz("AppUserModelID", &format!("{family}!{}", app.id));
        if let Some(v) = &app.executable {
            reg.sz("Executable", &in_package(&root, v));
        }
        if let Some(v) = &app.entry_point {
            reg.sz("EntryPoint", v);
        }
        if let Some(v) = &app.display_name {
            reg.sz("DisplayName", v);
        }
        if let Some(v) = &app.logo {
            reg.sz("Logo", &in_package(&root, v));
        }
        reg.multi_sz("ExecutionAliases", &app.execution_aliases);
    }

    reg.key(&format!("{REPOSITORY}\\Families\\{family}\\{full}"));

    for class in &m.activatable_classes {
        let key = format!("{CLASSES}\\{full}\\ActivatableClassId\\{}", class.class_id);
        match &class.server {
            ClassServer::InProcess { path, threading } => {
                reg.key(&key)
                    .sz("DllPath", &in_package(&root, path))
                    .dword("Threading", threading.reg_value())
                    .dword("ActivationType", 0);
            }
            ClassServer::OutOfProcess { server_name, path } => {
                reg.key(&key).sz("Server", server_name).dword("ActivationType", 1);
                reg.key(&format!("{CLASSES}\\{full}\\Server\\{server_name}")).sz("ExePath", &in_package(&root, path));
            }
        }
    }
}

pub fn unregister(reg: &mut RegFile, full_name: &str, family: &str) {
    reg.delete_key(&format!("{REPOSITORY}\\Packages\\{full_name}"));
    reg.delete_key(&format!("{REPOSITORY}\\Families\\{family}\\{full_name}"));
    reg.delete_key(&format!("{CLASSES}\\{full_name}"));
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn escapes_and_encodes() {
        let mut r = RegFile::default();
        r.key("HKEY_CURRENT_USER\\X").sz("P", "C:\\a \"b\"").dword("D", 10).multi_sz("M", &["A".into()]);
        assert_eq!(
            r.text(),
            "[HKEY_CURRENT_USER\\X]\n\"P\"=\"C:\\\\a \\\"b\\\"\"\n\"D\"=dword:0000000a\n\"M\"=hex(7):41,00,00,00,00,00"
        );
        let bytes = r.to_bytes();
        assert_eq!(&bytes[..4], &[0xff, 0xfe, b'W', 0]);
    }

    #[test]
    fn registers_package() {
        let xml = r#"<Package xmlns="http://schemas.microsoft.com/appx/manifest/foundation/windows10">
  <Identity Name="T.App" Publisher="CN=T" Version="1.2.3.4" ProcessorArchitecture="x64"/>
  <Applications><Application Id="App" Executable="bin/t.exe" EntryPoint="Windows.FullTrustApplication"/></Applications>
  <Extensions><Extension Category="windows.activatableClass.inProcessServer"><InProcessServer>
    <Path>ui.dll</Path><ActivatableClass ActivatableClassId="T.Page" ThreadingModel="STA"/>
  </InProcessServer></Extension></Extensions>
</Package>"#;
        let m = crate::manifest::parse(xml).unwrap();
        let full = m.id.full_name();
        let mut r = RegFile::default();
        register(&mut r, &m);
        let t = r.text();
        assert!(t.contains(&format!("\"PackageRootFolder\"=\"C:\\\\Program Files\\\\WindowsApps\\\\{full}\"")));
        assert!(t.contains(&format!("\"Executable\"=\"C:\\\\Program Files\\\\WindowsApps\\\\{full}\\\\bin\\\\t.exe\"")));
        assert!(t.contains(&format!("\"AppUserModelID\"=\"{}!App\"", m.id.family_name())));
        assert!(t.contains(&format!("[{CLASSES}\\{full}\\ActivatableClassId\\T.Page]")));
        assert!(t.contains("\"Threading\"=dword:00000001"));
    }
}
