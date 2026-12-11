//! 호스트 객체: 앱이 AddHostObjectToScript 로 준 IDispatch 를 페이지 요청(wv_proto::hostobj)대로 부른다.
//! UI 스레드에서만 쓴다 (on_host → HostCall).

use std::cell::RefCell;
use wv_com::*;
use wv_proto::hostobj::{self, Req, Val};
use wv_proto::json::Json;

const IID_IDISPATCH: GUID = GUID::from_u128(0x00020400_0000_0000_c000_000000000046);
const IID_NULL: GUID = GUID::from_u128(0);
const LOCALE_USER_DEFAULT: u32 = 0x0400;
const DISPATCH_METHOD: u16 = 1;
const DISPATCH_PROPERTYGET: u16 = 2;
const DISPATCH_PROPERTYPUT: u16 = 4;
const DISPID_PROPERTYPUT: i32 = -3;
const DISP_E_EXCEPTION: HRESULT = 0x8002_0009u32 as i32;

const VT_EMPTY: u16 = 0;
const VT_NULL: u16 = 1;
const VT_I2: u16 = 2;
const VT_I4: u16 = 3;
const VT_R4: u16 = 4;
const VT_R8: u16 = 5;
const VT_BSTR: u16 = 8;
const VT_DISPATCH: u16 = 9;
const VT_BOOL: u16 = 11;
const VT_UNKNOWN: u16 = 13;
const VT_I1: u16 = 16;
const VT_UI1: u16 = 17;
const VT_UI2: u16 = 18;
const VT_UI4: u16 = 19;
const VT_I8: u16 = 20;
const VT_UI8: u16 = 21;
const VT_INT: u16 = 22;
const VT_UINT: u16 = 23;

#[repr(C)]
struct DispParams {
    args: *mut VARIANT,
    named: *mut i32,
    n_args: u32,
    n_named: u32,
}

#[repr(C)]
struct ExcepInfo {
    code: u16,
    reserved: u16,
    source: *mut u16,
    description: *mut u16,
    help_file: *mut u16,
    help_context: u32,
    reserved2: *mut c_void,
    deferred: *mut c_void,
    scode: i32,
}

#[link(name = "oleaut32")]
extern "system" {
    fn SysAllocStringLen(s: *const u16, n: u32) -> *mut u16;
    fn SysStringLen(s: *const u16) -> u32;
    fn SysFreeString(s: *mut u16);
    fn VariantClear(v: *mut VARIANT) -> HRESULT;
    fn VariantChangeType(dst: *mut VARIANT, src: *const VARIANT, flags: u16, vt: u16) -> HRESULT;
}

type GetIDsOfNames = unsafe extern "system" fn(*mut c_void, *const GUID, *const *const u16, u32, u32, *mut i32) -> HRESULT;
type Invoke = unsafe extern "system" fn(
    *mut c_void,
    i32,
    *const GUID,
    u32,
    u16,
    *mut DispParams,
    *mut VARIANT,
    *mut ExcepInfo,
    *mut u32,
) -> HRESULT;

// ---- VARIANT 읽고 쓰기 (자료 영역은 x86·x64 모두 8번째 바이트부터) ----

unsafe fn data_ptr(v: *mut VARIANT) -> *mut u8 {
    (v as *mut u8).add(8)
}

unsafe fn put<T>(v: *mut VARIANT, vt: u16, x: T) {
    std::ptr::write_bytes(v as *mut u8, 0, std::mem::size_of::<VARIANT>());
    (*v).vt = vt;
    (data_ptr(v) as *mut T).write_unaligned(x);
}

unsafe fn get<T: Copy>(v: *const VARIANT) -> T {
    (data_ptr(v as *mut VARIANT) as *const T).read_unaligned()
}

fn bstr(s: &str) -> *mut u16 {
    let w: Vec<u16> = s.encode_utf16().collect();
    unsafe { SysAllocStringLen(w.as_ptr(), w.len() as u32) }
}

unsafe fn from_bstr(p: *const u16) -> String {
    if p.is_null() {
        return String::new();
    }
    String::from_utf16_lossy(std::slice::from_raw_parts(p, SysStringLen(p) as usize))
}

pub struct HostObjects {
    roots: RefCell<Vec<(String, ComPtr)>>,
    /// 원격 객체 번호 = 위치 + 1
    objects: RefCell<Vec<ComPtr>>,
}

impl Default for HostObjects {
    fn default() -> Self {
        HostObjects { roots: Default::default(), objects: Default::default() }
    }
}

impl HostObjects {
    /// AddHostObjectToScript 의 VARIANT (VT_DISPATCH / VT_UNKNOWN 만)
    pub unsafe fn add(&self, name: String, v: *const VARIANT) -> HRESULT {
        if v.is_null() {
            return E_INVALIDARG;
        }
        let vt = (*v).vt;
        if vt != VT_DISPATCH && vt != VT_UNKNOWN {
            wvlog!("AddHostObjectToScript({name}): IDispatch 가 아닌 VARIANT vt={vt}");
            return E_INVALIDARG;
        }
        let Some(unk) = ComPtr::from_borrowed(get::<*mut c_void>(v)) else { return E_INVALIDARG };
        let Some(d) = unk.query(&IID_IDISPATCH) else {
            wvlog!("AddHostObjectToScript({name}): IDispatch 아님");
            return E_INVALIDARG;
        };
        let mut r = self.roots.borrow_mut();
        r.retain(|(n, _)| *n != name);
        r.push((name, d));
        S_OK
    }

    pub fn remove(&self, name: &str) {
        self.roots.borrow_mut().retain(|(n, _)| n != name);
    }

    fn register(&self, d: ComPtr) -> u64 {
        let mut o = self.objects.borrow_mut();
        if let Some(i) = o.iter().position(|x| x.as_ptr() == d.as_ptr()) {
            return i as u64 + 1;
        }
        o.push(d);
        o.len() as u64
    }

    fn object(&self, id: u64) -> Option<ComPtr> {
        self.objects.borrow().get((id as usize).checked_sub(1)?).cloned()
    }

    /// 페이지 요청 하나 처리 → 응답 JSON
    pub fn handle(&self, req: &str) -> String {
        let Some(r) = hostobj::parse_req(req) else { return hostobj::reply_err("잘못된 요청") };
        let res = unsafe {
            match r {
                Req::Root { name } => {
                    let d = self.roots.borrow().iter().find(|(n, _)| *n == name).map(|(_, d)| d.clone());
                    Ok(match d {
                        Some(d) => Val::Object(self.register(d)),
                        None => Val::Undefined,
                    })
                }
                Req::Get { obj, name } => self.with_obj(obj, |d| self.get_prop(d, &name)),
                Req::Set { obj, name, value } => self.with_obj(obj, |d| self.set_prop(d, &name, &value)),
                Req::Call { obj, name, args } => self.with_obj(obj, |d| self.call(d, &name, &args)),
            }
        };
        match res {
            Ok(v) => hostobj::reply_ok(v),
            Err(e) => hostobj::reply_err(&e),
        }
    }

    fn with_obj(&self, id: u64, f: impl FnOnce(&ComPtr) -> Result<Val, String>) -> Result<Val, String> {
        let d = self.object(id).ok_or_else(|| format!("없는 객체 {id}"))?;
        f(&d)
    }

    unsafe fn dispid(&self, d: &ComPtr, name: &str) -> Result<i32, HRESULT> {
        if name.is_empty() {
            return Ok(0); // DISPID_VALUE
        }
        let f: GetIDsOfNames = std::mem::transmute(slot(d.as_ptr(), 5));
        let w = wv_com::strings::wide(name);
        let p = w.as_ptr();
        let mut id = 0;
        let hr = f(d.as_ptr(), &IID_NULL, &p, 1, LOCALE_USER_DEFAULT, &mut id);
        if hr < 0 {
            Err(hr)
        } else {
            Ok(id)
        }
    }

    unsafe fn invoke(&self, d: &ComPtr, id: i32, flags: u16, args: &mut [VARIANT], named: Option<i32>) -> Result<VARIANT, (HRESULT, String)> {
        let f: Invoke = std::mem::transmute(slot(d.as_ptr(), 6));
        let mut named_id = named.unwrap_or(0);
        let mut params = DispParams {
            args: if args.is_empty() { std::ptr::null_mut() } else { args.as_mut_ptr() },
            named: if named.is_some() { &mut named_id } else { std::ptr::null_mut() },
            n_args: args.len() as u32,
            n_named: named.is_some() as u32,
        };
        let mut result: VARIANT = std::mem::zeroed();
        let mut ex: ExcepInfo = std::mem::zeroed();
        let mut arg_err = 0u32;
        let hr = f(d.as_ptr(), id, &IID_NULL, LOCALE_USER_DEFAULT, flags, &mut params, &mut result, &mut ex, &mut arg_err);
        let msg = if hr == DISP_E_EXCEPTION {
            let m = from_bstr(ex.description);
            SysFreeString(ex.source);
            SysFreeString(ex.description);
            SysFreeString(ex.help_file);
            m
        } else {
            String::new()
        };
        if hr < 0 {
            VariantClear(&mut result);
            Err((hr, msg))
        } else {
            Ok(result)
        }
    }

    unsafe fn get_prop(&self, d: &ComPtr, name: &str) -> Result<Val, String> {
        let id = match self.dispid(d, name) {
            Ok(id) => id,
            Err(_) => return Ok(Val::Undefined),
        };
        match self.invoke(d, id, DISPATCH_PROPERTYGET, &mut [], None) {
            Ok(mut v) => {
                let r = self.to_val(&v);
                VariantClear(&mut v);
                Ok(r)
            }
            // 속성 읽기가 예외를 던짐 → 오류. 그 밖의 실패(인자 수 등)는 메서드로 본다
            Err((hr, msg)) if hr == DISP_E_EXCEPTION => Err(format!("{name}: {msg}")),
            Err(_) => Ok(Val::Method),
        }
    }

    unsafe fn set_prop(&self, d: &ComPtr, name: &str, value: &Json) -> Result<Val, String> {
        let id = self.dispid(d, name).map_err(|hr| format!("{name} 없음 ({hr:#x})"))?;
        let mut a = [self.to_variant(value)];
        let r = self.invoke(d, id, DISPATCH_PROPERTYPUT, &mut a, Some(DISPID_PROPERTYPUT));
        VariantClear(&mut a[0]);
        r.map(|mut v| {
            VariantClear(&mut v);
            Val::Undefined
        })
        .map_err(|(hr, m)| format!("{name} = … 실패 {hr:#x} {m}"))
    }

    unsafe fn call(&self, d: &ComPtr, name: &str, args: &[Json]) -> Result<Val, String> {
        let id = self.dispid(d, name).map_err(|hr| format!("{name} 없음 ({hr:#x})"))?;
        // DISPPARAMS 의 인자는 뒤에서부터
        let mut a: Vec<VARIANT> = args.iter().rev().map(|j| self.to_variant(j)).collect();
        let r = self.invoke(d, id, DISPATCH_METHOD | DISPATCH_PROPERTYGET, &mut a, None);
        for v in &mut a {
            VariantClear(v);
        }
        match r {
            Ok(mut v) => {
                let r = self.to_val(&v);
                VariantClear(&mut v);
                Ok(r)
            }
            Err((hr, m)) => Err(format!("{name}(…) 실패 {hr:#x} {m}")),
        }
    }

    unsafe fn to_variant(&self, j: &Json) -> VARIANT {
        let mut v: VARIANT = std::mem::zeroed();
        if let Some(id) = hostobj::as_object_ref(j) {
            if let Some(d) = self.object(id) {
                put(&mut v, VT_DISPATCH, d.into_raw());
                return v;
            }
        }
        match j {
            Json::Null => put(&mut v, VT_EMPTY, 0u64),
            Json::Bool(b) => put(&mut v, VT_BOOL, if *b { -1i16 } else { 0i16 }),
            Json::Num(n) if n.fract() == 0.0 && *n >= i32::MIN as f64 && *n <= i32::MAX as f64 => put(&mut v, VT_I4, *n as i32),
            Json::Num(n) => put(&mut v, VT_R8, *n),
            Json::Str(s) => put(&mut v, VT_BSTR, bstr(s)),
            // 배열·객체는 JSON 문자열로 넘긴다 (WebView2 는 SAFEARRAY 로 넘기지만 아직 안 함)
            other => put(&mut v, VT_BSTR, bstr(&other.to_json())),
        }
        v
    }

    unsafe fn to_val(&self, v: &VARIANT) -> Val {
        let n = |x: f64| Val::Json(Json::Num(x));
        match v.vt {
            VT_EMPTY | VT_NULL => Val::Json(Json::Null),
            VT_BOOL => Val::Json(Json::Bool(get::<i16>(v) != 0)),
            VT_I1 => n(get::<i8>(v) as f64),
            VT_UI1 => n(get::<u8>(v) as f64),
            VT_I2 => n(get::<i16>(v) as f64),
            VT_UI2 => n(get::<u16>(v) as f64),
            VT_I4 | VT_INT => n(get::<i32>(v) as f64),
            VT_UI4 | VT_UINT => n(get::<u32>(v) as f64),
            VT_I8 => n(get::<i64>(v) as f64),
            VT_UI8 => n(get::<u64>(v) as f64),
            VT_R4 => n(get::<f32>(v) as f64),
            VT_R8 => n(get::<f64>(v)),
            VT_BSTR => Val::Json(Json::Str(from_bstr(get::<*const u16>(v)))),
            VT_DISPATCH | VT_UNKNOWN => match ComPtr::from_borrowed(get::<*mut c_void>(v)).and_then(|u| u.query(&IID_IDISPATCH)) {
                Some(d) => Val::Object(self.register(d)),
                None => Val::Json(Json::Null),
            },
            vt => {
                // 그 밖의 형식은 문자열로 바꿔 본다
                let mut s: VARIANT = std::mem::zeroed();
                if VariantChangeType(&mut s, v, 0, VT_BSTR) >= 0 {
                    let r = Val::Json(Json::Str(from_bstr(get::<*const u16>(&s))));
                    VariantClear(&mut s);
                    r
                } else {
                    wvlog!("호스트 객체: 바꿀 수 없는 VARIANT vt={vt:#x}");
                    Val::Json(Json::Null)
                }
            }
        }
    }
}
