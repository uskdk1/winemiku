//! 가짜 WebView2 런타임 (EmbeddedBrowserWebView.dll).
//!
//! WebView2Loader.dll 이 런타임 폴더의 `EBWebView\x64\EmbeddedBrowserWebView.dll` 을 열어
//! `CreateWebViewEnvironmentWithOptionsInternal` 을 부른다. 여기서 ICoreWebView2* 객체를 만들어 돌려주고,
//! 실제 웹 엔진(WPE WebKit)은 리눅스 쪽 wm-webview-host 가 맡는다 (아직 연결 전).
//!
//! 모든 객체는 앱의 UI 스레드에서만 쓰인다 (WebView2 규칙). 완료 처리기·이벤트는 [`ui::post`] 로 비동기 호출.

#![allow(non_snake_case, clippy::missing_safety_doc)]

#[macro_use]
mod props;
mod accel;
mod args;
mod controller;
mod ctxmenu;
mod clipboard;
mod cookies;
mod dispatch;
mod download;
mod entry;
mod env;
mod filechooser;
mod host;
mod jsdialog;
mod perm;
mod popup;
mod profile;
mod resource;
mod settings;
mod surface;
mod ui;
mod webview;

/// 우리가 알리는 런타임 버전 (가짜 런타임 폴더 이름과 같아야 한다)
pub const BROWSER_VERSION: &str = wv_proto::identity::FULL_VERSION;

wv_com::ssp_shim!();
