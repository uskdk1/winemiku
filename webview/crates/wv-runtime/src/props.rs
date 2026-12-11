//! 속성 get/put 구현을 줄이는 매크로. 모두 `Obj<$cls>` 의 `inner` 필드를 쓴다.

/// `Cell<T>` 필드의 get/put (T: Copy, IDL 타입 그대로)
macro_rules! prop {
    ($vt:ident, $iface:ident, $cls:ty, $get:ident, $put:ident, $field:ident: $t:ty) => {{
        unsafe extern "system" fn g(this: *mut wv_com::c_void, v: *mut $t) -> wv_com::HRESULT {
            wv_com::strings::out_val(v, wv_com::Obj::<$cls>::from_this(this).inner.$field.get())
        }
        unsafe extern "system" fn p(this: *mut wv_com::c_void, v: $t) -> wv_com::HRESULT {
            wv_com::Obj::<$cls>::from_this(this).inner.$field.set(v);
            wv_com::S_OK
        }
        wv_com::set!($vt, $iface, $get, g);
        wv_com::set!($vt, $iface, $put, p);
    }};
}

/// `RefCell<String>` 필드의 get/put (LPWSTR)
macro_rules! str_prop {
    ($vt:ident, $iface:ident, $cls:ty, $get:ident, $put:ident, $field:ident) => {{
        unsafe extern "system" fn g(this: *mut wv_com::c_void, v: *mut wv_com::LPWSTR) -> wv_com::HRESULT {
            wv_com::strings::out_str(v, &wv_com::Obj::<$cls>::from_this(this).inner.$field.borrow())
        }
        unsafe extern "system" fn p(this: *mut wv_com::c_void, v: wv_com::LPCWSTR) -> wv_com::HRESULT {
            *wv_com::Obj::<$cls>::from_this(this).inner.$field.borrow_mut() = wv_com::strings::from_wide(v);
            wv_com::S_OK
        }
        wv_com::set!($vt, $iface, $get, g);
        wv_com::set!($vt, $iface, $put, p);
    }};
}

/// 읽기 전용 값: `getter!(vt, I, Cls, get_X: T, |me| 식)`
macro_rules! getter {
    ($vt:ident, $iface:ident, $cls:ty, $get:ident: $t:ty, |$me:ident| $e:expr) => {{
        unsafe extern "system" fn g(this: *mut wv_com::c_void, v: *mut $t) -> wv_com::HRESULT {
            let $me = &wv_com::Obj::<$cls>::from_this(this).inner;
            wv_com::strings::out_val(v, $e)
        }
        wv_com::set!($vt, $iface, $get, g);
    }};
}

/// 읽기 전용 문자열: `str_getter!(vt, I, Cls, get_X, |me| String 식)`
macro_rules! str_getter {
    ($vt:ident, $iface:ident, $cls:ty, $get:ident, |$me:ident| $e:expr) => {{
        unsafe extern "system" fn g(this: *mut wv_com::c_void, v: *mut wv_com::LPWSTR) -> wv_com::HRESULT {
            let $me = &wv_com::Obj::<$cls>::from_this(this).inner;
            wv_com::strings::out_str(v, &$e)
        }
        wv_com::set!($vt, $iface, $get, g);
    }};
}

/// 이벤트 발생: 등록된 처리기마다 `Invoke(sender, args)`
macro_rules! fire {
    ($events:expr, $name:literal, $handler:ident, $sender:expr, $args:expr) => {{
        let sender: *mut wv_com::c_void = $sender;
        let args: *mut wv_com::c_void = $args;
        for h in $events.handlers($name) {
            #[allow(unused_unsafe)]
            let hr = unsafe { wv_com::com_call!(h.as_ptr(), $handler, Invoke, sender, args) };
            if hr < 0 {
                wv_com::wvlog!("{} 처리기가 {hr:#x} 를 돌려줌", $name);
            }
        }
    }};
}
