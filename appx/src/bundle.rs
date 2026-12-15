//! `.msixbundle/.appxbundle` 의 `AppxMetadata/AppxBundleManifest.xml` 을 읽고
//! 이 컴퓨터에 깔 패키지를 고른다.
//!
//! 고르는 규칙 (Windows 배포 서비스의 단순화):
//! - application 패키지: x64 > neutral > x86 중 하나
//! - resource 패키지: 언어가 원하는 언어 목록과 맞는 것, 배율은 하나(100 에 가장 가까운 것),
//!   언어·배율 조건이 없는 것은 모두

use crate::identity::{Arch, Version};
use crate::manifest::{child, children, parse_identity, Error};

#[derive(Debug, Clone, PartialEq, Eq)]
pub enum Resource {
    Language(String),
    Scale(u32),
    Other,
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct BundledPackage {
    pub application: bool,
    pub file_name: String,
    pub arch: Arch,
    pub version: Version,
    pub resource_id: String,
    pub resources: Vec<Resource>,
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct BundleManifest {
    pub name: String,
    pub publisher: String,
    pub version: Version,
    pub packages: Vec<BundledPackage>,
}

pub fn parse(xml: &str) -> Result<BundleManifest, Error> {
    let doc = roxmltree::Document::parse(xml).map_err(|e| Error(format!("XML 파싱 실패: {e}")))?;
    let root = doc.root_element();
    if root.tag_name().name() != "Bundle" {
        return Err(Error(format!("루트 요소가 Bundle 이 아님: {}", root.tag_name().name())));
    }
    let identity = child(root, "Identity").ok_or_else(|| Error("Identity 가 없음".into()))?;
    let id = parse_identity(identity)?;

    let mut packages = Vec::new();
    if let Some(list) = child(root, "Packages") {
        for p in children(list, "Package") {
            let a = |name: &str| p.attribute(name).map(str::to_string);
            let Some(file_name) = a("FileName") else { continue };
            let resources = child(p, "Resources")
                .map(|r| {
                    children(r, "Resource")
                        .map(|c| {
                            if let Some(l) = c.attribute("Language") {
                                Resource::Language(l.to_string())
                            } else if let Some(s) = c.attribute("Scale").and_then(|s| s.parse().ok()) {
                                Resource::Scale(s)
                            } else {
                                Resource::Other
                            }
                        })
                        .collect()
                })
                .unwrap_or_default();
            packages.push(BundledPackage {
                application: a("Type").as_deref() != Some("resource"),
                file_name,
                arch: a("Architecture").and_then(|s| Arch::parse(&s)).unwrap_or(Arch::Neutral),
                version: a("Version").and_then(|s| Version::parse(&s)).unwrap_or(id.version),
                resource_id: a("ResourceId").unwrap_or_default(),
                resources,
            });
        }
    }
    Ok(BundleManifest { name: id.name, publisher: id.publisher, version: id.version, packages })
}

/// `ko-KR` 과 `ko` 처럼 기본 언어가 같으면 맞는 것으로 본다
fn language_matches(lang: &str, wanted: &[String]) -> bool {
    let base = |s: &str| s.split('-').next().unwrap_or("").to_ascii_lowercase();
    wanted.iter().any(|w| base(w) == base(lang))
}

/// 깔 패키지의 번들 안 파일 이름들. application 패키지가 먼저 온다.
pub fn select<'a>(bundle: &'a BundleManifest, languages: &[String]) -> Result<Vec<&'a BundledPackage>, Error> {
    let app = bundle
        .packages
        .iter()
        .filter(|p| p.application)
        .filter_map(|p| p.arch.host_rank().map(|r| (r, p)))
        .min_by_key(|(r, _)| *r)
        .map(|(_, p)| p)
        .ok_or_else(|| Error("이 컴퓨터(x64)에서 돌릴 application 패키지가 번들에 없음".into()))?;

    let scales: Vec<u32> = bundle
        .packages
        .iter()
        .filter(|p| !p.application)
        .flat_map(|p| p.resources.iter())
        .filter_map(|r| match r {
            Resource::Scale(s) => Some(*s),
            _ => None,
        })
        .collect();
    let best_scale = scales.iter().copied().min_by_key(|s| s.abs_diff(100));

    let mut out = vec![app];
    for p in bundle.packages.iter().filter(|p| !p.application) {
        let langs: Vec<&str> = p
            .resources
            .iter()
            .filter_map(|r| match r {
                Resource::Language(l) => Some(l.as_str()),
                _ => None,
            })
            .collect();
        let pkg_scales: Vec<u32> = p
            .resources
            .iter()
            .filter_map(|r| match r {
                Resource::Scale(s) => Some(*s),
                _ => None,
            })
            .collect();
        // DirectX 기능 수준 같은 다른 조건은 고르지 않는다
        let other = p.resources.contains(&Resource::Other);
        // 언어가 여러 개 붙은 패키지는 하나라도 맞으면 깐다
        let lang_ok = langs.is_empty() || langs.iter().any(|l| language_matches(l, languages));
        let scale_ok = pkg_scales.is_empty() || pkg_scales.iter().any(|s| Some(*s) == best_scale);
        if !other && lang_ok && scale_ok {
            out.push(p);
        }
    }
    Ok(out)
}

#[cfg(test)]
mod tests {
    use super::*;

    const BUNDLE: &str = r#"<?xml version="1.0" encoding="UTF-8"?>
<Bundle xmlns="http://schemas.microsoft.com/appx/2013/bundle" SchemaVersion="5.0">
  <Identity Name="Microsoft.WindowsCalculator" Publisher="CN=Microsoft Corporation, O=Microsoft Corporation, L=Redmond, S=Washington, C=US" Version="2021.2405.2.0"/>
  <Packages>
    <Package Type="application" Version="11.2405.2.0" Architecture="arm64" FileName="Calc_arm64.msix" Offset="1" Size="2"/>
    <Package Type="application" Version="11.2405.2.0" Architecture="x86" FileName="Calc_x86.msix" Offset="1" Size="2"/>
    <Package Type="application" Version="11.2405.2.0" Architecture="x64" FileName="Calc_x64.msix" Offset="1" Size="2">
      <Resources><Resource Language="EN-US"/><Resource Scale="100"/></Resources>
    </Package>
    <Package Type="resource" Version="11.2405.2.0" ResourceId="split.language-ko" FileName="Calc_lang-ko.msix" Offset="1" Size="2">
      <Resources><Resource Language="KO-KR"/></Resources>
    </Package>
    <Package Type="resource" Version="11.2405.2.0" ResourceId="split.language-de" FileName="Calc_lang-de.msix" Offset="1" Size="2">
      <Resources><Resource Language="DE-DE"/></Resources>
    </Package>
    <Package Type="resource" Version="11.2405.2.0" ResourceId="split.scale-125" FileName="Calc_scale-125.msix" Offset="1" Size="2">
      <Resources><Resource Scale="125"/></Resources>
    </Package>
    <Package Type="resource" Version="11.2405.2.0" ResourceId="split.scale-200" FileName="Calc_scale-200.msix" Offset="1" Size="2">
      <Resources><Resource Scale="200"/></Resources>
    </Package>
  </Packages>
</Bundle>"#;

    #[test]
    fn selects_x64_korean_and_nearest_scale() {
        let b = parse(BUNDLE).unwrap();
        assert_eq!(b.name, "Microsoft.WindowsCalculator");
        assert_eq!(b.packages.len(), 7);
        let langs = vec!["ko-KR".to_string(), "en-US".to_string()];
        let picked: Vec<&str> = select(&b, &langs).unwrap().iter().map(|p| p.file_name.as_str()).collect();
        assert_eq!(picked, vec!["Calc_x64.msix", "Calc_lang-ko.msix", "Calc_scale-125.msix"]);
    }

    #[test]
    fn falls_back_to_x86() {
        let xml = BUNDLE.replace("Architecture=\"x64\"", "Architecture=\"arm\"");
        let b = parse(&xml).unwrap();
        assert_eq!(select(&b, &[]).unwrap()[0].file_name, "Calc_x86.msix");
    }
}
