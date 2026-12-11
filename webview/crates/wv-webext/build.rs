// WPE 웹 프로세스 확장 라이브러리 링크 (pkg-config)
use std::process::Command;

fn main() {
    let out = Command::new("pkg-config")
        .args(["--libs", "wpe-web-process-extension-2.0"])
        .output()
        .expect("pkg-config 실행 (nix develop .#webview 안에서 빌드할 것)");
    assert!(out.status.success(), "pkg-config 실패: {}", String::from_utf8_lossy(&out.stderr));
    for f in String::from_utf8(out.stdout).unwrap().split_whitespace() {
        if let Some(p) = f.strip_prefix("-L") {
            println!("cargo:rustc-link-search=native={p}");
        } else if let Some(l) = f.strip_prefix("-l") {
            println!("cargo:rustc-link-lib={l}");
        }
    }
}
