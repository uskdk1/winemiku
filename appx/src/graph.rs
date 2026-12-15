//! 실행할 앱과 그 패키지 그래프 고르기.
//!
//! Windows 는 패키지 앱을 띄울 때 "패키지 그래프"(본 패키지, 같은 버전의 리소스 패키지, 의존 프레임워크)를
//! 프로세스에 붙이고 DLL 검색 경로에 넣는다. 여기서 그 그래프를 계산해 환경 변수로 Wine 에 넘긴다.
//! Wine(kernelbase)은 계산하지 않고 받은 목록을 읽기만 한다.
//!
//! - 의존 패키지는 가족마다 MinVersion 이상 중 가장 높은 버전, 본 패키지와 같은 아키텍처나 neutral
//! - 의존 패키지의 의존도 따라간다 (중복은 한 번만)

use crate::identity::Arch;
use crate::manifest::{Application, Manifest};
use crate::registry;

#[derive(Debug)]
pub struct Launch<'a> {
    pub main: &'a Manifest,
    pub app: &'a Application,
    /// 본 패키지가 맨 앞, 그 다음 리소스 패키지, 그 다음 의존 패키지
    pub graph: Vec<&'a Manifest>,
}

/// 실행 환경 변수 이름. Wine `dlls/kernelbase/appmodel.c` 가 같은 이름으로 읽는다
pub const ENV_GRAPH: &str = "WINEMIKU_PACKAGE_GRAPH";
pub const ENV_APP_ID: &str = "WINEMIKU_PACKAGE_APP_ID";

fn is_app_package(m: &Manifest) -> bool {
    !m.framework && !m.resource_package && m.id.resource_id.is_empty()
}

fn arch_fits(dep: Arch, main: Arch) -> bool {
    dep == Arch::Neutral || dep == main || main == Arch::Neutral && dep.host_rank().is_some()
}

/// `target`: full name, family name, 패키지 이름, 또는 `<family|name>!<AppId>` (대소문자 무시)
pub fn resolve<'a>(installed: &'a [Manifest], target: &str) -> Result<Launch<'a>, String> {
    let (pkg, app_id) = match target.split_once('!') {
        Some((p, a)) => (p, Some(a)),
        None => (target, None),
    };
    let eq = |a: &str, b: &str| a.eq_ignore_ascii_case(b);
    let main = installed
        .iter()
        .filter(|m| is_app_package(m) && m.id.arch.host_rank().is_some())
        .filter(|m| eq(&m.id.full_name(), pkg) || eq(&m.id.family_name(), pkg) || eq(&m.id.name, pkg))
        .max_by(|a, b| {
            a.id.version.cmp(&b.id.version).then(b.id.arch.host_rank().cmp(&a.id.arch.host_rank()))
        })
        .ok_or_else(|| format!("설치된 앱 패키지 중에 {pkg} 가 없음"))?;

    let app = match app_id {
        Some(id) => main.applications.iter().find(|a| eq(&a.id, id)),
        None => main.applications.first(),
    }
    .ok_or_else(|| format!("{} 에 앱 {} 이 없음", main.id.full_name(), app_id.unwrap_or("(아무것도)")))?;

    let mut graph = vec![main];
    let family = main.id.family_name();
    for m in installed {
        if !is_app_package(m) && !m.framework && m.id.family_name() == family && m.id.version == main.id.version {
            graph.push(m);
        }
    }

    let mut missing = Vec::new();
    let mut i = 0;
    while i < graph.len() {
        for dep in &graph[i].dependencies {
            let fam = dep.family_name();
            if graph.iter().any(|g| g.id.family_name() == fam) {
                continue;
            }
            let best = installed
                .iter()
                .filter(|m| m.id.family_name() == fam && m.id.version >= dep.min_version && arch_fits(m.id.arch, main.id.arch))
                .max_by(|a, b| a.id.version.cmp(&b.id.version).then(b.id.arch.host_rank().cmp(&a.id.arch.host_rank())));
            match best {
                Some(m) => graph.push(m),
                None => missing.push(format!("{fam} >= {}", dep.min_version)),
            }
        }
        i += 1;
    }
    if !missing.is_empty() {
        missing.dedup();
        return Err(format!("의존 패키지가 없음: {}", missing.join(", ")));
    }
    Ok(Launch { main, app, graph })
}

impl Launch<'_> {
    /// 실행 파일의 Windows 경로
    pub fn executable(&self) -> Result<String, String> {
        let exe = self.app.executable.as_deref().ok_or_else(|| format!("앱 {} 에 Executable 이 없음", self.app.id))?;
        Ok(format!("{}\\{}", registry::package_root(&self.main.id.full_name()), exe.replace('/', "\\")))
    }

    /// 본 패키지 밖의 그래프 폴더들 (DLL 검색 경로용 Windows 경로)
    pub fn dll_dirs(&self) -> Vec<String> {
        self.graph[1..]
            .iter()
            .filter(|m| m.framework)
            .map(|m| registry::package_root(&m.id.full_name()))
            .collect()
    }

    /// 넘길 환경 변수. `wine_path` 는 이미 있던 WINEPATH (뒤에 붙인다)
    pub fn env(&self, wine_path: Option<&str>) -> Vec<(String, String)> {
        let graph: Vec<String> = self.graph.iter().map(|m| m.id.full_name()).collect();
        let mut path = self.dll_dirs();
        if let Some(p) = wine_path.filter(|p| !p.is_empty()) {
            path.push(p.to_string());
        }
        vec![
            (ENV_GRAPH.to_string(), graph.join(";")),
            (ENV_APP_ID.to_string(), self.app.id.clone()),
            ("WINEPATH".to_string(), path.join(";")),
        ]
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::manifest::parse;

    const MS: &str = "CN=Microsoft Corporation, O=Microsoft Corporation, L=Redmond, S=Washington, C=US";

    fn pkg(name: &str, ver: &str, arch: &str, extra: &str, props: &str, deps: &[(&str, &str)]) -> Manifest {
        let deps: String = deps
            .iter()
            .map(|(n, v)| format!(r#"<PackageDependency Name="{n}" Publisher="{MS}" MinVersion="{v}"/>"#))
            .collect();
        parse(&format!(
            r#"<Package xmlns="http://schemas.microsoft.com/appx/manifest/foundation/windows10">
  <Identity Name="{name}" Publisher="{MS}" Version="{ver}" ProcessorArchitecture="{arch}" {extra}/>
  <Properties>{props}</Properties>
  <Dependencies>{deps}</Dependencies>
  <Applications><Application Id="App" Executable="Calc\CalculatorApp.exe" EntryPoint="Calculator.App"/></Applications>
</Package>"#
        ))
        .unwrap()
    }

    fn fw(name: &str, ver: &str, arch: &str, deps: &[(&str, &str)]) -> Manifest {
        let mut m = pkg(name, ver, arch, "", "<Framework>true</Framework>", deps);
        m.applications.clear();
        m
    }

    fn installed() -> Vec<Manifest> {
        vec![
            pkg("Calc", "11.1.0.0", "x64", "", "", &[("VCLibs", "14.0.0.0"), ("Xaml", "8.0.0.0")]),
            pkg("Calc", "11.2.0.0", "x64", "", "", &[("VCLibs", "14.0.0.0"), ("Xaml", "8.0.0.0")]),
            pkg("Calc", "11.2.0.0", "neutral", r#"ResourceId="split.language-ko""#, "<ResourcePackage>true</ResourcePackage>", &[]),
            fw("VCLibs", "14.0.1.0", "x64", &[]),
            fw("VCLibs", "14.0.9.0", "x86", &[]),
            fw("VCLibs", "14.0.5.0", "x64", &[]),
            fw("Xaml", "8.1.0.0", "x64", &[("Runtime", "2.0.0.0")]),
            fw("Runtime", "2.2.0.0", "x64", &[]),
        ]
    }

    #[test]
    fn picks_newest_main_and_matching_deps() {
        let inst = installed();
        let l = resolve(&inst, "calc").unwrap();
        assert_eq!(l.main.id.version.to_string(), "11.2.0.0");
        assert_eq!(l.app.id, "App");
        let names: Vec<String> = l.graph.iter().map(|m| format!("{} {} {}", m.id.name, m.id.version, m.id.arch.as_str())).collect();
        assert_eq!(
            names,
            vec![
                "Calc 11.2.0.0 x64",
                "Calc 11.2.0.0 neutral",
                "VCLibs 14.0.5.0 x64",
                "Xaml 8.1.0.0 x64",
                "Runtime 2.2.0.0 x64",
            ]
        );
        assert_eq!(l.dll_dirs().len(), 3);
        assert!(l.executable().unwrap().ends_with("__8wekyb3d8bbwe\\Calc\\CalculatorApp.exe"));
        let env = l.env(Some("C:\\x"));
        assert_eq!(env[1], (ENV_APP_ID.into(), "App".into()));
        assert!(env[0].1.starts_with(&l.main.id.full_name()));
        assert!(env[2].1.ends_with(";C:\\x"));
    }

    #[test]
    fn targets_and_errors() {
        let inst = installed();
        let family = inst[1].id.family_name();
        assert!(resolve(&inst, &format!("{family}!app")).is_ok());
        assert!(resolve(&inst, &inst[0].id.full_name()).is_ok());
        assert!(resolve(&inst, "Calc!Nope").is_err());
        assert!(resolve(&inst, "VCLibs").is_err(), "프레임워크는 실행 대상이 아님");
        let mut partial = inst.clone();
        partial.retain(|m| m.id.name != "Runtime");
        let e = resolve(&partial, "Calc").unwrap_err();
        assert!(e.contains("Runtime_8wekyb3d8bbwe >= 2.0.0.0"), "{e}");
    }
}
