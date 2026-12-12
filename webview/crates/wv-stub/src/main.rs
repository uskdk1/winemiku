//! msedgewebview2.exe 자리 채우기. 우리 런타임은 브라우저 프로세스를 띄우지 않으므로 실행되면 바로 끝난다.
#![windows_subsystem = "windows"]

wv_com::ssp_shim!();

fn main() {}
