//! WebView2.idl 에 실제로 쓰이는 MIDL 부분집합만 읽는 파서.
//!
//! 지원: `import`, `library X { }`, `cpp_quote(...)`, `[속성]`, `typedef [v1_enum] enum`, `typedef struct`,
//! 전방 선언 `interface X;`, 인터페이스 정의와 메서드(`[propget]`/`[propput]`, 매개변수 `[in]`/`[out]`/`retval`).
//! 모르는 구문을 만나면 조용히 넘기지 않고 오류를 낸다 (SDK 갱신 때 빠지는 것이 없도록).

use std::fmt;

#[derive(Debug, Clone, PartialEq)]
enum Tok {
    Ident(String),
    Num(i64),
    Str(String),
    /// `uuid(...)` 의 괄호 안 원문
    Uuid(String),
    P(char),
}

#[derive(Debug)]
pub struct Error {
    pub line: usize,
    pub msg: String,
}

impl fmt::Display for Error {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        write!(f, "IDL {}행: {}", self.line, self.msg)
    }
}

impl std::error::Error for Error {}

fn lex(src: &str) -> Result<Vec<(Tok, usize)>, Error> {
    let b = src.as_bytes();
    let mut i = 0;
    let mut line = 1;
    let mut out = Vec::new();
    while i < b.len() {
        let c = b[i];
        if c == b'\n' {
            line += 1;
            i += 1;
        } else if c.is_ascii_whitespace() {
            i += 1;
        } else if b[i..].starts_with(b"//") {
            while i < b.len() && b[i] != b'\n' {
                i += 1;
            }
        } else if b[i..].starts_with(b"/*") {
            i += 2;
            while i < b.len() && !b[i..].starts_with(b"*/") {
                if b[i] == b'\n' {
                    line += 1;
                }
                i += 1;
            }
            i += 2;
        } else if c == b'"' {
            let s = i + 1;
            i += 1;
            while i < b.len() && b[i] != b'"' {
                if b[i] == b'\\' {
                    i += 1;
                }
                i += 1;
            }
            out.push((Tok::Str(src[s..i].to_string()), line));
            i += 1;
        } else if c.is_ascii_alphabetic() || c == b'_' {
            let s = i;
            while i < b.len() && (b[i].is_ascii_alphanumeric() || b[i] == b'_') {
                i += 1;
            }
            let id = &src[s..i];
            if id == "uuid" && b.get(i) == Some(&b'(') {
                let s = i + 1;
                while i < b.len() && b[i] != b')' {
                    i += 1;
                }
                out.push((Tok::Uuid(src[s..i].trim().to_string()), line));
                i += 1;
            } else {
                out.push((Tok::Ident(id.to_string()), line));
            }
        } else if c.is_ascii_digit() {
            let s = i;
            while i < b.len() && (b[i].is_ascii_alphanumeric()) {
                i += 1;
            }
            let t = &src[s..i];
            let v = if let Some(h) = t.strip_prefix("0x").or_else(|| t.strip_prefix("0X")) {
                i64::from_str_radix(h, 16)
            } else {
                t.parse()
            };
            let v = v.map_err(|_| Error { line, msg: format!("숫자 {t}") })?;
            out.push((Tok::Num(v), line));
        } else {
            out.push((Tok::P(c as char), line));
            i += 1;
        }
    }
    Ok(out)
}

/// 매개변수·필드 타입: 기본 이름 + 포인터 단계 수 (`const` 는 버린다)
#[derive(Debug, Clone, PartialEq)]
pub struct Type {
    pub base: String,
    pub ptr: u8,
}

#[derive(Debug, Clone, Copy, PartialEq)]
pub enum Dir {
    In,
    Out,
    InOut,
}

#[derive(Debug, Clone)]
pub struct Param {
    pub name: String,
    pub ty: Type,
    pub dir: Dir,
    pub retval: bool,
}

#[derive(Debug, Clone, Copy, PartialEq)]
pub enum Kind {
    Method,
    PropGet,
    PropPut,
}

#[derive(Debug, Clone)]
pub struct Method {
    pub name: String,
    pub kind: Kind,
    pub ret: String,
    pub params: Vec<Param>,
}

impl Method {
    /// C/vtable 에서 쓰는 이름 (`get_X`, `put_X`, `X`)
    pub fn c_name(&self) -> String {
        match self.kind {
            Kind::Method => self.name.clone(),
            Kind::PropGet => format!("get_{}", self.name),
            Kind::PropPut => format!("put_{}", self.name),
        }
    }
}

#[derive(Debug, Clone)]
pub struct Interface {
    pub name: String,
    pub iid: String,
    pub base: String,
    pub methods: Vec<Method>,
}

#[derive(Debug, Clone)]
pub struct Enum {
    pub name: String,
    pub values: Vec<(String, i64)>,
}

#[derive(Debug, Clone)]
pub struct Struct {
    pub name: String,
    pub fields: Vec<(String, Type)>,
}

#[derive(Debug, Default)]
pub struct Idl {
    pub enums: Vec<Enum>,
    pub structs: Vec<Struct>,
    pub interfaces: Vec<Interface>,
}

impl Idl {
    pub fn interface(&self, name: &str) -> Option<&Interface> {
        self.interfaces.iter().find(|i| i.name == name)
    }
}

struct P {
    t: Vec<(Tok, usize)>,
    i: usize,
}

impl P {
    fn peek(&self) -> Option<&Tok> {
        self.t.get(self.i).map(|x| &x.0)
    }
    fn line(&self) -> usize {
        self.t.get(self.i).or(self.t.last()).map(|x| x.1).unwrap_or(0)
    }
    fn err<T>(&self, msg: impl Into<String>) -> Result<T, Error> {
        Err(Error { line: self.line(), msg: msg.into() })
    }
    fn next(&mut self) -> Result<Tok, Error> {
        let t = self.t.get(self.i).map(|x| x.0.clone());
        self.i += 1;
        t.ok_or(Error { line: self.line(), msg: "파일이 중간에 끝남".into() })
    }
    fn ident(&mut self) -> Result<String, Error> {
        match self.next()? {
            Tok::Ident(s) => Ok(s),
            t => self.err(format!("이름이 와야 함: {t:?}")),
        }
    }
    fn expect(&mut self, c: char) -> Result<(), Error> {
        match self.next()? {
            Tok::P(x) if x == c => Ok(()),
            t => self.err(format!("'{c}' 가 와야 함: {t:?}")),
        }
    }
    fn eat(&mut self, c: char) -> bool {
        if self.peek() == Some(&Tok::P(c)) {
            self.i += 1;
            true
        } else {
            false
        }
    }
    fn eat_ident(&mut self, s: &str) -> bool {
        if matches!(self.peek(), Some(Tok::Ident(x)) if x == s) {
            self.i += 1;
            true
        } else {
            false
        }
    }

    /// `[ ... ]` 를 읽어 (이름 목록, uuid) 를 돌려준다. 괄호 안 인자(size_is(n) 등)는 버린다.
    fn attrs(&mut self) -> Result<(Vec<String>, Option<String>), Error> {
        let mut names = Vec::new();
        let mut uuid = None;
        if !self.eat('[') {
            return Ok((names, uuid));
        }
        let mut depth = 0;
        loop {
            match self.next()? {
                Tok::P(']') if depth == 0 => break,
                Tok::P('(') => depth += 1,
                Tok::P(')') => depth -= 1,
                Tok::Ident(s) if depth == 0 => names.push(s),
                Tok::Uuid(u) => uuid = Some(u),
                _ => {}
            }
        }
        Ok((names, uuid))
    }

    /// 타입 토큰 + 이름. `end` 문자(',' ')' ';') 앞에서 멈춘다.
    fn typed_name(&mut self) -> Result<(Type, String), Error> {
        let mut idents = Vec::new();
        let mut ptr = 0u8;
        loop {
            match self.peek() {
                Some(Tok::P(',')) | Some(Tok::P(')')) | Some(Tok::P(';')) => break,
                Some(Tok::P('*')) => {
                    ptr += 1;
                    self.i += 1;
                }
                Some(Tok::Ident(s)) => {
                    if s != "const" {
                        idents.push(s.clone());
                    }
                    self.i += 1;
                }
                _ => return self.err(format!("타입 안에 예상하지 못한 토큰 {:?}", self.peek())),
            }
        }
        if idents.len() != 2 {
            return self.err(format!("타입과 이름을 가를 수 없음: {idents:?}"));
        }
        let name = idents.pop().unwrap();
        Ok((Type { base: idents.pop().unwrap(), ptr }, name))
    }

    fn typedef(&mut self, out: &mut Idl) -> Result<(), Error> {
        let _ = self.attrs()?; // [v1_enum]
        let kind = self.ident()?;
        let name = self.ident()?;
        self.expect('{')?;
        match kind.as_str() {
            "enum" => {
                let mut values = Vec::new();
                let mut next = 0i64;
                while !self.eat('}') {
                    let v = self.ident()?;
                    if self.eat('=') {
                        let neg = self.eat('-');
                        next = match self.next()? {
                            Tok::Num(n) => {
                                if neg {
                                    -n
                                } else {
                                    n
                                }
                            }
                            t => return self.err(format!("열거값은 숫자만 지원: {t:?}")),
                        };
                    }
                    values.push((v, next));
                    next += 1;
                    self.eat(',');
                }
                out.enums.push(Enum { name: name.clone(), values });
            }
            "struct" => {
                let mut fields = Vec::new();
                while !self.eat('}') {
                    let (ty, f) = self.typed_name()?;
                    self.expect(';')?;
                    fields.push((f, ty));
                }
                out.structs.push(Struct { name: name.clone(), fields });
            }
            k => return self.err(format!("지원하지 않는 typedef {k}")),
        }
        let alias = self.ident()?;
        if alias != name {
            return self.err(format!("typedef 이름 불일치 {name} / {alias}"));
        }
        self.expect(';')
    }

    fn method(&mut self) -> Result<Method, Error> {
        let (a, _) = self.attrs()?;
        let kind = if a.iter().any(|x| x == "propget") {
            Kind::PropGet
        } else if a.iter().any(|x| x == "propput") {
            Kind::PropPut
        } else if a.is_empty() {
            Kind::Method
        } else {
            return self.err(format!("지원하지 않는 메서드 속성 {a:?}"));
        };
        let ret = self.ident()?;
        let name = self.ident()?;
        self.expect('(')?;
        let mut params = Vec::new();
        if self.eat_ident("void") {
            self.expect(')')?;
        } else if !self.eat(')') {
            loop {
                let (pa, _) = self.attrs()?;
                let out_ = pa.iter().any(|x| x == "out");
                let in_ = pa.iter().any(|x| x == "in");
                let dir = match (in_, out_) {
                    (true, true) => Dir::InOut,
                    (false, true) => Dir::Out,
                    _ => Dir::In,
                };
                let retval = pa.iter().any(|x| x == "retval");
                let (ty, pname) = self.typed_name()?;
                params.push(Param { name: pname, ty, dir, retval });
                if self.eat(')') {
                    break;
                }
                self.expect(',')?;
            }
        }
        self.expect(';')?;
        Ok(Method { name, kind, ret, params })
    }

    fn interface(&mut self, iid: Option<String>, out: &mut Idl) -> Result<(), Error> {
        let name = self.ident()?;
        if self.eat(';') {
            return Ok(()); // 전방 선언
        }
        self.expect(':')?;
        let base = self.ident()?;
        let Some(iid) = iid else {
            return self.err(format!("{name} 에 uuid 가 없음"));
        };
        self.expect('{')?;
        let mut methods = Vec::new();
        while !self.eat('}') {
            methods.push(self.method()?);
        }
        self.eat(';');
        out.interfaces.push(Interface { name, iid, base, methods });
        Ok(())
    }
}

pub fn parse(src: &str) -> Result<Idl, Error> {
    let mut p = P { t: lex(src)?, i: 0 };
    let mut out = Idl::default();
    let mut depth = 0usize;
    while let Some(t) = p.peek().cloned() {
        match t {
            Tok::Ident(ref s) if s == "import" => {
                p.i += 1;
                let _ = p.next()?;
                p.expect(';')?;
            }
            Tok::Ident(ref s) if s == "cpp_quote" => {
                p.i += 1;
                p.expect('(')?;
                let _ = p.next()?;
                p.expect(')')?;
                p.eat(';');
            }
            Tok::Ident(ref s) if s == "typedef" => {
                p.i += 1;
                p.typedef(&mut out)?;
            }
            Tok::Ident(ref s) if s == "interface" => {
                p.i += 1;
                p.interface(None, &mut out)?;
            }
            Tok::Ident(ref s) if s == "library" => {
                p.i += 1;
                let _ = p.ident()?;
                p.expect('{')?;
                depth += 1;
            }
            Tok::P('}') if depth > 0 => {
                p.i += 1;
                depth -= 1;
                p.eat(';');
            }
            Tok::P('[') => {
                let (_, uuid) = p.attrs()?;
                if p.eat_ident("interface") {
                    p.interface(uuid, &mut out)?;
                } else if p.eat_ident("typedef") {
                    // [v1_enum] typedef enum …
                    p.typedef(&mut out)?;
                } else if p.eat_ident("library") {
                    let _ = p.ident()?;
                    p.expect('{')?;
                    depth += 1;
                } else {
                    return p.err(format!("속성 뒤에 예상하지 못한 {:?}", p.peek()));
                }
            }
            t => return p.err(format!("예상하지 못한 최상위 토큰 {t:?}")),
        }
    }
    Ok(out)
}

#[cfg(test)]
mod tests {
    use super::*;

    const SAMPLE: &str = r#"
import "objidl.idl";
[uuid(26d34152-879f-4065-bea2-3daa2cfadfb8), version(1.0)]
library WebView2 {
interface IFoo;
[v1_enum]
typedef enum KINDS {
  KINDS_A = 0x1,
  KINDS_B = 0x2,
  KINDS_C,
} KINDS;
cpp_quote("DEFINE_ENUM_FLAG_OPERATORS(KINDS)")
typedef struct COLOR {
  BYTE A;
  BYTE R;
} COLOR;
/// 주석
[uuid(4d00c0d1-9434-4eb6-8078-8697a560334f), object, pointer_default(unique)]
interface IFoo : IUnknown {
  [propget] HRESULT IsVisible([out, retval] BOOL* isVisible);
  [propput] HRESULT IsVisible([in] BOOL isVisible);
  HRESULT Create(
    HWND parentWindow,
    [in] LPCWSTR const uri,
    [out, retval] IFoo** result);
  HRESULT Close();
}
}
"#;

    #[test]
    fn sample() {
        let idl = parse(SAMPLE).unwrap();
        assert_eq!(idl.enums[0].values, vec![("KINDS_A".into(), 1), ("KINDS_B".into(), 2), ("KINDS_C".into(), 3)]);
        assert_eq!(idl.structs[0].fields[1], ("R".into(), Type { base: "BYTE".into(), ptr: 0 }));
        let f = &idl.interfaces[0];
        assert_eq!(f.iid, "4d00c0d1-9434-4eb6-8078-8697a560334f");
        assert_eq!(f.base, "IUnknown");
        let names: Vec<_> = f.methods.iter().map(|m| m.c_name()).collect();
        assert_eq!(names, ["get_IsVisible", "put_IsVisible", "Create", "Close"]);
        let c = &f.methods[2];
        assert_eq!(c.params[0].dir, Dir::In);
        assert_eq!(c.params[1].ty, Type { base: "LPCWSTR".into(), ptr: 0 });
        assert!(c.params[2].retval);
        assert_eq!(c.params[2].ty, Type { base: "IFoo".into(), ptr: 2 });
    }

    #[test]
    fn real_sdk_idl() {
        let src = include_str!("../../../third_party/webview2/WebView2.idl");
        let idl = parse(src).unwrap();
        // 2026-12 SDK 1.0.4370.26 기준
        assert_eq!(idl.interfaces.len(), 297);
        assert_eq!(idl.enums.len() + idl.structs.len(), 53);
        let c = idl.interface("ICoreWebView2Controller").unwrap();
        assert_eq!(c.iid, "4d00c0d1-9434-4eb6-8078-8697a560334f");
        // 모든 기반 인터페이스는 IDL 안에 있거나 IUnknown
        for i in &idl.interfaces {
            assert!(i.base == "IUnknown" || idl.interface(&i.base).is_some(), "{} : {}", i.name, i.base);
            for m in &i.methods {
                assert_eq!(m.ret, "HRESULT", "{}::{}", i.name, m.name);
            }
        }
    }
}
