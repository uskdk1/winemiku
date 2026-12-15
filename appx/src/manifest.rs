//! `AppxManifest.xml` 에서 설치와 실행에 필요한 것만 읽는다.
//!
//! 요소는 이름공간 접두어(uap, uap3, desktop, rescap ...)가 매니페스트 버전마다 달라서
//! 로컬 이름으로 찾는다. `ms-resource:` 로 시작하는 표시 이름은 resources.pri 를 읽어야 풀리므로
//! 여기서는 그대로 둔다.

use crate::identity::{Arch, PackageId, Version};

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Dependency {
    pub name: String,
    pub publisher: String,
    pub min_version: Version,
}

impl Dependency {
    pub fn family_name(&self) -> String {
        crate::identity::family_name(&self.name, &self.publisher)
    }
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Threading {
    Both,
    Sta,
    Mta,
}

impl Threading {
    fn parse(s: &str) -> Threading {
        match s.to_ascii_lowercase().as_str() {
            "sta" => Threading::Sta,
            "mta" => Threading::Mta,
            _ => Threading::Both,
        }
    }

    /// Windows 의 ActivatableClasses 레지스트리 값 (0 both, 1 STA, 2 MTA)
    pub fn reg_value(self) -> u32 {
        match self {
            Threading::Both => 0,
            Threading::Sta => 1,
            Threading::Mta => 2,
        }
    }
}

/// 패키지 안의 WinRT 클래스 서버
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum ClassServer {
    InProcess { path: String, threading: Threading },
    OutOfProcess { server_name: String, path: String },
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct ActivatableClass {
    pub class_id: String,
    pub server: ClassServer,
}

#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub struct Application {
    pub id: String,
    pub executable: Option<String>,
    /// UWP 는 `App` 같은 클래스 이름, Win32 를 싼 앱은 `Windows.FullTrustApplication`
    pub entry_point: Option<String>,
    pub display_name: Option<String>,
    pub logo: Option<String>,
    pub execution_aliases: Vec<String>,
}

impl Application {
    pub fn is_full_trust(&self) -> bool {
        self.entry_point.as_deref() == Some("Windows.FullTrustApplication") || self.entry_point.is_none()
    }
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Manifest {
    pub id: PackageId,
    pub display_name: Option<String>,
    pub publisher_display_name: Option<String>,
    pub logo: Option<String>,
    pub framework: bool,
    pub resource_package: bool,
    pub target_device_families: Vec<(String, Version)>,
    pub dependencies: Vec<Dependency>,
    pub capabilities: Vec<String>,
    pub applications: Vec<Application>,
    pub activatable_classes: Vec<ActivatableClass>,
}

#[derive(Debug)]
pub struct Error(pub String);

impl std::fmt::Display for Error {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.write_str(&self.0)
    }
}

impl std::error::Error for Error {}

fn err<T>(msg: impl Into<String>) -> Result<T, Error> {
    Err(Error(msg.into()))
}

type Node<'a, 'i> = roxmltree::Node<'a, 'i>;

pub(crate) fn children<'a, 'i>(node: Node<'a, 'i>, name: &'static str) -> impl Iterator<Item = Node<'a, 'i>> {
    node.children().filter(move |c| c.is_element() && c.tag_name().name() == name)
}

pub(crate) fn child<'a, 'i>(node: Node<'a, 'i>, name: &'static str) -> Option<Node<'a, 'i>> {
    children(node, name).next()
}

fn descendants<'a, 'i>(node: Node<'a, 'i>, name: &'static str) -> impl Iterator<Item = Node<'a, 'i>> {
    node.descendants().filter(move |c| c.is_element() && c.tag_name().name() == name)
}

fn text(node: Option<Node>) -> Option<String> {
    node.and_then(|n| n.text()).map(|t| t.trim().to_string()).filter(|t| !t.is_empty())
}

fn attr(node: Node, name: &str) -> Option<String> {
    node.attributes().find(|a| a.name() == name).map(|a| a.value().to_string())
}

/// `<Identity>` 요소 (패키지 매니페스트와 번들 매니페스트가 같은 모양)
pub(crate) fn parse_identity(node: Node) -> Result<PackageId, Error> {
    let name = attr(node, "Name").ok_or_else(|| Error("Identity 에 Name 이 없음".into()))?;
    let publisher = attr(node, "Publisher").ok_or_else(|| Error("Identity 에 Publisher 가 없음".into()))?;
    let version_s = attr(node, "Version").ok_or_else(|| Error("Identity 에 Version 이 없음".into()))?;
    let version = Version::parse(&version_s).ok_or_else(|| Error(format!("Version 형식이 이상함: {version_s}")))?;
    let arch_s = attr(node, "ProcessorArchitecture").unwrap_or_default();
    let arch = Arch::parse(&arch_s).ok_or_else(|| Error(format!("모르는 ProcessorArchitecture: {arch_s}")))?;
    let resource_id = attr(node, "ResourceId").unwrap_or_default();
    Ok(PackageId { name, publisher, version, arch, resource_id })
}

fn parse_class_servers(ext: Node, out: &mut Vec<ActivatableClass>) {
    let category = attr(ext, "Category").unwrap_or_default();
    match category.as_str() {
        "windows.activatableClass.inProcessServer" => {
            for server in descendants(ext, "InProcessServer") {
                let Some(path) = text(child(server, "Path")) else { continue };
                for class in children(server, "ActivatableClass") {
                    let Some(class_id) = attr(class, "ActivatableClassId") else { continue };
                    let threading = Threading::parse(&attr(class, "ThreadingModel").unwrap_or_default());
                    out.push(ActivatableClass {
                        class_id,
                        server: ClassServer::InProcess { path: path.clone(), threading },
                    });
                }
            }
        }
        "windows.activatableClass.outOfProcessServer" => {
            for server in descendants(ext, "OutOfProcessServer") {
                let server_name = attr(server, "ServerName").unwrap_or_default();
                let Some(path) = text(child(server, "Path")) else { continue };
                for class in children(server, "ActivatableClass") {
                    let Some(class_id) = attr(class, "ActivatableClassId") else { continue };
                    out.push(ActivatableClass {
                        class_id,
                        server: ClassServer::OutOfProcess { server_name: server_name.clone(), path: path.clone() },
                    });
                }
            }
        }
        _ => {}
    }
}

fn parse_application(app: Node) -> Application {
    let visual = child(app, "VisualElements");
    let execution_aliases = descendants(app, "ExecutionAlias").filter_map(|a| attr(a, "Alias")).collect();
    Application {
        id: attr(app, "Id").unwrap_or_default(),
        executable: attr(app, "Executable"),
        entry_point: attr(app, "EntryPoint"),
        display_name: visual.and_then(|v| attr(v, "DisplayName")),
        logo: visual.and_then(|v| attr(v, "Square44x44Logo").or_else(|| attr(v, "Square150x150Logo"))),
        execution_aliases,
    }
}

pub fn parse(xml: &str) -> Result<Manifest, Error> {
    let doc = roxmltree::Document::parse(xml).map_err(|e| Error(format!("XML 파싱 실패: {e}")))?;
    let root = doc.root_element();
    if root.tag_name().name() != "Package" {
        return err(format!("루트 요소가 Package 가 아님: {}", root.tag_name().name()));
    }
    let id = parse_identity(child(root, "Identity").ok_or_else(|| Error("Identity 가 없음".into()))?)?;

    let props = child(root, "Properties");
    let prop = |name: &'static str| props.and_then(|p| text(child(p, name)));
    let flag = |name: &'static str| prop(name).is_some_and(|v| v.eq_ignore_ascii_case("true"));

    let mut target_device_families = Vec::new();
    let mut dependencies = Vec::new();
    if let Some(deps) = child(root, "Dependencies") {
        for tdf in children(deps, "TargetDeviceFamily") {
            let name = attr(tdf, "Name").unwrap_or_default();
            let min = attr(tdf, "MinVersion").and_then(|v| Version::parse(&v)).unwrap_or_default();
            target_device_families.push((name, min));
        }
        for dep in children(deps, "PackageDependency") {
            let (Some(name), Some(publisher)) = (attr(dep, "Name"), attr(dep, "Publisher")) else { continue };
            let min_version = attr(dep, "MinVersion").and_then(|v| Version::parse(&v)).unwrap_or_default();
            dependencies.push(Dependency { name, publisher, min_version });
        }
    }

    let capabilities = child(root, "Capabilities")
        .map(|c| c.children().filter(|n| n.is_element()).filter_map(|n| attr(n, "Name")).collect())
        .unwrap_or_default();

    let applications = child(root, "Applications")
        .map(|apps| children(apps, "Application").map(parse_application).collect())
        .unwrap_or_default();

    // WinRT 클래스 서버는 패키지 단위 <Extensions> 에 있다
    let mut activatable_classes = Vec::new();
    if let Some(exts) = child(root, "Extensions") {
        for ext in children(exts, "Extension") {
            parse_class_servers(ext, &mut activatable_classes);
        }
    }

    Ok(Manifest {
        id,
        display_name: prop("DisplayName"),
        publisher_display_name: prop("PublisherDisplayName"),
        logo: prop("Logo"),
        framework: flag("Framework"),
        resource_package: flag("ResourcePackage"),
        target_device_families,
        dependencies,
        capabilities,
        applications,
        activatable_classes,
    })
}

#[cfg(test)]
mod tests {
    use super::*;

    const NOTEPAD_LIKE: &str = r#"<?xml version="1.0" encoding="utf-8"?>
<Package xmlns="http://schemas.microsoft.com/appx/manifest/foundation/windows10"
         xmlns:uap="http://schemas.microsoft.com/appx/manifest/uap/windows10"
         xmlns:uap3="http://schemas.microsoft.com/appx/manifest/uap/windows10/3"
         xmlns:desktop="http://schemas.microsoft.com/appx/manifest/desktop/windows10"
         xmlns:rescap="http://schemas.microsoft.com/appx/manifest/foundation/windows10/restrictedcapabilities"
         IgnorableNamespaces="uap uap3 desktop rescap">
  <Identity Name="Test.Notepad" Publisher="CN=Microsoft Corporation, O=Microsoft Corporation, L=Redmond, S=Washington, C=US"
            Version="11.2410.21.0" ProcessorArchitecture="x64"/>
  <Properties>
    <DisplayName>ms-resource:AppName</DisplayName>
    <PublisherDisplayName>Microsoft Corporation</PublisherDisplayName>
    <Logo>Assets\StoreLogo.png</Logo>
  </Properties>
  <Dependencies>
    <TargetDeviceFamily Name="Windows.Desktop" MinVersion="10.0.22000.0" MaxVersionTested="10.0.22621.0"/>
    <PackageDependency Name="Microsoft.UI.Xaml.2.8" MinVersion="8.2310.30001.0" Publisher="CN=Microsoft Corporation, O=Microsoft Corporation, L=Redmond, S=Washington, C=US"/>
    <PackageDependency Name="Microsoft.VCLibs.140.00.UWPDesktop" MinVersion="14.0.33519.0" Publisher="CN=Microsoft Corporation, O=Microsoft Corporation, L=Redmond, S=Washington, C=US"/>
  </Dependencies>
  <Capabilities>
    <rescap:Capability Name="runFullTrust"/>
  </Capabilities>
  <Applications>
    <Application Id="App" Executable="Notepad\Notepad.exe" EntryPoint="Windows.FullTrustApplication">
      <uap:VisualElements DisplayName="ms-resource:AppName" Square150x150Logo="Assets\Med.png" Square44x44Logo="Assets\Small.png" Description="d" BackgroundColor="transparent"/>
      <Extensions>
        <uap3:Extension Category="windows.appExecutionAlias">
          <uap3:AppExecutionAlias>
            <desktop:ExecutionAlias Alias="notepad.exe"/>
          </uap3:AppExecutionAlias>
        </uap3:Extension>
      </Extensions>
    </Application>
  </Applications>
  <Extensions>
    <Extension Category="windows.activatableClass.inProcessServer">
      <InProcessServer>
        <Path>NotepadXamlUI.dll</Path>
        <ActivatableClass ActivatableClassId="NotepadXamlUI.App" ThreadingModel="both"/>
        <ActivatableClass ActivatableClassId="NotepadXamlUI.MainPage" ThreadingModel="STA"/>
      </InProcessServer>
    </Extension>
    <Extension Category="windows.activatableClass.outOfProcessServer">
      <OutOfProcessServer ServerName="Srv">
        <Path>srv.exe</Path>
        <Instancing>singleInstance</Instancing>
        <ActivatableClass ActivatableClassId="Test.Remote"/>
      </OutOfProcessServer>
    </Extension>
  </Extensions>
</Package>"#;

    #[test]
    fn parses_full_trust_package() {
        let m = parse(NOTEPAD_LIKE).unwrap();
        assert_eq!(m.id.full_name(), "Test.Notepad_11.2410.21.0_x64__8wekyb3d8bbwe");
        assert_eq!(m.display_name.as_deref(), Some("ms-resource:AppName"));
        assert!(!m.framework);
        assert_eq!(m.dependencies.len(), 2);
        assert_eq!(m.dependencies[0].family_name(), "Microsoft.UI.Xaml.2.8_8wekyb3d8bbwe");
        assert_eq!(m.dependencies[1].min_version, Version([14, 0, 33519, 0]));
        assert_eq!(m.target_device_families, vec![("Windows.Desktop".into(), Version([10, 0, 22000, 0]))]);
        assert_eq!(m.capabilities, vec!["runFullTrust".to_string()]);

        let app = &m.applications[0];
        assert_eq!(app.id, "App");
        assert_eq!(app.executable.as_deref(), Some("Notepad\\Notepad.exe"));
        assert!(app.is_full_trust());
        assert_eq!(app.logo.as_deref(), Some("Assets\\Small.png"));
        assert_eq!(app.execution_aliases, vec!["notepad.exe".to_string()]);

        assert_eq!(m.activatable_classes.len(), 3);
        assert_eq!(
            m.activatable_classes[1],
            ActivatableClass {
                class_id: "NotepadXamlUI.MainPage".into(),
                server: ClassServer::InProcess { path: "NotepadXamlUI.dll".into(), threading: Threading::Sta },
            }
        );
        assert_eq!(
            m.activatable_classes[2].server,
            ClassServer::OutOfProcess { server_name: "Srv".into(), path: "srv.exe".into() }
        );
    }

    #[test]
    fn parses_framework_and_uwp() {
        let xml = r#"<Package xmlns="http://schemas.microsoft.com/appx/manifest/foundation/windows10">
  <Identity Name="Microsoft.VCLibs.140.00" Publisher="CN=Microsoft Corporation, O=Microsoft Corporation, L=Redmond, S=Washington, C=US" Version="14.0.33519.0" ProcessorArchitecture="x64"/>
  <Properties><Framework>true</Framework><DisplayName>VCLibs</DisplayName></Properties>
</Package>"#;
        let m = parse(xml).unwrap();
        assert!(m.framework);
        assert!(m.applications.is_empty());

        let uwp = r#"<Package xmlns="http://schemas.microsoft.com/appx/manifest/foundation/windows10">
  <Identity Name="A" Publisher="CN=A" Version="1.0.0.0"/>
  <Applications><Application Id="App" Executable="Calc.exe" EntryPoint="Calc.App"/></Applications>
</Package>"#;
        let m = parse(uwp).unwrap();
        assert_eq!(m.id.arch, Arch::Neutral);
        assert!(!m.applications[0].is_full_trust());
    }

    #[test]
    fn rejects_non_package() {
        assert!(parse("<Bundle/>").is_err());
        assert!(parse("<Package><Identity Name=\"A\"/></Package>").is_err());
    }
}
