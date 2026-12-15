//! 패키지 정체성: full name, family name, 게시자 ID.
//!
//! - full name   = `<Name>_<Version>_<Arch>_<ResourceId>_<PublisherId>` (ResourceId 가 없으면 빈 칸이라 `__`)
//! - family name = `<Name>_<PublisherId>`
//! - 게시자 ID   = Publisher 문자열(UTF-16LE)의 SHA-256 앞 8바이트를 5비트씩 13자로 (Crockford base32 소문자)
//!
//! Wine kernelbase 의 `PackageIdFromFullName` 이 같은 형식을 파싱한다. Wine 의 `PackageFullNameFromId` 는
//! 게시자 ID 를 `123456789abcd` 로 고정해 두었으므로 이 모듈이 진짜 값을 만든다.

use sha2::{Digest, Sha256};
use std::fmt;

#[derive(Clone, Copy, Debug, PartialEq, Eq, PartialOrd, Ord, Hash, Default)]
pub struct Version(pub [u16; 4]);

impl Version {
    pub fn parse(s: &str) -> Option<Version> {
        let mut v = [0u16; 4];
        let mut n = 0;
        for part in s.trim().split('.') {
            if n == 4 {
                return None;
            }
            v[n] = part.parse().ok()?;
            n += 1;
        }
        // 매니페스트 Version 은 항상 네 부분이지만 MinVersion 은 줄여 쓰기도 한다
        if n == 0 {
            return None;
        }
        Some(Version(v))
    }
}

impl fmt::Display for Version {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        let [a, b, c, d] = self.0;
        write!(f, "{a}.{b}.{c}.{d}")
    }
}

#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash)]
pub enum Arch {
    X86,
    X64,
    Arm,
    Arm64,
    Neutral,
    X86OnArm64,
}

impl Arch {
    pub fn parse(s: &str) -> Option<Arch> {
        Some(match s.to_ascii_lowercase().as_str() {
            "x86" => Arch::X86,
            "x64" => Arch::X64,
            "arm" => Arch::Arm,
            "arm64" => Arch::Arm64,
            "neutral" | "" => Arch::Neutral,
            "x86a64" => Arch::X86OnArm64,
            _ => return None,
        })
    }

    pub fn as_str(self) -> &'static str {
        match self {
            Arch::X86 => "x86",
            Arch::X64 => "x64",
            Arch::Arm => "arm",
            Arch::Arm64 => "arm64",
            Arch::Neutral => "neutral",
            Arch::X86OnArm64 => "x86a64",
        }
    }

    /// x86_64 Wine(WoW64)에서 돌릴 수 있는지와 우선순위. 작을수록 먼저 고른다.
    pub fn host_rank(self) -> Option<u8> {
        match self {
            Arch::X64 => Some(0),
            Arch::Neutral => Some(1),
            Arch::X86 => Some(2),
            _ => None,
        }
    }
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub struct PackageId {
    pub name: String,
    pub publisher: String,
    pub version: Version,
    pub arch: Arch,
    pub resource_id: String,
}

impl PackageId {
    pub fn publisher_id(&self) -> String {
        publisher_id(&self.publisher)
    }

    pub fn full_name(&self) -> String {
        format!(
            "{}_{}_{}_{}_{}",
            self.name,
            self.version,
            self.arch.as_str(),
            self.resource_id,
            self.publisher_id()
        )
    }

    pub fn family_name(&self) -> String {
        family_name(&self.name, &self.publisher)
    }
}

pub fn family_name(name: &str, publisher: &str) -> String {
    format!("{}_{}", name, publisher_id(publisher))
}

const ALPHABET: &[u8; 32] = b"0123456789abcdefghjkmnpqrstvwxyz";

pub fn publisher_id(publisher: &str) -> String {
    let utf16: Vec<u8> = publisher.encode_utf16().flat_map(u16::to_le_bytes).collect();
    let hash = Sha256::digest(&utf16);
    let mut bits = u64::from_be_bytes(hash[..8].try_into().unwrap()) as u128;
    // 64비트에 0 한 비트를 붙여 65비트 = 5비트 13자
    bits <<= 1;
    (0..13)
        .rev()
        .map(|i| ALPHABET[((bits >> (i * 5)) & 0x1f) as usize] as char)
        .collect()
}

#[cfg(test)]
mod tests {
    use super::*;

    const MS: &str = "CN=Microsoft Corporation, O=Microsoft Corporation, L=Redmond, S=Washington, C=US";

    #[test]
    fn microsoft_publisher_id() {
        assert_eq!(publisher_id(MS), "8wekyb3d8bbwe");
    }

    #[test]
    fn full_and_family_name() {
        let id = PackageId {
            name: "Microsoft.WindowsCalculator".into(),
            publisher: MS.into(),
            version: Version::parse("11.2405.2.0").unwrap(),
            arch: Arch::X64,
            resource_id: String::new(),
        };
        assert_eq!(id.full_name(), "Microsoft.WindowsCalculator_11.2405.2.0_x64__8wekyb3d8bbwe");
        assert_eq!(id.family_name(), "Microsoft.WindowsCalculator_8wekyb3d8bbwe");

        let res = PackageId {
            arch: Arch::Neutral,
            resource_id: "split.scale-100".into(),
            ..id
        };
        assert_eq!(
            res.full_name(),
            "Microsoft.WindowsCalculator_11.2405.2.0_neutral_split.scale-100_8wekyb3d8bbwe"
        );
    }

    #[test]
    fn version_parse() {
        assert_eq!(Version::parse("14.0.33519.0"), Some(Version([14, 0, 33519, 0])));
        assert_eq!(Version::parse("2.8"), Some(Version([2, 8, 0, 0])));
        assert_eq!(Version::parse("1.2.3.4.5"), None);
        assert_eq!(Version::parse("1.x"), None);
        assert!(Version::parse("2.8.6.0") > Version::parse("2.8"));
    }
}
