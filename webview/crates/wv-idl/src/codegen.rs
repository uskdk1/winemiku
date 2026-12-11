//! `Idl` → Rust 소스.
//!
//! 생성 결과는 `wv-com` 크레이트 안에 `include!` 되며, 그 크레이트의 `types` 모듈(GUID, HRESULT, BOOL,
//! RECT, POINT, HWND, EventRegistrationToken, VARIANT …)과 `stub::<K>` 를 쓴다.
//!
//! 인터페이스 `X` 마다:
//! ```ignore
//! pub mod X {
//!     pub const IID: GUID;            // 자기 IID
//!     pub const NAME: &str;
//!     pub const CHAIN: &[GUID];       // 자기 + 모든 기반 (IUnknown 제외). QueryInterface 가 받아 주는 목록
//!     pub const N_SLOTS: usize;       // IUnknown 3개 포함 전체 슬롯 수
//!     pub const DECL: [u16; N_SLOTS]; // 슬롯 → 전역 선언 번호 (미구현 stub 이름표)
//!     pub mod slot { pub const get_IsVisible: usize = 3; … }
//!     pub mod pfn  { pub type get_IsVisible = unsafe extern "system" fn(this: *mut c_void, isVisible: *mut BOOL) -> HRESULT; … }
//! }
//! pub static DECLS: [(&str, &str); M];   // 전역 선언 번호 → (인터페이스, 메서드)
//! pub fn stub_addr(k) -> usize;          // 전역 선언 번호 → 실제 시그니처의 미구현 stub (이름 기록 후 E_NOTIMPL)
//! ```
//! 같은 사슬 안에서 이름이 겹치면 뒤의 것에 `_2`, `_3` … 을 붙인다.

use crate::parse::{Idl, Interface, Type};
use std::collections::{HashMap, HashSet};
use std::fmt::Write;

/// IDL 밖에서 오는 COM 인터페이스 (포인터로만 쓰인다)
const EXTERNAL_IFACES: &[&str] = &["IUnknown", "IStream", "IDataObject", "IDispatch"];

const KEYWORDS: &[&str] = &[
    "as", "break", "const", "continue", "crate", "else", "enum", "extern", "false", "fn", "for", "if", "impl", "in",
    "let", "loop", "match", "mod", "move", "mut", "pub", "ref", "return", "self", "Self", "static", "struct",
    "super", "trait", "true", "type", "unsafe", "use", "where", "while", "async", "await", "dyn", "abstract",
    "become", "box", "do", "final", "macro", "override", "priv", "typeof", "unsized", "virtual", "yield", "try",
];

fn ident(s: &str) -> String {
    if KEYWORDS.contains(&s) {
        format!("{s}_")
    } else {
        s.to_string()
    }
}

struct Ctx<'a> {
    idl: &'a Idl,
    enums: HashSet<&'a str>,
    structs: HashSet<&'a str>,
    ifaces: HashSet<&'a str>,
}

impl<'a> Ctx<'a> {
    fn new(idl: &'a Idl) -> Self {
        Ctx {
            idl,
            enums: idl.enums.iter().map(|e| e.name.as_str()).collect(),
            structs: idl.structs.iter().map(|s| s.name.as_str()).collect(),
            ifaces: idl.interfaces.iter().map(|i| i.name.as_str()).chain(EXTERNAL_IFACES.iter().copied()).collect(),
        }
    }

    /// IDL 타입 → Rust 타입
    fn rust_type(&self, t: &Type) -> Result<String, String> {
        let b = t.base.as_str();
        let (base, extra) = if self.ifaces.contains(b) {
            // 인터페이스는 포인터로만 존재: `IFoo*` → *mut c_void
            if t.ptr == 0 {
                return Err(format!("인터페이스 값 타입 {b}"));
            }
            ("c_void".to_string(), t.ptr)
        } else {
            let r = match b {
                "BOOL" => "BOOL",
                "BYTE" => "u8",
                "INT32" | "int" | "INT" => "i32",
                "UINT32" | "UINT" | "DWORD" => "u32",
                "INT64" => "i64",
                "UINT64" => "u64",
                "double" => "f64",
                "HRESULT" => "HRESULT",
                "LPWSTR" => "LPWSTR",
                "LPCWSTR" => "LPCWSTR",
                "HWND" => "HWND",
                "HANDLE" => "HANDLE",
                "HCURSOR" => "HCURSOR",
                "POINT" => "POINT",
                "RECT" => "RECT",
                "EventRegistrationToken" => "EventRegistrationToken",
                "VARIANT" => "VARIANT",
                _ if self.enums.contains(b) || self.structs.contains(b) => b,
                _ => return Err(format!("모르는 타입 {b}")),
            };
            (r.to_string(), t.ptr)
        };
        let mut s = base;
        for _ in 0..extra {
            s = format!("*mut {s}");
        }
        Ok(s)
    }

    /// IUnknown 아래부터 자기까지 (기반 먼저)
    fn chain(&self, i: &'a Interface) -> Vec<&'a Interface> {
        let mut v = vec![i];
        let mut cur = i;
        while cur.base != "IUnknown" {
            cur = self.idl.interface(&cur.base).expect("기반 인터페이스");
            v.push(cur);
        }
        v.reverse();
        v
    }
}

fn guid_u128(iid: &str) -> String {
    format!("0x{}", iid.replace('-', "_"))
}

pub fn generate(idl: &Idl) -> Result<String, String> {
    let cx = Ctx::new(idl);
    let mut o = String::new();
    o.push_str("// wv-idl 이 WebView2.idl 에서 생성함. 고치지 말 것.\n");

    // 열거형: 타입 별칭 + 상수
    for e in &idl.enums {
        writeln!(o, "pub type {} = i32;", e.name).unwrap();
        for (n, v) in &e.values {
            writeln!(o, "pub const {n}: {} = {};", e.name, *v as i32).unwrap();
        }
    }

    // 구조체
    for s in &idl.structs {
        writeln!(o, "#[repr(C)]\n#[derive(Clone, Copy, Debug, Default, PartialEq)]\npub struct {} {{", s.name).unwrap();
        for (f, t) in &s.fields {
            writeln!(o, "    pub {}: {},", ident(f), cx.rust_type(t)?).unwrap();
        }
        o.push_str("}\n");
    }

    // 전역 선언 번호: IUnknown 3개 + IDL 의 모든 메서드
    // (인터페이스, 메서드, this 뒤 인자 타입들). 미구현 stub 은 실제 시그니처로 만든다:
    // x86 stdcall 은 피호출자가 스택을 정리하므로 인자 크기가 맞아야 한다.
    let mut decls: Vec<(String, String, Vec<String>)> = ["QueryInterface", "AddRef", "Release"]
        .iter()
        .map(|m| ("IUnknown".to_string(), m.to_string(), Vec::new()))
        .collect();
    let mut decl_of: HashMap<(&str, usize), usize> = HashMap::new();
    for i in &idl.interfaces {
        for (k, m) in i.methods.iter().enumerate() {
            decl_of.insert((i.name.as_str(), k), decls.len());
            let tys = m
                .params
                .iter()
                .map(|p| cx.rust_type(&p.ty).map_err(|e| format!("{}::{}: {e}", i.name, m.name)))
                .collect::<Result<Vec<_>, _>>()?;
            decls.push((i.name.clone(), m.c_name(), tys));
        }
    }

    for i in &idl.interfaces {
        let chain = cx.chain(i);
        let mut slots: Vec<(String, usize, String)> = Vec::new(); // (이름, 전역번호, fn 타입)
        let mut seen: HashMap<String, usize> = HashMap::new();
        let unk = [
            ("QueryInterface", "riid: *const GUID, ppv: *mut *mut c_void", "HRESULT"),
            ("AddRef", "", "u32"),
            ("Release", "", "u32"),
        ];
        for (k, (n, args, ret)) in unk.iter().enumerate() {
            let sep = if args.is_empty() { "" } else { ", " };
            slots.push((
                n.to_string(),
                k,
                format!("unsafe extern \"system\" fn(this: *mut c_void{sep}{args}) -> {ret}"),
            ));
            seen.insert(n.to_string(), 1);
        }
        let mut events: Vec<(usize, bool)> = Vec::new(); // (슬롯, add 인가)
        for ci in &chain {
            for (k, m) in ci.methods.iter().enumerate() {
                // 이벤트 등록 모양: add_X(처리기*, [out] EventRegistrationToken*) / remove_X(EventRegistrationToken)
                let is_tok = |p: &crate::parse::Param, ptr| p.ty.base == "EventRegistrationToken" && p.ty.ptr == ptr;
                if m.name.starts_with("add_") && m.params.len() == 2 && is_tok(&m.params[1], 1) {
                    events.push((slots.len(), true));
                } else if m.name.starts_with("remove_") && m.params.len() == 1 && is_tok(&m.params[0], 0) {
                    events.push((slots.len(), false));
                }
                let mut name = m.c_name();
                let n = seen.entry(name.clone()).or_insert(0);
                *n += 1;
                if *n > 1 {
                    name = format!("{name}_{n}");
                }
                let mut args = String::from("this: *mut c_void");
                for p in &m.params {
                    let ty = cx.rust_type(&p.ty).map_err(|e| format!("{}::{}: {e}", ci.name, m.name))?;
                    write!(args, ", {}: {ty}", ident(&p.name)).unwrap();
                }
                slots.push((name, decl_of[&(ci.name.as_str(), k)], format!("unsafe extern \"system\" fn({args}) -> HRESULT")));
            }
        }

        let name = &i.name;
        writeln!(o, "pub mod {name} {{\n    use super::*;").unwrap();
        writeln!(o, "    pub const IID: GUID = GUID::from_u128({});", guid_u128(&i.iid)).unwrap();
        writeln!(o, "    pub const NAME: &str = \"{name}\";").unwrap();
        let ch: Vec<String> = chain.iter().rev().map(|c| format!("super::{}::IID", c.name)).collect();
        writeln!(o, "    pub const CHAIN: &[GUID] = &[{}];", ch.join(", ")).unwrap();
        writeln!(o, "    pub const N_SLOTS: usize = {};", slots.len()).unwrap();
        let d: Vec<String> = slots.iter().map(|s| s.1.to_string()).collect();
        writeln!(o, "    pub const DECL: [u16; N_SLOTS] = [{}];", d.join(", ")).unwrap();
        o.push_str("    pub mod slot {\n");
        for (k, s) in slots.iter().enumerate() {
            writeln!(o, "        pub const {}: usize = {k};", s.0).unwrap();
        }
        o.push_str("    }\n    pub mod pfn {\n        use super::super::*;\n");
        for s in &slots {
            writeln!(o, "        pub type {} = {};", s.0, s.2).unwrap();
        }
        o.push_str("    }\n");
        // 이벤트 add_/remove_ 슬롯을 일반 구현(crate::add_event/remove_event)으로 채운다
        o.push_str("    pub fn fill_events<T: crate::EventSource>(vt: &mut [usize]) {\n");
        for (s, add) in &events {
            let f = if *add { "add_event" } else { "remove_event" };
            writeln!(o, "        vt[{s}] = crate::{f}::<T, {s}> as *const () as usize;").unwrap();
        }
        o.push_str("        let _ = vt;\n    }\n}\n");
    }

    writeln!(o, "pub static IIDS: [(&str, GUID); {}] = [", idl.interfaces.len()).unwrap();
    for i in &idl.interfaces {
        writeln!(o, "    (\"{0}\", {0}::IID),", i.name).unwrap();
    }
    o.push_str("];\n");

    writeln!(o, "pub const N_DECLS: usize = {};", decls.len()).unwrap();
    o.push_str("pub static DECLS: [(&str, &str); N_DECLS] = [\n");
    for (i, m, _) in &decls {
        writeln!(o, "    (\"{i}\", \"{m}\"),").unwrap();
    }
    o.push_str("];\n");
    // 미구현 stub: 선언 번호 K 마다 실제 시그니처로, 몸체는 crate::stub_hit(K)
    for (k, (_, _, tys)) in decls.iter().enumerate() {
        let mut args = String::from("_this: *mut c_void");
        for (n, t) in tys.iter().enumerate() {
            write!(args, ", _a{n}: {t}").unwrap();
        }
        writeln!(o, "unsafe extern \"system\" fn stub_{k}({args}) -> HRESULT {{ crate::stub_hit({k}) }}").unwrap();
    }
    o.push_str("/// 선언 번호 → 미구현 stub 주소\npub fn stub_addr(k: usize) -> usize {\n    match k {\n");
    for k in 0..decls.len() {
        writeln!(o, "        {k} => stub_{k} as *const () as usize,").unwrap();
    }
    o.push_str("        _ => 0,\n    }\n}\n");
    Ok(o)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn real_sdk_generates() {
        let idl = crate::parse(include_str!("../../../third_party/webview2/WebView2.idl")).unwrap();
        let out = generate(&idl).unwrap();
        assert!(out.contains("pub mod ICoreWebView2Controller {"));
        assert!(out.contains("pub const get_IsVisible: usize = 3;"));
        assert!(out.contains(
            "pub type CreateCoreWebView2Controller = unsafe extern \"system\" fn(this: *mut c_void, parentWindow: HWND, handler: *mut c_void) -> HRESULT;"
        ));
    }

    #[test]
    fn chain_order_and_slots() {
        let src = r#"
[uuid(00000000-0000-0000-0000-000000000001), object]
interface IA : IUnknown { HRESULT One(); [propget] HRESULT X([out, retval] BOOL* v); }
[uuid(00000000-0000-0000-0000-000000000002), object]
interface IA_2 : IA { HRESULT Two([in] RECT r); }
"#;
        let idl = crate::parse(src).unwrap();
        let out = generate(&idl).unwrap();
        // IA_2 는 IUnknown 3 + IA 2 + 자기 1 = 6 슬롯, Two 는 5번
        assert!(out.contains("pub mod IA_2 {"));
        let ia2 = &out[out.find("pub mod IA_2 {").unwrap()..];
        assert!(ia2.contains("pub const N_SLOTS: usize = 6;"));
        assert!(ia2.contains("pub const Two: usize = 5;"));
        assert!(ia2.contains("pub const CHAIN: &[GUID] = &[super::IA_2::IID, super::IA::IID];"));
        assert!(ia2.contains("pub const DECL: [u16; N_SLOTS] = [0, 1, 2, 3, 4, 5];"));
    }
}
