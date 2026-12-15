//! MSIX/AppX 패키지를 Wine prefix 에 설치하는 호스트 쪽 도구 (`wm-appx`).
//!
//! 스토어 앱 지원 1단계: 패키지를 풀어 `C:\Program Files\WindowsApps\<FullName>` 에 두고,
//! Wine 쪽 패키지 API(패키지 정체성, 클래스 활성화)가 읽을 레지스트리 항목을 `.reg` 로 만든다.

pub mod archive;
pub mod bundle;
pub mod graph;
pub mod identity;
pub mod install;
pub mod manifest;
pub mod pri;
pub mod registry;
