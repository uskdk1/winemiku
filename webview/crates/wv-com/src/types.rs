//! 생성된 정의가 쓰는 기본 타입과 HRESULT 상수.

pub use core::ffi::c_void;

#[repr(C)]
#[derive(Clone, Copy, PartialEq, Eq, Hash, Default)]
pub struct GUID {
    pub data1: u32,
    pub data2: u16,
    pub data3: u16,
    pub data4: [u8; 8],
}

impl GUID {
    pub const fn from_u128(v: u128) -> Self {
        GUID {
            data1: (v >> 96) as u32,
            data2: (v >> 80) as u16,
            data3: (v >> 64) as u16,
            data4: (v as u64).to_be_bytes(),
        }
    }
}

impl core::fmt::Debug for GUID {
    fn fmt(&self, f: &mut core::fmt::Formatter<'_>) -> core::fmt::Result {
        let d = &self.data4;
        write!(
            f,
            "{:08x}-{:04x}-{:04x}-{:02x}{:02x}-{:02x}{:02x}{:02x}{:02x}{:02x}{:02x}",
            self.data1, self.data2, self.data3, d[0], d[1], d[2], d[3], d[4], d[5], d[6], d[7]
        )
    }
}

pub type HRESULT = i32;
pub type BOOL = i32;
pub type LPWSTR = *mut u16;
pub type LPCWSTR = *const u16;
pub type HWND = *mut c_void;
pub type HANDLE = *mut c_void;
pub type HCURSOR = *mut c_void;

#[repr(C)]
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub struct POINT {
    pub x: i32,
    pub y: i32,
}

#[repr(C)]
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub struct RECT {
    pub left: i32,
    pub top: i32,
    pub right: i32,
    pub bottom: i32,
}

#[repr(C)]
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq, Hash)]
pub struct EventRegistrationToken {
    pub value: i64,
}

/// 내용은 직접 다루지 않는다 (크기만 맞춘다: x64 24바이트, x86 16바이트)
#[repr(C)]
#[derive(Clone, Copy, Debug, Default, PartialEq)]
pub struct VARIANT {
    pub vt: u16,
    pub reserved: [u16; 3],
    pub data: [usize; 2],
}

pub const S_OK: HRESULT = 0;
pub const S_FALSE: HRESULT = 1;
pub const E_NOTIMPL: HRESULT = 0x8000_4001u32 as i32;
pub const E_NOINTERFACE: HRESULT = 0x8000_4002u32 as i32;
pub const E_POINTER: HRESULT = 0x8000_4003u32 as i32;
pub const E_ABORT: HRESULT = 0x8000_4004u32 as i32;
pub const E_FAIL: HRESULT = 0x8000_4005u32 as i32;
pub const E_UNEXPECTED: HRESULT = 0x8000_FFFFu32 as i32;
pub const E_OUTOFMEMORY: HRESULT = 0x8007_000Eu32 as i32;
pub const E_INVALIDARG: HRESULT = 0x8007_0057u32 as i32;

pub const IID_IUNKNOWN: GUID = GUID::from_u128(0x00000000_0000_0000_c000_000000000046);

/// 미구현 슬롯에 들어가는 함수 (인자는 this 하나만 받는다).
/// x64 는 호출자가 스택을 정리하므로 실제 인자 수가 달라도 안전하다.
/// x86 stdcall 은 피호출자가 정리하므로, 32비트 빌드에서는 stub 을 인자 크기별로 따로 만들어야 한다 (지금은 x64 만).
pub type StubFn = unsafe extern "system" fn(*mut c_void) -> HRESULT;
