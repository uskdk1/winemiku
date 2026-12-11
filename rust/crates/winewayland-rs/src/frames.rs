//! 다른 프로세스의 최상위 창 아래에 있는 창의 그림을 전달하는 규칙.
//!
//! X11 은 남의 창에 바로 그릴 수 있지만 Wayland 버퍼는 프로세스 안에만 있다. 그리는 쪽(생산자)은
//! 창마다 공유 메모리 슬롯 3개를 돌려 쓰며 프레임 설명자를 wineserver 가 이어 준 소켓으로 보내고,
//! 최상위 창의 프로세스(수신자)는 그 슬롯을 `wl_shm` 버퍼로 하위 표면에 얹은 뒤 컴포지터가 놓아 주면
//! 슬롯을 돌려준다. 구조는 GE-Proton 이 쓰는 wine-wineland(Erhan Bilgili)의 hwnd_dmabuf 다리를 따른다.
//!
//! 여기에는 슬롯·토큰·세대 관리, 설명자 검증, 버퍼 캐시, 배치 계산만 둔다. 소켓·section·Wayland 호출은
//! C(`hwnd_frames.c`)가 한다.

use crate::geom::RawRect;
use std::sync::atomic::{AtomicU64, Ordering};
use std::sync::Mutex;
use wine_ffi::ffi_guard;

/// 생산자가 돌려 쓰는 슬롯 수
pub const RING_SIZE: usize = 3;
/// 한 변의 최대 길이
pub const MAX_EXTENT: u32 = 8192;
pub const DESC_VERSION_V1: u32 = 1;
pub const MAX_DIRTY_RECTS: usize = 7;
pub const MAX_PLANES: usize = 4;

pub const FLAG_STABLE_SLOT: u32 = 0x1;
pub const FLAG_SHM: u32 = 0x2;

pub const SHM_XRGB8888: u32 = 0x3432_5258;
pub const SHM_ARGB8888: u32 = 0x3432_5241;
pub const ALPHA_MODE_IGNORE: u32 = 3;

pub const RELEASE_PRESENTED: u32 = 0x1;
pub const RELEASE_FAILED: u32 = 0x2;
pub const RELEASE_DROPPED: u32 = 0x4;
pub const RELEASE_ORPHANED: u32 = 0x8;

pub const FRAME_OPENED: u32 = 0x1;

/// `hwnd_dmabuf_frame_desc_t` (protocol.def)
#[repr(C)]
#[derive(Debug, Clone, Copy, Default, PartialEq, Eq)]
pub struct FrameDesc {
    pub version: u32,
    pub flags: u32,
    pub width: u32,
    pub height: u32,
    pub fourcc: u32,
    pub stride: u32,
    pub offset: u32,
    pub frame_seq: u32,
    pub ring_generation: u32,
    pub image_id: u32,
    pub sync_fd_kind: u32,
    pub dirty_count: u32,
    pub dirty_rects: [[u16; 4]; MAX_DIRTY_RECTS],
    pub modifier: u64,
    pub producer_unique_id: u64,
    pub sync_timeline_point: u64,
    pub release_token: u64,
    pub dxgi_format: u32,
    pub alpha_mode: u32,
    pub color_space: u32,
    pub plane_count: u32,
    pub plane_offsets: [u32; MAX_PLANES],
    pub plane_strides: [u32; MAX_PLANES],
}

/// `hwnd_dmabuf_release_t` (wine/hwnd_dmabuf.h)
#[repr(C)]
#[derive(Debug, Clone, Copy, Default, PartialEq, Eq)]
pub struct Release {
    pub producer_unique_id: u64,
    pub release_token: u64,
    pub flags: u32,
    pub image_id: u32,
    pub ring_generation: u32,
    pub reserved: u32,
    pub frame_seq: u32,
    pub presentation_flags: u32,
    pub presented_ns: u64,
    pub refresh_ns: u64,
    pub refresh_count: u64,
}

/// `hwnd_dmabuf_frame_info_t` (protocol.def). 사각형은 최상위 창 client 영역 기준.
#[repr(C)]
#[derive(Debug, Clone, Copy, Default, PartialEq, Eq)]
pub struct FrameInfo {
    pub hwnd: u32,
    pub host_hwnd: u32,
    pub window: RawRect,
    pub client: RawRect,
    pub style: u32,
    pub ex_style: u32,
    pub dpi: u32,
    pub alpha: u32,
    pub frame_seq: u32,
    pub opened: u32,
    pub visible: RawRect,
    pub visible_rects: u32,
    pub reserved: u32,
}

fn rect_is_empty(r: RawRect) -> bool {
    r.left >= r.right || r.top >= r.bottom
}

fn intersect(a: RawRect, b: RawRect) -> RawRect {
    RawRect {
        left: a.left.max(b.left),
        top: a.top.max(b.top),
        right: a.right.min(b.right),
        bottom: a.bottom.min(b.bottom),
    }
}

fn union(a: RawRect, b: RawRect) -> RawRect {
    if rect_is_empty(a) {
        return b;
    }
    if rect_is_empty(b) {
        return a;
    }
    RawRect {
        left: a.left.min(b.left),
        top: a.top.min(b.top),
        right: a.right.max(b.right),
        bottom: a.bottom.max(b.bottom),
    }
}

// ---------------------------------------------------------------------------
// 생산자
// ---------------------------------------------------------------------------

static NEXT_PRODUCER_ID: AtomicU64 = AtomicU64::new(0);

/// 0 이 아닌 새 생산자 id. 0 은 "없음"이다.
fn next_producer_id() -> u64 {
    loop {
        let id = NEXT_PRODUCER_ID.fetch_add(1, Ordering::Relaxed).wrapping_add(1);
        if id != 0 {
            return id;
        }
    }
}

#[derive(Debug, Clone, Copy, Default, PartialEq, Eq)]
struct Slot {
    /// 수신자가 들고 있음
    busy: bool,
    /// 들고 있는 프레임의 토큰
    token: u64,
    /// 한 번이라도 채웠는지. 아니면 전체를 복사한다
    filled: bool,
    /// 마지막으로 채운 뒤 바뀐 부분
    damage: RawRect,
}

/// 그리는 쪽: 창 하나의 슬롯 링.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Producer {
    pub width: u32,
    pub height: u32,
    pub stride: u32,
    pub size: usize,
    unique_id: u64,
    generation: u32,
    frame_seq: u32,
    next_token: u64,
    lost: bool,
    argb: bool,
    slots: [Slot; RING_SIZE],
}

impl Producer {
    pub fn new(width: i32, height: i32) -> Option<Self> {
        let (w, h) = (u32::try_from(width).ok()?, u32::try_from(height).ok()?);
        if !(1..=MAX_EXTENT).contains(&w) || !(1..=MAX_EXTENT).contains(&h) {
            return None;
        }
        let stride = w * 4;
        Some(Self {
            width: w,
            height: h,
            stride,
            size: stride as usize * h as usize,
            unique_id: 0,
            generation: 0,
            frame_seq: 0,
            next_token: 0,
            lost: false,
            argb: false,
            slots: [Slot::default(); RING_SIZE],
        })
    }

    fn bounds(&self) -> RawRect {
        RawRect {
            left: 0,
            top: 0,
            right: self.width as i32,
            bottom: self.height as i32,
        }
    }

    /// 이 표면은 알파가 있는 그림이다(이후 프레임은 ARGB 로 보낸다). 첫 프레임을 보내기 전에만 부른다:
    /// 슬롯의 wl_buffer 형식은 수신자가 처음 가져올 때 정해진다.
    pub fn set_argb(&mut self) {
        self.argb = true;
    }

    pub fn is_lost(&self) -> bool {
        self.lost
    }

    /// 채널이 닫혔거나 표면이 바뀌어 더 보내지 않는다.
    pub fn set_lost(&mut self) {
        self.lost = true;
    }

    /// 채널을 새로 열었다: 새 생산자 id·세대로 시작하고, 수신자가 들고 있던 슬롯은 잊는다.
    pub fn channel_opened(&mut self) {
        self.unique_id = next_producer_id();
        self.generation = self.generation.wrapping_add(1).max(1);
        for slot in &mut self.slots {
            slot.busy = false;
            slot.token = 0;
        }
    }

    pub fn unique_id(&self) -> u64 {
        self.unique_id
    }

    /// 그린 부분을 모든 슬롯의 손상 영역에 더한다.
    pub fn add_damage(&mut self, dirty: RawRect) {
        let dirty = intersect(dirty, self.bounds());
        if rect_is_empty(dirty) {
            return;
        }
        for slot in &mut self.slots {
            slot.damage = union(slot.damage, dirty);
        }
    }

    /// 수신자가 돌려준 슬롯. 이 생산자의 것이고 토큰이 맞을 때만 받는다.
    pub fn release(&mut self, rel: &Release) -> bool {
        if rel.producer_unique_id != self.unique_id || rel.ring_generation != self.generation {
            return false;
        }
        let Some(slot) = self.slots.get_mut(rel.image_id as usize) else {
            return false;
        };
        if !slot.busy || slot.token == 0 || slot.token != rel.release_token {
            return false;
        }
        slot.busy = false;
        slot.token = 0;
        true
    }

    /// 쓸 슬롯과 그 슬롯에 복사할 부분. 빈 슬롯이 없으면 `None` (다음 flush 까지 손상 유지).
    pub fn begin(&self) -> Option<(usize, RawRect)> {
        let index = self.slots.iter().position(|s| !s.busy)?;
        let slot = &self.slots[index];
        let copy = if slot.filled {
            slot.damage
        } else {
            self.bounds()
        };
        Some((index, copy))
    }

    fn next_token(&mut self) -> u64 {
        self.next_token = self.next_token.wrapping_add(1);
        if self.next_token == 0 {
            self.next_token = 1;
        }
        self.next_token
    }

    /// 슬롯을 채웠다: 수신자에게 넘길 설명자를 만들고 슬롯을 "들고 있음"으로 둔다.
    pub fn commit(&mut self, index: usize, dirty: RawRect) -> Option<FrameDesc> {
        if index >= RING_SIZE || self.slots[index].busy {
            return None;
        }
        let token = self.next_token();
        self.frame_seq = self.frame_seq.wrapping_add(1);
        let slot = &mut self.slots[index];
        slot.busy = true;
        slot.token = token;
        slot.filled = true;
        slot.damage = RawRect::default();

        let mut desc = FrameDesc {
            version: DESC_VERSION_V1,
            flags: FLAG_SHM | FLAG_STABLE_SLOT,
            width: self.width,
            height: self.height,
            fourcc: if self.argb { SHM_ARGB8888 } else { SHM_XRGB8888 },
            stride: self.stride,
            frame_seq: self.frame_seq,
            ring_generation: self.generation,
            image_id: index as u32,
            producer_unique_id: self.unique_id,
            release_token: token,
            alpha_mode: ALPHA_MODE_IGNORE,
            plane_count: 1,
            ..Default::default()
        };
        desc.plane_strides[0] = self.stride;
        let dirty = intersect(dirty, self.bounds());
        if !rect_is_empty(dirty) {
            desc.dirty_count = 1;
            desc.dirty_rects[0] = [
                dirty.left.min(0xffff) as u16,
                dirty.top.min(0xffff) as u16,
                dirty.right.min(0xffff) as u16,
                dirty.bottom.min(0xffff) as u16,
            ];
        }
        Some(desc)
    }

    /// 보내지 못했다: 슬롯 내용은 최신이니 손상 없이 비운다.
    pub fn publish_failed(&mut self, index: usize) {
        if let Some(slot) = self.slots.get_mut(index) {
            slot.busy = false;
            slot.token = 0;
        }
    }
}

#[repr(C)]
#[derive(Debug, Clone, Copy, Default)]
pub struct ProducerLayout {
    pub width: i32,
    pub height: i32,
    pub stride: i32,
    pub slots: i32,
    pub size: usize,
}

/// C 가 갖는 생산자. 그리는 스레드와 표면을 버리는 스레드가 함께 만지므로 잠근다.
pub type ProducerHandle = Mutex<Producer>;

/// `p` 를 잠그고 `f` 를 부른다.
///
/// # Safety
/// `p` 는 `winewayland_frames_producer_new` 의 결과로 아직 해제되지 않았어야 한다.
unsafe fn with_producer<R>(p: *const ProducerHandle, f: impl FnOnce(&mut Producer) -> R) -> R {
    let mut guard = (*p).lock().unwrap_or_else(|e| e.into_inner());
    f(&mut guard)
}

/// 반환값은 `winewayland_frames_producer_free` 로만 해제한다. 전달할 수 없는 크기면 null.
#[no_mangle]
pub extern "C" fn winewayland_frames_producer_new(width: i32, height: i32) -> *mut ProducerHandle {
    ffi_guard("winewayland_frames_producer_new", std::ptr::null_mut(), || {
        Producer::new(width, height).map_or(std::ptr::null_mut(), |p| Box::into_raw(Box::new(Mutex::new(p))))
    })
}

/// # Safety
/// `p` 는 `winewayland_frames_producer_new` 의 결과이거나 null.
#[no_mangle]
pub unsafe extern "C" fn winewayland_frames_producer_free(p: *mut ProducerHandle) {
    ffi_guard("winewayland_frames_producer_free", (), || {
        if !p.is_null() {
            drop(Box::from_raw(p));
        }
    })
}

/// # Safety
/// `p` 는 살아 있는 생산자.
#[no_mangle]
pub unsafe extern "C" fn winewayland_frames_producer_layout(p: *const ProducerHandle) -> ProducerLayout {
    ffi_guard("winewayland_frames_producer_layout", ProducerLayout::default(), || {
        with_producer(p, |p| ProducerLayout {
            width: p.width as i32,
            height: p.height as i32,
            stride: p.stride as i32,
            slots: RING_SIZE as i32,
            size: p.size,
        })
    })
}

/// # Safety
/// `p` 는 살아 있는 생산자.
#[no_mangle]
pub unsafe extern "C" fn winewayland_frames_producer_is_lost(p: *const ProducerHandle) -> i32 {
    ffi_guard("winewayland_frames_producer_is_lost", 1, || {
        with_producer(p, |p| i32::from(p.is_lost()))
    })
}

/// # Safety
/// `p` 는 살아 있는 생산자.
#[no_mangle]
pub unsafe extern "C" fn winewayland_frames_producer_set_argb(p: *const ProducerHandle) {
    ffi_guard("winewayland_frames_producer_set_argb", (), || with_producer(p, |p| p.set_argb()))
}

/// # Safety
/// `p` 는 살아 있는 생산자.
#[no_mangle]
pub unsafe extern "C" fn winewayland_frames_producer_set_lost(p: *const ProducerHandle) {
    ffi_guard("winewayland_frames_producer_set_lost", (), || with_producer(p, |p| p.set_lost()))
}

/// # Safety
/// `p` 는 살아 있는 생산자.
#[no_mangle]
pub unsafe extern "C" fn winewayland_frames_producer_channel_opened(p: *const ProducerHandle) -> u64 {
    ffi_guard("winewayland_frames_producer_channel_opened", 0, || {
        with_producer(p, |p| {
            p.channel_opened();
            p.unique_id()
        })
    })
}

/// # Safety
/// `p` 는 살아 있는 생산자.
#[no_mangle]
pub unsafe extern "C" fn winewayland_frames_producer_add_damage(p: *const ProducerHandle, dirty: RawRect) {
    ffi_guard("winewayland_frames_producer_add_damage", (), || {
        with_producer(p, |p| p.add_damage(dirty))
    })
}

/// # Safety
/// `p` 는 살아 있는 생산자, `rel` 은 읽을 수 있는 release.
#[no_mangle]
pub unsafe extern "C" fn winewayland_frames_producer_release(p: *const ProducerHandle, rel: *const Release) -> i32 {
    ffi_guard("winewayland_frames_producer_release", 0, || {
        if rel.is_null() {
            return 0;
        }
        let rel = *rel;
        with_producer(p, |p| i32::from(p.release(&rel)))
    })
}

/// 쓸 슬롯 번호(없으면 -1)와 복사할 부분.
///
/// # Safety
/// `p` 는 살아 있는 생산자, `copy` 는 쓸 수 있는 RawRect.
#[no_mangle]
pub unsafe extern "C" fn winewayland_frames_producer_begin(p: *const ProducerHandle, copy: *mut RawRect) -> i32 {
    ffi_guard("winewayland_frames_producer_begin", -1, || {
        match with_producer(p, |p| p.begin()) {
            Some((index, rect)) => {
                *copy = rect;
                index as i32
            }
            None => -1,
        }
    })
}

/// # Safety
/// `p` 는 살아 있는 생산자, `desc` 는 쓸 수 있는 설명자.
#[no_mangle]
pub unsafe extern "C" fn winewayland_frames_producer_commit(
    p: *const ProducerHandle,
    index: i32,
    dirty: RawRect,
    desc: *mut FrameDesc,
) -> i32 {
    ffi_guard("winewayland_frames_producer_commit", 0, || {
        let Ok(index) = usize::try_from(index) else { return 0 };
        match with_producer(p, |p| p.commit(index, dirty)) {
            Some(d) => {
                *desc = d;
                1
            }
            None => 0,
        }
    })
}

/// # Safety
/// `p` 는 살아 있는 생산자.
#[no_mangle]
pub unsafe extern "C" fn winewayland_frames_producer_publish_failed(p: *const ProducerHandle, index: i32) {
    ffi_guard("winewayland_frames_producer_publish_failed", (), || {
        if let Ok(index) = usize::try_from(index) {
            with_producer(p, |p| p.publish_failed(index));
        }
    })
}

/// 크기가 같으면 기존 표면을 쓰고, 다르면 빼서 돌려준 결과. 값은 C 객체 주소, 0 은 없음.
#[repr(C)]
#[derive(Debug, Clone, Copy, Default, PartialEq, Eq)]
pub struct Lookup {
    pub current: usize,
    pub stale: usize,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
struct ProducerEntry {
    hwnd: usize,
    width: i32,
    height: i32,
    surface: usize,
}

/// 그리는 쪽: 창마다 생산자 표면 하나.
#[derive(Debug, Default)]
pub struct ProducerRegistry {
    entries: Vec<ProducerEntry>,
}

impl ProducerRegistry {
    pub const fn new() -> Self {
        Self { entries: Vec::new() }
    }

    pub fn lookup(&mut self, hwnd: usize, width: i32, height: i32) -> Lookup {
        let Some(i) = self.entries.iter().position(|e| e.hwnd == hwnd) else {
            return Lookup::default();
        };
        let e = self.entries[i];
        if (e.width, e.height) == (width, height) {
            return Lookup {
                current: e.surface,
                stale: 0,
            };
        }
        self.entries.remove(i);
        Lookup {
            current: 0,
            stale: e.surface,
        }
    }

    pub fn store(&mut self, hwnd: usize, width: i32, height: i32, surface: usize) {
        self.entries.retain(|e| e.hwnd != hwnd);
        self.entries.push(ProducerEntry {
            hwnd,
            width,
            height,
            surface,
        });
    }

    pub fn take(&mut self, hwnd: usize) -> usize {
        match self.entries.iter().position(|e| e.hwnd == hwnd) {
            Some(i) => self.entries.remove(i).surface,
            None => 0,
        }
    }
}

static PRODUCERS: Mutex<ProducerRegistry> = Mutex::new(ProducerRegistry::new());

fn producers() -> std::sync::MutexGuard<'static, ProducerRegistry> {
    PRODUCERS.lock().unwrap_or_else(|e| e.into_inner())
}

#[no_mangle]
pub extern "C" fn winewayland_frames_producer_lookup(hwnd: usize, width: i32, height: i32) -> Lookup {
    ffi_guard("winewayland_frames_producer_lookup", Lookup::default(), || {
        producers().lookup(hwnd, width, height)
    })
}

#[no_mangle]
pub extern "C" fn winewayland_frames_producer_store(hwnd: usize, width: i32, height: i32, surface: usize) {
    ffi_guard("winewayland_frames_producer_store", (), || {
        producers().store(hwnd, width, height, surface)
    })
}

#[no_mangle]
pub extern "C" fn winewayland_frames_producer_take(hwnd: usize) -> usize {
    ffi_guard("winewayland_frames_producer_take", 0, || producers().take(hwnd))
}

// ---------------------------------------------------------------------------
// 수신자
// ---------------------------------------------------------------------------

/// 받은 설명자를 믿고 써도 되는지. `fd_size` 는 함께 온 fd 의 크기(없으면 0).
pub fn desc_is_valid(desc: &FrameDesc, fd_size: Option<u64>) -> bool {
    if desc.version != DESC_VERSION_V1
        || desc.flags & (FLAG_SHM | FLAG_STABLE_SLOT) != FLAG_SHM | FLAG_STABLE_SLOT
        || !(1..=MAX_EXTENT).contains(&desc.width)
        || !(1..=MAX_EXTENT).contains(&desc.height)
        || !matches!(desc.fourcc, SHM_XRGB8888 | SHM_ARGB8888)
        || desc.image_id >= 16
        || desc.producer_unique_id == 0
        || desc.release_token == 0
    {
        return false;
    }
    let Some(min_stride) = desc.width.checked_mul(4) else { return false };
    if desc.stride < min_stride || !desc.stride.is_multiple_of(4) {
        return false;
    }
    let need = desc.stride as u64 * desc.height as u64 + desc.offset as u64;
    match fd_size {
        Some(size) => need <= size && size <= i32::MAX as u64,
        None => true,
    }
}

/// 버퍼 하나. `handle` 은 C 객체 주소.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
struct Buffer {
    handle: usize,
    producer: u64,
    generation: u32,
    image_id: u32,
    width: u32,
    height: u32,
    /// 수신자가 들고 있는 프레임의 토큰 (붙였거나 붙일 예정), 0 은 없음
    token: u64,
    frame_seq: u32,
    /// 컴포지터가 들고 있음
    held: bool,
}

#[derive(Debug, Clone, PartialEq, Eq)]
struct View {
    hwnd: usize,
    toplevel: usize,
    handle: usize,
    seen: bool,
    /// 하위 표면이 붙은 `wayland_surface` 의 id, 0 은 안 붙음
    parent_id: u32,
    producer: u64,
    generation: u32,
    buffers: Vec<Buffer>,
    /// 받았지만 아직 붙이지 않은 버퍼
    pending: Option<usize>,
    /// 지금 붙어 있는 버퍼
    current: Option<usize>,
    geometry: Option<Geometry>,
    /// 하위 표면 조각들의 배치 (비면 안 보임)
    pieces: Vec<Geometry>,
    /// 부모 표면 좌표의 구멍 (보이는 영역)
    holes: Vec<RawRect>,
}

impl View {
    fn buffer_index(&self, handle: usize) -> Option<usize> {
        self.buffers.iter().position(|b| b.handle == handle)
    }
}

/// C 에 넘길 release 한 건: `view` 의 채널로 보낸다.
#[repr(C)]
#[derive(Debug, Clone, Copy, Default, PartialEq, Eq)]
pub struct ReleaseItem {
    pub view: usize,
    pub release: Release,
}

/// 목록의 창 하나에 대한 view 조회 결과
#[repr(C)]
#[derive(Debug, Clone, Copy, Default, PartialEq, Eq)]
pub struct ViewLookup {
    /// 쓸 view, 0 이면 C 가 새로 만든다
    pub view: usize,
    /// 다른 최상위 창으로 옮겨 가서 뺀 view, C 가 지운다
    pub stale: usize,
    /// 이번 갱신에서 이미 나온 창: 건너뛴다
    pub duplicate: i32,
}

/// 설명자 하나를 받았을 때 C 가 할 일
#[repr(C)]
#[derive(Debug, Clone, Copy, Default, PartialEq, Eq)]
pub struct FrameAction {
    /// `ACTION_*`
    pub kind: u32,
    /// `ACTION_REUSE` 일 때 쓸 버퍼
    pub buffer: usize,
}

pub const ACTION_IGNORE: u32 = 0;
pub const ACTION_IMPORT: u32 = 1;
pub const ACTION_REUSE: u32 = 2;

/// 최상위 창 기준 정보
#[repr(C)]
#[derive(Debug, Clone, Copy, Default, PartialEq, Eq)]
pub struct HostGeometry {
    /// 하위 표면 원점(창 좌표)에서 client 영역 원점까지
    pub client_x: i32,
    pub client_y: i32,
    pub client_width: i32,
    pub client_height: i32,
}

/// 하위 표면 배치. `dst` 는 부모 표면의 창 좌표(배율 적용 전, 크기는 1 이상).
/// `src_*` 는 `wl_fixed_t` 값(1/256 픽셀)으로, `wp_viewport.set_source` 의 조건(x,y ≥ 0,
/// w,h > 0, 버퍼 안)을 늘 만족한다. `full_source` 면 출처를 쓰지 않는다(-1 로 해제).
#[repr(C)]
#[derive(Debug, Clone, Copy, Default, PartialEq, Eq)]
pub struct Geometry {
    pub visible: i32,
    pub full_source: i32,
    pub dst: RawRect,
    pub src_x: i32,
    pub src_y: i32,
    pub src_width: i32,
    pub src_height: i32,
}

/// `wl_fixed_t` 의 1 픽셀
const FIXED_ONE: i64 = 256;

fn clamp_i32(v: i64) -> i32 {
    v.clamp(i32::MIN as i64, i32::MAX as i64) as i32
}

/// 창 좌표 구간 `[a, b)`(창 길이 `frame`) 를 버퍼 길이 `buffer` 의 고정소수점 구간으로.
/// 시작은 내림, 끝은 올림하되 버퍼 끝을 넘지 않고, 길이는 최소 1/256.
fn source_span(a: i64, b: i64, frame: i64, buffer: i64) -> (i32, i32) {
    let limit = buffer * FIXED_ONE;
    let start = (a * limit / frame).clamp(0, limit - 1);
    let end = ((b * limit + frame - 1) / frame).clamp(start + 1, limit);
    (clamp_i32(start), clamp_i32(end - start))
}

/// `FrameInfo::opened` 의 비트: 호스트가 소유한 다른 프로세스의 팝업 (최상위 창)
pub const FRAME_POPUP: u32 = 2;

/// 자식 창을 부모 표면 어디에 어떻게 얹을지. 최상위 client 영역과 보이는 영역으로 자르고,
/// 버퍼 크기가 창과 다르면(크기 조절 중) 창 크기에 맞춰 늘인다. 서버나 다른 프로세스가 준 값이라
/// 어떤 입력에도 넘치지 않게 i64 로 계산한다.
///
/// 호스트가 소유한 팝업(`FRAME_POPUP`)은 호스트 창 밖으로 나갈 수 있어 호스트 client 영역으로 자르지
/// 않고, 창 영역(`window`)을 기준으로 버퍼의 왼쪽 위를 1:1 로 잘라 쓴다 (win32u 의 표면은 창보다
/// 128 단위로 커서 늘이면 안 된다). 버퍼가 창보다 작으면 있는 만큼만 보인다.
pub fn compute_geometry(info: &FrameInfo, host: &HostGeometry, buffer_width: u32, buffer_height: u32) -> Geometry {
    let hidden = Geometry::default();
    let popup = info.opened & FRAME_POPUP != 0;
    let frame = if popup { info.window } else { info.client };
    let (fw, fh) = (
        frame.right as i64 - frame.left as i64,
        frame.bottom as i64 - frame.top as i64,
    );
    if fw <= 0
        || fh <= 0
        || !(1..=MAX_EXTENT).contains(&buffer_width)
        || !(1..=MAX_EXTENT).contains(&buffer_height)
        || info.visible_rects == 0
        || (!popup && (host.client_width <= 0 || host.client_height <= 0))
        || (popup && (fw > MAX_EXTENT as i64 || fh > MAX_EXTENT as i64))
    {
        return hidden;
    }
    let clipped = if popup {
        intersect(frame, info.visible)
    } else {
        let host_client = RawRect {
            left: 0,
            top: 0,
            right: host.client_width,
            bottom: host.client_height,
        };
        intersect(intersect(frame, host_client), info.visible)
    };
    if rect_is_empty(clipped) {
        return hidden;
    }
    // 잘린 구간을 창 원점 기준으로 (모두 0..fw / 0..fh 안)
    let (mut x0, mut x1) = (clipped.left as i64 - frame.left as i64, clipped.right as i64 - frame.left as i64);
    let (mut y0, mut y1) = (clipped.top as i64 - frame.top as i64, clipped.bottom as i64 - frame.top as i64);
    let (src_x, src_width, src_y, src_height);
    let mut full = false;
    if popup {
        // 1:1, 버퍼 밖은 없다
        x1 = x1.min(buffer_width as i64);
        y1 = y1.min(buffer_height as i64);
        x0 = x0.min(x1);
        y0 = y0.min(y1);
        if x0 >= x1 || y0 >= y1 {
            return hidden;
        }
        src_x = clamp_i32(x0 * FIXED_ONE);
        src_y = clamp_i32(y0 * FIXED_ONE);
        src_width = clamp_i32((x1 - x0) * FIXED_ONE);
        src_height = clamp_i32((y1 - y0) * FIXED_ONE);
    } else {
        (src_x, src_width) = source_span(x0, x1, fw, buffer_width as i64);
        (src_y, src_height) = source_span(y0, y1, fh, buffer_height as i64);
        full = clipped == frame;
    }
    let dst = RawRect {
        left: clamp_i32(frame.left as i64 + x0 + host.client_x as i64),
        top: clamp_i32(frame.top as i64 + y0 + host.client_y as i64),
        right: clamp_i32(frame.left as i64 + x1 + host.client_x as i64),
        bottom: clamp_i32(frame.top as i64 + y1 + host.client_y as i64),
    };
    if rect_is_empty(dst) {
        return hidden;
    }
    Geometry {
        visible: 1,
        full_source: i32::from(full),
        dst,
        src_x: if full { 0 } else { src_x },
        src_y: if full { 0 } else { src_y },
        src_width: if full { clamp_i32(buffer_width as i64 * FIXED_ONE) } else { src_width },
        src_height: if full { clamp_i32(buffer_height as i64 * FIXED_ONE) } else { src_height },
    }
}

/// 최상위 창 id 와 합쳐 위에 얹는 팝업들의 쌓기 순서를 따로 기억하는 키
const POPUP_ORDER_KEY: usize = 1 << 48;

/// 한 창을 나눠 얹을 수 있는 조각의 최대 개수 (C 의 MAX_PIECES)
pub const MAX_PIECES: usize = 16;
/// 이보다 사각형이 많은 영역은 합치지 않고 경계 상자 하나로 (합치는 비용이 사각형 수의 제곱)
pub const MAX_MERGE_RECTS: usize = 256;

fn rect_area(r: RawRect) -> i64 {
    (r.right as i64 - r.left as i64).max(0) * (r.bottom as i64 - r.top as i64).max(0)
}

/// 사각형이 `max` 개를 넘으면 이웃한 것끼리 합친다: 합친 경계 상자가 가장 덜 늘어나는 쌍부터.
/// 합친 결과는 원래 사각형들을 모두 덮는다 (모양에서 조금 더 보일 수는 있다).
fn merge_rects(rects: &[RawRect], max: usize) -> Vec<RawRect> {
    let mut rects = rects.to_vec();
    while rects.len() > max.max(1) {
        let mut best = 0;
        let mut best_cost = i64::MAX;
        for i in 0..rects.len() - 1 {
            let cost = rect_area(union(rects[i], rects[i + 1])) - rect_area(rects[i]) - rect_area(rects[i + 1]);
            if cost < best_cost {
                best_cost = cost;
                best = i;
            }
        }
        rects[best] = union(rects[best], rects[best + 1]);
        rects.remove(best + 1);
    }
    rects
}

/// 창이 보이는 영역(최상위 client 기준 사각형들)이 직사각형이 아닐 때 (창 영역 `SetWindowRgn` 으로
/// 둥근 모서리 등) 하위 표면 하나는 그 경계 상자 전체를 덮어서 잘린 자리로 비친다. 사각형마다
/// 조각 하나씩 (같은 버퍼를 `viewport` 로 잘라) 얹으면 정확히 그 모양만 보인다.
///
/// 사각형들이 경계 상자를 빈틈없이 채우거나 사각형이 없으면 조각은 하나(경계 상자)다. `MAX_PIECES`
/// 보다 많으면 이웃한 것끼리 합쳐 그 수로 줄이고(`merge_rects`), 너무 많으면(`MAX_MERGE_RECTS`) 경계
/// 상자 하나다. 보이지 않으면 비어 있다. 조각은 모두 `compute_geometry` 의 불변식(출처는 늘 버퍼 안,
/// 도착지는 양수 크기)을 만족한다.
pub fn view_pieces(
    info: &FrameInfo,
    rects: &[RawRect],
    host: &HostGeometry,
    buffer_width: u32,
    buffer_height: u32,
) -> Vec<Geometry> {
    let whole = compute_geometry(info, host, buffer_width, buffer_height);
    if whole.visible == 0 {
        return Vec::new();
    }
    if rects.len() < 2 || rects.len() > MAX_MERGE_RECTS {
        return vec![whole];
    }
    let merged;
    let rects = if rects.len() > MAX_PIECES {
        merged = merge_rects(rects, MAX_PIECES);
        &merged[..]
    } else {
        rects
    };
    let pieces: Vec<Geometry> = rects
        .iter()
        .map(|&r| {
            let mut one = *info;
            one.visible = r;
            one.visible_rects = 1;
            compute_geometry(&one, host, buffer_width, buffer_height)
        })
        .filter(|g| g.visible != 0)
        .collect();
    let covered: i64 = pieces.iter().map(|g| rect_area(g.dst)).sum();
    if pieces.len() < 2 || covered >= rect_area(whole.dst) {
        return vec![whole];
    }
    pieces
}

/// 쌓기 순서를 바꾸는 요청 하나: `view` 를 `sibling` 바로 **아래**에 (`sibling` 이 0 이면 부모 바로 아래).
/// view 는 부모 표면 아래에 두고, 부모 버퍼의 구멍(투명)으로 보인다 (punch-through).
#[repr(C)]
#[derive(Debug, Clone, Copy, Default, PartialEq, Eq)]
pub struct Restack {
    pub view: usize,
    pub sibling: usize,
}

/// 위에서 아래 순서 목록으로 `place_below` 요청들을 만든다. 0 과 중복은 뺀다. 결과에서
/// `view != sibling` 이고, `sibling` 은 0(부모)이거나 앞 요청에서 놓은 다른 view 다.
/// (자기 자신을 기준으로 한 place_above/below 는 프로토콜 위반이고, smithay 0.7 은 place_above 때 패닉한다.)
pub fn restack_plan(order: &[usize]) -> (Vec<usize>, Vec<Restack>) {
    let mut unique: Vec<usize> = Vec::with_capacity(order.len());
    for &v in order {
        if v != 0 && !unique.contains(&v) {
            unique.push(v);
        }
    }
    let mut plan = Vec::with_capacity(unique.len());
    let mut sibling = 0;
    for &view in &unique {
        plan.push(Restack { view, sibling });
        sibling = view;
    }
    (unique, plan)
}

/// 창 하나의 구멍이 이보다 많으면 경계 사각형 하나로 합친다
pub const MAX_VIEW_HOLES: usize = 32;
/// 최상위 창의 구멍이 이보다 많으면 창마다 경계 사각형 하나로 합친다
pub const MAX_HOLES: usize = 256;

fn bounding(rects: &[RawRect]) -> RawRect {
    rects.iter().fold(RawRect::default(), |acc, &r| union(acc, r))
}

/// 서버가 준 보이는 영역(최상위 client 기준) → 부모 표면 좌표의 구멍. 최상위 client 영역과 자식
/// client 영역 밖은 버리고, 빈 사각형(서버는 빈 영역을 빈 사각형 하나로 준다)도 버린다.
pub fn view_holes(rects: &[RawRect], client: RawRect, host: &HostGeometry) -> Vec<RawRect> {
    if host.client_width <= 0 || host.client_height <= 0 {
        return Vec::new();
    }
    let host_client = RawRect {
        left: 0,
        top: 0,
        right: host.client_width,
        bottom: host.client_height,
    };
    let limit = intersect(host_client, client);
    let mut holes: Vec<RawRect> = rects
        .iter()
        .map(|&r| intersect(r, limit))
        .filter(|&r| !rect_is_empty(r))
        .map(|r| RawRect {
            left: clamp_i32(r.left as i64 + host.client_x as i64),
            top: clamp_i32(r.top as i64 + host.client_y as i64),
            right: clamp_i32(r.right as i64 + host.client_x as i64),
            bottom: clamp_i32(r.bottom as i64 + host.client_y as i64),
        })
        .filter(|&r| !rect_is_empty(r))
        .collect();
    if holes.len() > MAX_VIEW_HOLES {
        holes = vec![bounding(&holes)];
    }
    holes
}

/// 최상위 창 하나의 구멍 상태
#[derive(Debug, Clone, Default, PartialEq, Eq)]
struct Holes {
    toplevel: usize,
    rects: Vec<RawRect>,
    /// 바뀔 때마다 올린다 (0 은 쓰지 않음)
    version: u64,
    /// flush 가 버퍼에 반영한 버전
    applied: u64,
}

/// 수신자 목록. 모든 최상위 창의 view 를 갖는다.
#[derive(Debug, Default)]
pub struct Consumer {
    views: Vec<View>,
    /// C 가 지울 버퍼
    dead: Vec<usize>,
    /// 생산자에게 보낼 release
    releases: Vec<ReleaseItem>,
    /// 최상위 창별 마지막 쌓기 순서 (위에서 아래)
    orders: Vec<(usize, Vec<usize>)>,
    /// 최상위 창별 구멍
    holes: Vec<Holes>,
}

impl Consumer {
    pub const fn new() -> Self {
        Self {
            views: Vec::new(),
            dead: Vec::new(),
            releases: Vec::new(),
            orders: Vec::new(),
            holes: Vec::new(),
        }
    }

    fn view_mut(&mut self, hwnd: usize) -> Option<&mut View> {
        self.views.iter_mut().find(|v| v.hwnd == hwnd)
    }

    fn queue_release(&mut self, view: usize, buffer: &Buffer, token: u64, flags: u32) {
        if token == 0 {
            return;
        }
        self.releases.push(ReleaseItem {
            view,
            release: Release {
                producer_unique_id: buffer.producer,
                release_token: token,
                flags,
                image_id: buffer.image_id,
                ring_generation: buffer.generation,
                frame_seq: buffer.frame_seq,
                ..Default::default()
            },
        });
    }

    /// 이 최상위 창의 갱신을 시작한다.
    pub fn begin(&mut self, toplevel: usize) -> bool {
        let mut any = false;
        for v in self.views.iter_mut().filter(|v| v.toplevel == toplevel) {
            v.seen = false;
            any = true;
        }
        any
    }

    pub fn has_views(&self, toplevel: usize) -> bool {
        self.views.iter().any(|v| v.toplevel == toplevel)
    }

    /// 목록에 있는 창의 view. 없으면 `view` 0 (C 가 만들어 `add_view` 한다). 다른 최상위 창으로
    /// 옮겨 갔으면 이전 view 를 `stale` 로 돌려준다. 이번 갱신에서 이미 본 창이면(서버 목록이 이상함)
    /// `duplicate` 이고 C 는 건너뛴다.
    pub fn view(&mut self, toplevel: usize, hwnd: usize) -> ViewLookup {
        let Some(i) = self.views.iter().position(|v| v.hwnd == hwnd) else {
            return ViewLookup::default();
        };
        if self.views[i].toplevel != toplevel {
            let old = self.remove_at(i);
            return ViewLookup {
                stale: old,
                ..Default::default()
            };
        }
        if self.views[i].seen {
            return ViewLookup {
                duplicate: 1,
                ..Default::default()
            };
        }
        self.views[i].seen = true;
        ViewLookup {
            view: self.views[i].handle,
            ..Default::default()
        }
    }

    pub fn add_view(&mut self, toplevel: usize, hwnd: usize, handle: usize) {
        if handle == 0 || self.views.iter().any(|v| v.hwnd == hwnd || v.handle == handle) {
            return;
        }
        self.views.push(View {
            hwnd,
            toplevel,
            handle,
            seen: true,
            parent_id: 0,
            producer: 0,
            generation: 0,
            buffers: Vec::new(),
            pending: None,
            current: None,
            geometry: None,
            pieces: Vec::new(),
            holes: Vec::new(),
        });
    }

    /// view 를 빼고 그 버퍼를 정리한다. 반환값은 C 가 지울 view.
    fn remove_at(&mut self, i: usize) -> usize {
        let view = self.views.remove(i);
        for b in &view.buffers {
            // 하위 표면과 함께 사라지므로 생산자에게 슬롯을 돌려준다
            self.queue_release(view.handle, b, b.token, RELEASE_ORPHANED);
            self.dead.push(b.handle);
        }
        view.handle
    }

    pub fn needs_attach(&self, hwnd: usize, parent_id: u32) -> bool {
        self.views
            .iter()
            .find(|v| v.hwnd == hwnd)
            .is_some_and(|v| v.parent_id != parent_id)
    }

    /// 하위 표면을 새 부모에 붙였다: 배치와 붙인 버퍼는 다시 한다.
    pub fn set_parent(&mut self, hwnd: usize, parent_id: u32) {
        if let Some(v) = self.view_mut(hwnd) {
            v.parent_id = parent_id;
            v.geometry = None;
            v.pieces.clear();
            if v.pending.is_none() {
                v.pending = v.current;
            }
            v.current = None;
        }
    }

    /// 받은 설명자.
    pub fn frame(&mut self, hwnd: usize, desc: &FrameDesc, fd_size: Option<u64>) -> FrameAction {
        let ignore = FrameAction::default();
        if !desc_is_valid(desc, fd_size) {
            return ignore;
        }
        let Some(i) = self.views.iter().position(|v| v.hwnd == hwnd) else {
            return ignore;
        };
        let view_handle = self.views[i].handle;

        // 생산자가 바뀌었으면(표면 재생성·채널 재개) 이전 버퍼는 쓸 수 없다
        if (self.views[i].producer, self.views[i].generation) != (desc.producer_unique_id, desc.ring_generation) {
            let view = &mut self.views[i];
            view.producer = desc.producer_unique_id;
            view.generation = desc.ring_generation;
            let current = view.current;
            let mut kept = Vec::new();
            let mut gone = Vec::new();
            for b in view.buffers.drain(..) {
                // 붙어 있는 버퍼는 새 프레임을 붙일 때까지 남긴다
                if Some(b.handle) == current {
                    kept.push(b);
                } else {
                    gone.push(b);
                }
            }
            view.buffers = kept;
            if view.pending.is_some_and(|p| Some(p) != current) {
                view.pending = None;
            }
            for b in gone {
                self.queue_release(view_handle, &b, b.token, RELEASE_ORPHANED);
                self.dead.push(b.handle);
            }
        }

        // 아직 붙이지 않은 이전 프레임은 건너뛴다
        let view = &mut self.views[i];
        if let Some(p) = view.pending.take() {
            if Some(p) != view.current {
                if let Some(bi) = view.buffer_index(p) {
                    let b = view.buffers[bi];
                    view.buffers[bi].token = 0;
                    self.queue_release(view_handle, &b, b.token, RELEASE_DROPPED);
                }
            }
        }

        let view = &mut self.views[i];
        let found = view.buffers.iter().position(|b| {
            b.producer == desc.producer_unique_id
                && b.generation == desc.ring_generation
                && b.image_id == desc.image_id
        });
        match found {
            Some(bi) if view.buffers[bi].width == desc.width && view.buffers[bi].height == desc.height => {
                let b = &mut view.buffers[bi];
                if b.held || (b.token != 0 && Some(b.handle) == view.current) {
                    // 생산자가 아직 돌려받지 않은 슬롯을 다시 썼다: 규칙 위반, 무시
                    return ignore;
                }
                b.token = desc.release_token;
                b.frame_seq = desc.frame_seq;
                view.pending = Some(b.handle);
                FrameAction {
                    kind: ACTION_REUSE,
                    buffer: b.handle,
                }
            }
            Some(bi) => {
                let b = view.buffers.remove(bi);
                self.dead.push(b.handle);
                FrameAction {
                    kind: ACTION_IMPORT,
                    buffer: 0,
                }
            }
            None => FrameAction {
                kind: ACTION_IMPORT,
                buffer: 0,
            },
        }
    }

    /// `ACTION_IMPORT` 의 결과. `buffer` 가 0 이면 만들지 못했다.
    pub fn import_done(&mut self, hwnd: usize, desc: &FrameDesc, buffer: usize) {
        let Some(i) = self.views.iter().position(|v| v.hwnd == hwnd) else {
            if buffer != 0 {
                self.dead.push(buffer);
            }
            return;
        };
        let view_handle = self.views[i].handle;
        let mut b = Buffer {
            handle: buffer,
            producer: desc.producer_unique_id,
            generation: desc.ring_generation,
            image_id: desc.image_id,
            width: desc.width,
            height: desc.height,
            token: desc.release_token,
            frame_seq: desc.frame_seq,
            held: false,
        };
        if buffer == 0 {
            let token = b.token;
            b.token = 0;
            self.queue_release(view_handle, &b, token, RELEASE_FAILED);
            return;
        }
        let view = &mut self.views[i];
        view.buffers.push(b);
        view.pending = Some(buffer);
    }

    /// 하위 표면에서 버퍼를 뗐다(가려짐): 다시 보일 때 지금 버퍼를 다시 붙인다.
    pub fn detach(&mut self, hwnd: usize) {
        if let Some(v) = self.view_mut(hwnd) {
            if v.pending.is_none() {
                v.pending = v.current;
            }
            v.current = None;
        }
    }

    /// 붙일 버퍼 (없으면 0). 붙이면 컴포지터가 들고 있는 것으로 본다.
    pub fn present(&mut self, hwnd: usize) -> usize {
        let Some(i) = self.views.iter().position(|v| v.hwnd == hwnd) else { return 0 };
        let view_handle = self.views[i].handle;
        let view = &mut self.views[i];
        let Some(p) = view.pending.take() else { return 0 };
        if let Some(bi) = view.buffer_index(p) {
            view.buffers[bi].held = true;
        }
        let old = view.current.replace(p);
        // 컴포지터가 이미 놓은 이전 버퍼(다시 붙이려다 밀린 것)는 여기서 돌려준다
        if let Some(bi) = old.filter(|&o| o != p).and_then(|o| view.buffer_index(o)) {
            let b = view.buffers[bi];
            if !b.held && b.token != 0 {
                view.buffers[bi].token = 0;
                self.queue_release(view_handle, &b, b.token, RELEASE_PRESENTED);
            }
        }
        p
    }

    /// 붙어 있는 버퍼의 크기 (없으면 0, 0)
    pub fn current_size(&self, hwnd: usize) -> (u32, u32) {
        self.views
            .iter()
            .find(|v| v.hwnd == hwnd)
            .and_then(|v| {
                let c = v.pending.or(v.current)?;
                v.buffers.iter().find(|b| b.handle == c)
            })
            .map_or((0, 0), |b| (b.width, b.height))
    }

    /// 컴포지터가 버퍼를 놓았다. 지금 붙어 있는 버퍼면 다음 프레임 때까지 내용이 필요하지 않으므로
    /// 슬롯을 돌려줘도 된다 (shm 은 컴포지터가 이미 복사했다).
    pub fn buffer_released(&mut self, buffer: usize) {
        let Some(i) = self
            .views
            .iter()
            .position(|v| v.buffers.iter().any(|b| b.handle == buffer))
        else {
            return;
        };
        let view_handle = self.views[i].handle;
        let view = &mut self.views[i];
        let bi = view.buffer_index(buffer).unwrap_or_default();
        let b = view.buffers[bi];
        view.buffers[bi].held = false;
        if !b.held || b.token == 0 || view.pending == Some(buffer) {
            return;
        }
        view.buffers[bi].token = 0;
        self.queue_release(view_handle, &b, b.token, RELEASE_PRESENTED);
    }

    /// 새 배치를 기록하고 바뀌었는지 돌려준다.
    pub fn set_geometry(&mut self, hwnd: usize, geometry: Geometry) -> bool {
        let Some(view) = self.view_mut(hwnd) else { return false };
        if view.geometry == Some(geometry) {
            return false;
        }
        view.geometry = Some(geometry);
        true
    }

    /// 새 배치(전체 경계 상자 `whole` 와 조각들)를 기록하고 바뀌었는지 돌려준다.
    pub fn set_pieces(&mut self, hwnd: usize, whole: Geometry, pieces: &[Geometry]) -> bool {
        let Some(view) = self.view_mut(hwnd) else { return false };
        if view.geometry == Some(whole) && view.pieces == pieces {
            return false;
        }
        view.geometry = Some(whole);
        view.pieces = pieces.to_vec();
        true
    }

    /// 쌓기 순서(위에서 아래)가 바뀌었으면 기록하고 true.
    /// 쌓기 순서(위에서 아래)가 바뀌었거나 `force` 면 `place_above` 요청들을 돌려준다.
    /// 이 최상위 창의 view 이면서 지금 `parent_id` 표면에 붙어 있는 것만 넣는다: 그래야 기준이
    /// 늘 진짜 형제거나 부모다.
    pub fn restack(&mut self, toplevel: usize, parent_id: u32, order: &[usize], force: bool) -> Vec<Restack> {
        self.restack_keyed(toplevel, toplevel, parent_id, order, force)
    }

    /// 부모 **위**에 얹는 팝업 view 들의 쌓기: `order` 는 아래에서 위로, 계획의 각 요청은 `place_above`
    /// (`sibling` 위에, 0 이면 부모 위에)다. 순서는 부모 아래 view 들의 것과 따로 기억한다.
    pub fn restack_popups(&mut self, toplevel: usize, parent_id: u32, order: &[usize], force: bool) -> Vec<Restack> {
        self.restack_keyed(toplevel, toplevel | POPUP_ORDER_KEY, parent_id, order, force)
    }

    fn restack_keyed(&mut self, toplevel: usize, key: usize, parent_id: u32, order: &[usize], force: bool) -> Vec<Restack> {
        let attached: Vec<usize> = order
            .iter()
            .copied()
            .filter(|&h| {
                parent_id != 0
                    && self
                        .views
                        .iter()
                        .any(|v| v.handle == h && v.toplevel == toplevel && v.parent_id == parent_id)
            })
            .collect();
        let (unique, plan) = restack_plan(&attached);
        let changed = match self.orders.iter_mut().find(|(t, _)| *t == key) {
            Some((_, old)) if *old == unique => false,
            Some((_, old)) => {
                *old = unique;
                true
            }
            None => {
                self.orders.push((key, unique));
                true
            }
        };
        if changed || force {
            plan
        } else {
            Vec::new()
        }
    }

    /// 이번 목록에 없던 view 를 빼고 C 가 지울 view 를 돌려준다.
    pub fn end(&mut self, toplevel: usize, max: usize) -> Vec<usize> {
        let mut removed = Vec::new();
        while removed.len() < max {
            let Some(i) = self.views.iter().position(|v| v.toplevel == toplevel && !v.seen) else {
                break;
            };
            removed.push(self.remove_at(i));
        }
        if !self.has_views(toplevel) {
            self.orders.retain(|(t, _)| *t != toplevel && *t != (toplevel | POPUP_ORDER_KEY));
        }
        removed
    }

    /// 최상위 창이 사라진다: 그 view 를 모두 뺀다.
    pub fn remove_toplevel(&mut self, toplevel: usize, max: usize) -> Vec<usize> {
        self.begin(toplevel);
        let removed = self.end(toplevel, max);
        if !self.has_views(toplevel) {
            self.holes.retain(|h| h.toplevel != toplevel);
        }
        removed
    }

    /// 창의 구멍(부모 표면 좌표)을 기록한다. `commit_holes` 때 최상위 창의 구멍에 반영된다.
    pub fn set_view_holes(&mut self, hwnd: usize, holes: Vec<RawRect>) {
        if let Some(v) = self.view_mut(hwnd) {
            v.holes = holes;
        }
    }

    /// 최상위 창의 구멍을 다시 모은다: 버퍼가 붙어 있고 보이는 view 만. 반환값은 아직 flush 가
    /// 반영하지 않은 구멍이 있는지.
    pub fn commit_holes(&mut self, toplevel: usize) -> bool {
        let shown: Vec<&View> = self
            .views
            .iter()
            .filter(|v| {
                v.toplevel == toplevel && v.current.is_some() && v.geometry.is_some_and(|g| g.visible != 0)
            })
            .collect();
        let mut rects: Vec<RawRect> = shown.iter().flat_map(|v| v.holes.iter().copied()).collect();
        if rects.len() > MAX_HOLES {
            rects = shown
                .iter()
                .filter(|v| !v.holes.is_empty())
                .map(|v| bounding(&v.holes))
                .take(MAX_HOLES)
                .collect();
        }
        let i = match self.holes.iter().position(|h| h.toplevel == toplevel) {
            Some(i) => i,
            None if rects.is_empty() => return false,
            None => {
                self.holes.push(Holes {
                    toplevel,
                    ..Default::default()
                });
                self.holes.len() - 1
            }
        };
        let h = &mut self.holes[i];
        if h.rects != rects {
            h.rects = rects;
            h.version += 1;
        }
        h.version != h.applied
    }

    /// 최상위 창의 구멍과 버전 (없으면 빈 목록, 0)
    pub fn holes(&self, toplevel: usize) -> (Vec<RawRect>, u64) {
        self.holes
            .iter()
            .find(|h| h.toplevel == toplevel)
            .map_or((Vec::new(), 0), |h| (h.rects.clone(), h.version))
    }

    /// flush 가 이 버전의 구멍을 버퍼에 반영했다.
    pub fn holes_applied(&mut self, toplevel: usize, version: u64) {
        if let Some(h) = self.holes.iter_mut().find(|h| h.toplevel == toplevel) {
            if version <= h.version {
                h.applied = h.applied.max(version);
            }
        }
    }

    pub fn holes_pending(&self, toplevel: usize) -> bool {
        self.holes
            .iter()
            .any(|h| h.toplevel == toplevel && h.version != h.applied)
    }

    pub fn take_dead(&mut self, max: usize) -> Vec<usize> {
        let n = self.dead.len().min(max);
        self.dead.drain(..n).collect()
    }

    pub fn take_releases(&mut self, max: usize) -> Vec<ReleaseItem> {
        let n = self.releases.len().min(max);
        self.releases.drain(..n).collect()
    }
}

static CONSUMER: Mutex<Consumer> = Mutex::new(Consumer::new());

fn consumer() -> std::sync::MutexGuard<'static, Consumer> {
    CONSUMER.lock().unwrap_or_else(|e| e.into_inner())
}

/// 이 최상위 창에 view 가 있었는지.
#[no_mangle]
pub extern "C" fn winewayland_frames_begin(toplevel: usize) -> i32 {
    ffi_guard("winewayland_frames_begin", 0, || i32::from(consumer().begin(toplevel)))
}

#[no_mangle]
pub extern "C" fn winewayland_frames_has_views(toplevel: usize) -> i32 {
    ffi_guard("winewayland_frames_has_views", 0, || i32::from(consumer().has_views(toplevel)))
}

#[no_mangle]
pub extern "C" fn winewayland_frames_view(toplevel: usize, hwnd: usize) -> ViewLookup {
    ffi_guard(
        "winewayland_frames_view",
        ViewLookup {
            duplicate: 1,
            ..Default::default()
        },
        || consumer().view(toplevel, hwnd),
    )
}

#[no_mangle]
pub extern "C" fn winewayland_frames_add_view(toplevel: usize, hwnd: usize, handle: usize) {
    ffi_guard("winewayland_frames_add_view", (), || consumer().add_view(toplevel, hwnd, handle))
}

#[no_mangle]
pub extern "C" fn winewayland_frames_needs_attach(hwnd: usize, parent_id: u32) -> i32 {
    ffi_guard("winewayland_frames_needs_attach", 0, || {
        i32::from(consumer().needs_attach(hwnd, parent_id))
    })
}

#[no_mangle]
pub extern "C" fn winewayland_frames_set_parent(hwnd: usize, parent_id: u32) {
    ffi_guard("winewayland_frames_set_parent", (), || consumer().set_parent(hwnd, parent_id))
}

/// `fd_size` 가 음수면 fd 없이 온 설명자.
///
/// # Safety
/// `desc` 는 읽을 수 있는 설명자.
#[no_mangle]
pub unsafe extern "C" fn winewayland_frames_frame(hwnd: usize, desc: *const FrameDesc, fd_size: i64) -> FrameAction {
    ffi_guard("winewayland_frames_frame", FrameAction::default(), || {
        if desc.is_null() {
            return FrameAction::default();
        }
        let size = u64::try_from(fd_size).ok();
        consumer().frame(hwnd, &*desc, size)
    })
}

/// # Safety
/// `desc` 는 읽을 수 있는 설명자.
#[no_mangle]
pub unsafe extern "C" fn winewayland_frames_import_done(hwnd: usize, desc: *const FrameDesc, buffer: usize) {
    ffi_guard("winewayland_frames_import_done", (), || {
        if !desc.is_null() {
            consumer().import_done(hwnd, &*desc, buffer);
        }
    })
}

#[no_mangle]
pub extern "C" fn winewayland_frames_detach(hwnd: usize) {
    ffi_guard("winewayland_frames_detach", (), || consumer().detach(hwnd))
}

#[no_mangle]
pub extern "C" fn winewayland_frames_present(hwnd: usize) -> usize {
    ffi_guard("winewayland_frames_present", 0, || consumer().present(hwnd))
}

/// 창을 얹을 조각들을 `out` 에 (최대 `max` 개, `MAX_PIECES` 이상을 주면 다 들어간다) 쓰고 개수를 돌려준다.
/// 0 이면 보이지 않는다. `rects` 는 서버가 준 보이는 영역 사각형(최상위 client 기준, `count` 개),
/// `*changed` 는 지난번과 다르면 1.
///
/// # Safety
/// `info`·`host` 는 읽을 수 있고, `rects` 는 `count` 개의 RawRect, `out` 은 `max` 개의 Geometry,
/// `changed` 는 쓸 수 있어야 한다.
#[no_mangle]
pub unsafe extern "C" fn winewayland_frames_pieces(
    hwnd: usize,
    info: *const FrameInfo,
    rects: *const RawRect,
    count: usize,
    host: *const HostGeometry,
    out: *mut Geometry,
    max: usize,
    changed: *mut i32,
) -> usize {
    ffi_guard("winewayland_frames_pieces", 0, || {
        let slice = if count == 0 || rects.is_null() {
            &[][..]
        } else {
            std::slice::from_raw_parts(rects, count)
        };
        let mut c = consumer();
        let (w, h) = c.current_size(hwnd);
        let whole = compute_geometry(&*info, &*host, w, h);
        let mut pieces = view_pieces(&*info, slice, &*host, w, h);
        pieces.truncate(max.min(MAX_PIECES));
        *changed = i32::from(c.set_pieces(hwnd, whole, &pieces));
        copy_out(pieces, out)
    })
}

/// 부모 위에 얹는 팝업 view 들의 쌓기: `order` 는 아래에서 위, 결과의 각 요청은 `place_above`.
///
/// # Safety
/// `order` 는 `count` 개, `out` 은 `max` 개 자리를 가져야 한다.
#[no_mangle]
pub unsafe extern "C" fn winewayland_frames_restack_popups(
    toplevel: usize,
    parent_id: u32,
    order: *const usize,
    count: usize,
    force: i32,
    out: *mut Restack,
    max: usize,
) -> usize {
    ffi_guard("winewayland_frames_restack_popups", 0, || {
        let slice = if count == 0 || order.is_null() {
            &[][..]
        } else {
            std::slice::from_raw_parts(order, count)
        };
        let mut plan = consumer().restack_popups(toplevel, parent_id, slice, force != 0);
        if plan.len() > max {
            plan.clear();
        }
        copy_out(plan, out)
    })
}

#[no_mangle]
pub extern "C" fn winewayland_frames_buffer_released(buffer: usize) {
    ffi_guard("winewayland_frames_buffer_released", (), || consumer().buffer_released(buffer))
}

/// 쌓기 요청들을 `out` 에 (최대 `max` 개, `order` 길이 이상을 주면 다 들어간다).
///
/// # Safety
/// `order` 는 `count` 개의 usize 를 읽고, `out` 은 `max` 개의 Restack 을 쓸 수 있어야 한다.
#[no_mangle]
pub unsafe extern "C" fn winewayland_frames_restack(
    toplevel: usize,
    parent_id: u32,
    order: *const usize,
    count: usize,
    force: i32,
    out: *mut Restack,
    max: usize,
) -> usize {
    ffi_guard("winewayland_frames_restack", 0, || {
        let slice = if count == 0 || order.is_null() {
            &[][..]
        } else {
            std::slice::from_raw_parts(order, count)
        };
        let mut plan = consumer().restack(toplevel, parent_id, slice, force != 0);
        // 다 못 담으면 아무것도 하지 않는다 (일부만 쌓으면 순서가 섞인다)
        if plan.len() > max {
            plan.clear();
        }
        copy_out(plan, out)
    })
}

/// 창의 보이는 영역 사각형(최상위 client 기준, `count` 개)으로 구멍을 기록한다.
///
/// # Safety
/// `rects` 는 `count` 개의 RawRect, `info`·`host` 는 읽을 수 있어야 한다.
#[no_mangle]
pub unsafe extern "C" fn winewayland_frames_set_view_holes(
    hwnd: usize,
    rects: *const RawRect,
    count: usize,
    info: *const FrameInfo,
    host: *const HostGeometry,
) {
    ffi_guard("winewayland_frames_set_view_holes", (), || {
        let slice = if count == 0 || rects.is_null() {
            &[][..]
        } else {
            std::slice::from_raw_parts(rects, count)
        };
        let holes = view_holes(slice, (*info).client, &*host);
        consumer().set_view_holes(hwnd, holes);
    })
}

/// 최상위 창의 구멍을 다시 모으고, flush 가 아직 반영하지 않았으면 1.
#[no_mangle]
pub extern "C" fn winewayland_frames_commit_holes(toplevel: usize) -> i32 {
    ffi_guard("winewayland_frames_commit_holes", 0, || i32::from(consumer().commit_holes(toplevel)))
}

#[no_mangle]
pub extern "C" fn winewayland_frames_holes_pending(toplevel: usize) -> i32 {
    ffi_guard("winewayland_frames_holes_pending", 0, || i32::from(consumer().holes_pending(toplevel)))
}

/// 최상위 창의 구멍을 `out` 에 (최대 `max` 개, `MAX_HOLES` 이상을 주면 다 들어간다), 버전은 `*version`.
///
/// # Safety
/// `out` 은 `max` 개의 RawRect, `version` 은 쓸 수 있어야 한다.
#[no_mangle]
pub unsafe extern "C" fn winewayland_frames_holes(
    toplevel: usize,
    out: *mut RawRect,
    max: usize,
    version: *mut u64,
) -> usize {
    ffi_guard("winewayland_frames_holes", 0, || {
        let (mut rects, v) = consumer().holes(toplevel);
        if rects.len() > max {
            rects = vec![bounding(&rects)];
        }
        *version = v;
        copy_out(rects, out)
    })
}

#[no_mangle]
pub extern "C" fn winewayland_frames_holes_applied(toplevel: usize, version: u64) {
    ffi_guard("winewayland_frames_holes_applied", (), || consumer().holes_applied(toplevel, version))
}

fn copy_out<T: Copy>(items: Vec<T>, out: *mut T) -> usize {
    for (i, item) in items.iter().enumerate() {
        // SAFETY: 호출자가 out 에 max 개 자리를 보장하고 items.len() <= max
        unsafe { *out.add(i) = *item };
    }
    items.len()
}

/// 이번 목록에 없던 view 를 빼서 `out` 에 (최대 `max` 개). `max` 개를 채웠으면 다시 부른다.
///
/// # Safety
/// `out` 은 `max` 개의 usize 를 쓸 수 있어야 한다.
#[no_mangle]
pub unsafe extern "C" fn winewayland_frames_end(toplevel: usize, out: *mut usize, max: usize) -> usize {
    ffi_guard("winewayland_frames_end", 0, || copy_out(consumer().end(toplevel, max), out))
}

/// 최상위 창의 view 를 빼서 `out` 에 (최대 `max` 개). `max` 개를 채웠으면 다시 부른다.
///
/// # Safety
/// `out` 은 `max` 개의 usize 를 쓸 수 있어야 한다.
#[no_mangle]
pub unsafe extern "C" fn winewayland_frames_remove_toplevel(toplevel: usize, out: *mut usize, max: usize) -> usize {
    ffi_guard("winewayland_frames_remove_toplevel", 0, || {
        copy_out(consumer().remove_toplevel(toplevel, max), out)
    })
}

/// # Safety
/// `out` 은 `max` 개의 usize 를 쓸 수 있어야 한다.
#[no_mangle]
pub unsafe extern "C" fn winewayland_frames_take_dead(out: *mut usize, max: usize) -> usize {
    ffi_guard("winewayland_frames_take_dead", 0, || copy_out(consumer().take_dead(max), out))
}

/// # Safety
/// `out` 은 `max` 개의 ReleaseItem 을 쓸 수 있어야 한다.
#[no_mangle]
pub unsafe extern "C" fn winewayland_frames_take_releases(out: *mut ReleaseItem, max: usize) -> usize {
    ffi_guard("winewayland_frames_take_releases", 0, || {
        copy_out(consumer().take_releases(max), out)
    })
}

#[cfg(test)]
#[path = "frames_tests.rs"]
mod tests;
