// 32비트(stdcall) 에서는 내보내기 이름에 @N 장식이 붙는다. 진짜 DLL 처럼 장식 없는 이름으로 내보낸다.
fn main() {
    if std::env::var("CARGO_CFG_TARGET_ARCH").as_deref() == Ok("x86") {
        println!("cargo:rustc-cdylib-link-arg=-Wl,--kill-at");
    }
}
