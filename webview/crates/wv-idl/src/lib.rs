//! WebView2.idl 파서와 Rust COM 정의 생성기.
//!
//! `wv-com` 의 build.rs 가 호스트(리눅스)에서 이 크레이트로 `third_party/webview2/WebView2.idl` 을 읽어
//! `$OUT_DIR/webview2.rs` 를 만든다. 형식은 [`codegen`] 참고.

pub mod codegen;
pub mod parse;

pub use codegen::generate;
pub use parse::{parse, Idl};
