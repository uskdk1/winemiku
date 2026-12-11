// WebView2.idl → $OUT_DIR/webview2.rs (wv-idl, 호스트에서 실행)
use std::path::PathBuf;

fn main() {
    let idl = PathBuf::from(env!("CARGO_MANIFEST_DIR")).join("../../third_party/webview2/WebView2.idl");
    println!("cargo:rerun-if-changed={}", idl.display());
    let src = std::fs::read_to_string(&idl).expect("WebView2.idl 읽기");
    let parsed = wv_idl::parse(&src).unwrap_or_else(|e| panic!("{e}"));
    let out = wv_idl::generate(&parsed).unwrap_or_else(|e| panic!("{e}"));
    let dst = PathBuf::from(std::env::var("OUT_DIR").unwrap()).join("webview2.rs");
    std::fs::write(dst, out).unwrap();
}
