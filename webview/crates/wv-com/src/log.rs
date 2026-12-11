//! 기록: 항상 stderr(Wine 로그와 같이 보임), `WM_WEBVIEW_LOG` 가 있으면 그 파일에도 덧붙인다.

use crate::types::GUID;
use std::io::Write;
use std::sync::{Mutex, OnceLock};

#[macro_export]
macro_rules! wvlog {
    ($($t:tt)*) => { $crate::log::write(format_args!($($t)*)) };
}

fn file() -> &'static Mutex<Option<std::fs::File>> {
    static F: OnceLock<Mutex<Option<std::fs::File>>> = OnceLock::new();
    F.get_or_init(|| {
        let f = std::env::var_os("WM_WEBVIEW_LOG")
            .and_then(|p| std::fs::OpenOptions::new().create(true).append(true).open(p).ok());
        Mutex::new(f)
    })
}

pub fn write(args: std::fmt::Arguments) {
    let tid = unsafe { windows_sys::Win32::System::Threading::GetCurrentThreadId() };
    let line = format!("wm-webview[{:04x}:{tid:04x}] {args}\n", std::process::id());
    let _ = std::io::stderr().write_all(line.as_bytes());
    if let Ok(mut g) = file().lock() {
        if let Some(f) = g.as_mut() {
            let _ = f.write_all(line.as_bytes());
        }
    }
}

/// 잘 알려진 COM 인터페이스 (QueryInterface 기록용)
const WELL_KNOWN: &[(&str, u128)] = &[
    ("IMarshal", 0x00000003_0000_0000_c000_000000000046),
    ("INoMarshal", 0xecc8691b_c1db_4dc0_855e_65f6c551af49),
    ("IAgileObject", 0x94ea2b94_e9cc_49e0_c0ff_ee64ca8f5b90),
    ("IInspectable", 0xaf86e2e0_b12d_4c6a_9c5a_d7aa65101e90),
    ("IProvideClassInfo", 0xb196b283_bab4_101a_b69c_00aa00341d07),
    ("IDispatch", 0x00020400_0000_0000_c000_000000000046),
    ("IConnectionPointContainer", 0xb196b284_bab4_101a_b69c_00aa00341d07),
    ("IManagedObject", 0xc3fcc19e_a970_11d2_8b5a_00a0c9b7c9c4),
    ("ICustomPropertyProvider", 0x7c925755_3e48_42b4_8677_76372267033f),
    ("IStringable", 0x96369f54_8eb6_48f0_abce_c1b211e627c3),
    ("IWeakReferenceSource", 0x00000038_0000_0000_c000_000000000046),
    ("IRpcOptions", 0x00000144_0000_0000_c000_000000000046),
    ("ICallFactory", 0x1c733a30_2a1c_11ce_ade5_00aa0044773d),
];

pub fn iid_name(iid: &GUID) -> String {
    if let Some((n, _)) = crate::wv2::IIDS.iter().find(|(_, g)| g == iid) {
        return n.to_string();
    }
    if let Some((n, _)) = WELL_KNOWN.iter().find(|(_, g)| GUID::from_u128(*g) == *iid) {
        return n.to_string();
    }
    format!("{iid:?}")
}

/// 객체가 모르는 IID 요청. 같은 (클래스, IID) 는 한 번만 기록.
pub fn unknown_iid(class: &str, iid: &GUID) {
    static SEEN: OnceLock<Mutex<std::collections::HashSet<(String, GUID)>>> = OnceLock::new();
    let seen = SEEN.get_or_init(Default::default);
    if seen.lock().map(|mut s| s.insert((class.to_string(), *iid))).unwrap_or(false) {
        write(format_args!("QueryInterface {class}: 없음 {}", iid_name(iid)));
    }
}
