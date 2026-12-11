// WPE WebKit 링크 설정(pkg-config)과 C 접착 코드(glue.c) 빌드.
use std::process::Command;

const PKGS: &[&str] = &["wpe-webkit-2.0", "wpe-platform-2.0", "wpe-platform-headless-2.0"];

fn pkg_config(args: &[&str]) -> String {
    let out = Command::new("pkg-config")
        .args(args)
        .args(PKGS)
        .output()
        .expect("pkg-config 실행 (nix develop .#webview 안에서 빌드할 것)");
    if !out.status.success() {
        panic!("pkg-config {args:?} 실패: {}", String::from_utf8_lossy(&out.stderr));
    }
    String::from_utf8(out.stdout).unwrap()
}

fn main() {
    println!("cargo:rerun-if-changed=src/glue.c");
    // https 용 GIO TLS 모듈(glib-networking) 경로를 실행 파일에 넣는다 (Wine 이 띄울 때 환경에 없다)
    println!("cargo:rerun-if-env-changed=WM_GIO_MODULES");
    if let Ok(p) = std::env::var("WM_GIO_MODULES") {
        println!("cargo:rustc-env=WM_GIO_MODULES={p}");
    }
    let mut cc = cc::Build::new();
    // -O 없이 빌드하면 glibc 의 _FORTIFY_SOURCE 경고가 난다
    cc.file("src/glue.c").warnings(true).opt_level(2);
    for f in pkg_config(&["--cflags"]).split_whitespace() {
        if let Some(p) = f.strip_prefix("-I") {
            cc.include(p);
        } else {
            cc.flag(f);
        }
    }
    cc.compile("wm_glue");
    for f in pkg_config(&["--libs"]).split_whitespace() {
        if let Some(p) = f.strip_prefix("-L") {
            println!("cargo:rustc-link-search=native={p}");
        } else if let Some(l) = f.strip_prefix("-l") {
            println!("cargo:rustc-link-lib={l}");
        }
    }
}
