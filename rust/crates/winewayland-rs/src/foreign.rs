//! 다른 프로세스의 최상위 창 아래에 있는 창을 그린 픽셀을 전달하는 규칙.
//!
//! X11 은 남의 창에 바로 그릴 수 있지만 Wayland 버퍼는 프로세스 안에만 있다. 그리는 쪽이
//! 이름 있는 section 에 픽셀을 쓰고 최상위 창에 알리면, 그 창의 드라이버가 하위 표면으로
//! 얹는다. 여기에는 section 형식·검증·배치 판정만 두고, section 과 Wayland 호출은 C 가 한다.

use crate::geom::RawRect;
use std::sync::Mutex;
use wine_ffi::ffi_guard;

pub const FRAME_MAGIC: u32 = 0x4647_4c57; // "WLGF"
/// 한 변의 최대 길이. 넘으면 전달하지 않는다
pub const MAX_EXTENT: i32 = 8192;

/// section 앞머리. 뒤에 `width * height` 개의 XRGB8888 픽셀(위에서 아래)이 온다.
#[repr(C)]
#[derive(Debug, Clone, Copy, Default)]
pub struct FrameHeader {
    pub magic: u32,
    pub width: i32,
    pub height: i32,
    /// 창 원점에서 그린 영역 원점까지 (client DC 면 테두리만큼)
    pub offset_x: i32,
    pub offset_y: i32,
    /// 알림을 보냈고 아직 읽지 않음 (C 가 원자적으로 다룬다)
    pub pending: i32,
}

fn extent_ok(width: i32, height: i32) -> bool {
    (1..=MAX_EXTENT).contains(&width) && (1..=MAX_EXTENT).contains(&height)
}

/// 이 크기의 section 에 필요한 바이트. 전달할 수 없는 크기면 0.
pub fn frame_size(width: i32, height: i32) -> usize {
    if !extent_ok(width, height) {
        return 0;
    }
    std::mem::size_of::<FrameHeader>() + width as usize * height as usize * 4
}

/// 남이 쓴 앞머리를 믿고 읽어도 되는지. `width`/`height` 는 알림이 말한 크기.
pub fn is_valid_frame(header: &FrameHeader, width: i32, height: i32, map_size: usize) -> bool {
    header.magic == FRAME_MAGIC
        && header.width == width
        && header.height == height
        && extent_ok(width, height)
        && map_size >= frame_size(width, height)
}

/// 창과 크기마다 다른 section 이름.
pub fn section_name(hwnd: u32, width: i32, height: i32) -> String {
    format!("\\BaseNamedObjects\\__wine_wayland_frame_{hwnd:08x}_{width}x{height}")
}

/// 그린 영역을 최상위 창 원점 기준 좌표로.
pub fn placement(child: RawRect, root: RawRect, header: &FrameHeader) -> RawRect {
    let left = child
        .left
        .saturating_sub(root.left)
        .saturating_add(header.offset_x);
    let top = child
        .top
        .saturating_sub(root.top)
        .saturating_add(header.offset_y);
    RawRect {
        left,
        top,
        right: left.saturating_add(header.width),
        bottom: top.saturating_add(header.height),
    }
}

#[no_mangle]
pub extern "C" fn winewayland_foreign_frame_size(width: i32, height: i32) -> usize {
    ffi_guard("winewayland_foreign_frame_size", 0, || {
        frame_size(width, height)
    })
}

/// # Safety
/// `header` 는 읽을 수 있는 `FrameHeader` 를 가리키거나 null.
#[no_mangle]
pub unsafe extern "C" fn winewayland_foreign_is_valid_frame(
    header: *const FrameHeader,
    width: i32,
    height: i32,
    map_size: usize,
) -> i32 {
    ffi_guard("winewayland_foreign_is_valid_frame", 0, || {
        if header.is_null() || map_size < std::mem::size_of::<FrameHeader>() {
            return 0;
        }
        // 보내는 프로세스가 바꿀 수 있으므로 복사해서 본다
        let copy = std::ptr::read_volatile(header);
        i32::from(is_valid_frame(&copy, width, height, map_size))
    })
}

/// UTF-16 이름을 `out` 에 쓰고 코드 단위 수를 돌려준다. 자리가 모자라면 0.
///
/// # Safety
/// `out` 은 `capacity` 개의 u16 을 쓸 수 있어야 한다.
#[no_mangle]
pub unsafe extern "C" fn winewayland_foreign_section_name(
    hwnd: u32,
    width: i32,
    height: i32,
    out: *mut u16,
    capacity: usize,
) -> usize {
    ffi_guard("winewayland_foreign_section_name", 0, || {
        let name: Vec<u16> = section_name(hwnd, width, height).encode_utf16().collect();
        if out.is_null() || name.len() > capacity {
            return 0;
        }
        std::ptr::copy_nonoverlapping(name.as_ptr(), out, name.len());
        name.len()
    })
}

#[no_mangle]
pub extern "C" fn winewayland_foreign_placement(
    child: RawRect,
    root: RawRect,
    header: FrameHeader,
) -> RawRect {
    ffi_guard("winewayland_foreign_placement", RawRect::default(), || {
        placement(child, root, &header)
    })
}

/// 크기가 바뀌었는지 보고 기존 것을 쓸지 정한 결과. 값은 C 객체의 주소이고 0 은 없음.
#[repr(C)]
#[derive(Debug, Clone, Copy, Default, PartialEq, Eq)]
pub struct Lookup {
    /// 그대로 쓸 객체
    pub current: usize,
    /// 맞지 않아 목록에서 뺀 객체. C 가 해제한다
    pub stale: usize,
}

#[repr(C)]
#[derive(Debug, Clone, Copy, Default, PartialEq, Eq)]
pub struct Producer {
    pub surface: usize,
    pub toplevel: usize,
}

#[derive(Debug, Clone, Copy)]
struct ProducerEntry {
    hwnd: usize,
    width: i32,
    height: i32,
    producer: Producer,
}

/// 그리는 쪽: 창마다 표면 하나.
#[derive(Debug, Default)]
pub struct Producers {
    entries: Vec<ProducerEntry>,
}

impl Producers {
    pub const fn new() -> Self {
        Self {
            entries: Vec::new(),
        }
    }

    pub fn lookup(&mut self, hwnd: usize, width: i32, height: i32, toplevel: usize) -> Lookup {
        let Some(i) = self.entries.iter().position(|e| e.hwnd == hwnd) else {
            return Lookup::default();
        };
        let e = self.entries[i];
        if (e.width, e.height, e.producer.toplevel) == (width, height, toplevel) {
            return Lookup {
                current: e.producer.surface,
                stale: 0,
            };
        }
        self.entries.remove(i);
        Lookup {
            current: 0,
            stale: e.producer.surface,
        }
    }

    pub fn store(&mut self, hwnd: usize, width: i32, height: i32, producer: Producer) {
        self.entries.push(ProducerEntry {
            hwnd,
            width,
            height,
            producer,
        });
    }

    pub fn take(&mut self, hwnd: usize) -> Producer {
        match self.entries.iter().position(|e| e.hwnd == hwnd) {
            Some(i) => self.entries.remove(i).producer,
            None => Producer::default(),
        }
    }
}

/// 보이는 쪽에서 창 하나를 보여 주는 상태.
#[derive(Debug, Clone, Copy)]
struct View {
    hwnd: usize,
    handle: usize,
    toplevel: usize,
    width: i32,
    height: i32,
    /// 조상 창 수
    depth: u32,
    /// 하위 표면이 붙은 `wayland_surface` 의 id, 0 은 안 붙음
    parent_id: u32,
    next_slot: u32,
}

/// 버퍼를 번갈아 쓰는 개수.
pub const BUFFER_SLOTS: u32 = 2;

/// 보이는 쪽 목록. 아래에서 위 순서로, 겹친 창은 깊은 쪽(자손)이 위에 온다.
#[derive(Debug, Default)]
pub struct Views {
    views: Vec<View>,
}

impl Views {
    pub const fn new() -> Self {
        Self { views: Vec::new() }
    }

    fn get(&mut self, hwnd: usize) -> Option<&mut View> {
        self.views.iter_mut().find(|v| v.hwnd == hwnd)
    }

    pub fn lookup(&mut self, hwnd: usize, width: i32, height: i32, toplevel: usize) -> Lookup {
        let Some(v) = self.get(hwnd).map(|v| *v) else {
            return Lookup::default();
        };
        if (v.width, v.height, v.toplevel) == (width, height, toplevel) {
            return Lookup {
                current: v.handle,
                stale: 0,
            };
        }
        Lookup {
            current: 0,
            stale: self.remove(hwnd),
        }
    }

    /// 새 창을 깊이 순서에 맞춰 넣는다. 같은 깊이면 새 창이 위.
    pub fn add(
        &mut self,
        hwnd: usize,
        handle: usize,
        width: i32,
        height: i32,
        toplevel: usize,
        depth: u32,
    ) {
        let at = self
            .views
            .iter()
            .rposition(|v| v.depth <= depth)
            .map_or(0, |i| i + 1);
        let view = View {
            hwnd,
            handle,
            toplevel,
            width,
            height,
            depth,
            parent_id: 0,
            next_slot: 0,
        };
        self.views.insert(at, view);
    }

    pub fn needs_attach(&mut self, hwnd: usize, parent_id: u32) -> bool {
        self.get(hwnd).is_some_and(|v| v.parent_id != parent_id)
    }

    pub fn set_parent(&mut self, hwnd: usize, parent_id: u32) {
        if let Some(v) = self.get(hwnd) {
            v.parent_id = parent_id;
        }
    }

    /// `parent_id` 에 붙은 창들, 아래에서 위로.
    pub fn stack(&self, toplevel: usize, parent_id: u32) -> impl Iterator<Item = usize> + '_ {
        self.views
            .iter()
            .filter(move |v| v.toplevel == toplevel && v.parent_id == parent_id)
            .map(|v| v.handle)
    }

    /// 이번에 쓸 버퍼 번호.
    pub fn next_slot(&mut self, hwnd: usize) -> u32 {
        self.get(hwnd).map_or(0, |v| {
            let slot = v.next_slot;
            v.next_slot = (slot + 1) % BUFFER_SLOTS;
            slot
        })
    }

    pub fn toplevel_of(&mut self, hwnd: usize) -> usize {
        self.get(hwnd).map_or(0, |v| v.toplevel)
    }

    pub fn remove(&mut self, hwnd: usize) -> usize {
        match self.views.iter().position(|v| v.hwnd == hwnd) {
            Some(i) => self.views.remove(i).handle,
            None => 0,
        }
    }

    /// `toplevel` 의 창 하나를 빼서 돌려준다. 없으면 0.
    pub fn take_of_toplevel(&mut self, toplevel: usize) -> usize {
        match self.views.iter().position(|v| v.toplevel == toplevel) {
            Some(i) => self.views.remove(i).handle,
            None => 0,
        }
    }
}

static PRODUCERS: Mutex<Producers> = Mutex::new(Producers::new());
static VIEWS: Mutex<Views> = Mutex::new(Views::new());

fn with<T: Default, S>(name: &'static str, state: &Mutex<S>, f: impl FnOnce(&mut S) -> T) -> T {
    ffi_guard(name, T::default(), || {
        f(&mut state.lock().unwrap_or_else(|e| e.into_inner()))
    })
}

#[no_mangle]
pub extern "C" fn winewayland_foreign_producer_lookup(
    hwnd: usize,
    width: i32,
    height: i32,
    toplevel: usize,
) -> Lookup {
    with("winewayland_foreign_producer_lookup", &PRODUCERS, |p| {
        p.lookup(hwnd, width, height, toplevel)
    })
}

#[no_mangle]
pub extern "C" fn winewayland_foreign_producer_store(
    hwnd: usize,
    width: i32,
    height: i32,
    producer: Producer,
) {
    with("winewayland_foreign_producer_store", &PRODUCERS, |p| {
        p.store(hwnd, width, height, producer)
    })
}

#[no_mangle]
pub extern "C" fn winewayland_foreign_producer_take(hwnd: usize) -> Producer {
    with("winewayland_foreign_producer_take", &PRODUCERS, |p| {
        p.take(hwnd)
    })
}

#[no_mangle]
pub extern "C" fn winewayland_foreign_view_lookup(
    hwnd: usize,
    width: i32,
    height: i32,
    toplevel: usize,
) -> Lookup {
    with("winewayland_foreign_view_lookup", &VIEWS, |v| {
        v.lookup(hwnd, width, height, toplevel)
    })
}

#[no_mangle]
pub extern "C" fn winewayland_foreign_view_add(
    hwnd: usize,
    handle: usize,
    width: i32,
    height: i32,
    toplevel: usize,
    depth: u32,
) {
    with("winewayland_foreign_view_add", &VIEWS, |v| {
        v.add(hwnd, handle, width, height, toplevel, depth)
    })
}

#[no_mangle]
pub extern "C" fn winewayland_foreign_view_needs_attach(hwnd: usize, parent_id: u32) -> i32 {
    with("winewayland_foreign_view_needs_attach", &VIEWS, |v| {
        i32::from(v.needs_attach(hwnd, parent_id))
    })
}

#[no_mangle]
pub extern "C" fn winewayland_foreign_view_set_parent(hwnd: usize, parent_id: u32) {
    with("winewayland_foreign_view_set_parent", &VIEWS, |v| {
        v.set_parent(hwnd, parent_id)
    })
}

/// 붙은 창들을 아래부터 `out` 에 쓰고 개수를 돌려준다.
///
/// # Safety
/// `out` 은 `capacity` 개의 usize 를 쓸 수 있어야 한다.
#[no_mangle]
pub unsafe extern "C" fn winewayland_foreign_view_stack(
    toplevel: usize,
    parent_id: u32,
    out: *mut usize,
    capacity: usize,
) -> usize {
    with("winewayland_foreign_view_stack", &VIEWS, |v| {
        if out.is_null() {
            return 0;
        }
        let mut count = 0;
        for handle in v.stack(toplevel, parent_id).take(capacity) {
            // SAFETY: count < capacity
            unsafe { out.add(count).write(handle) };
            count += 1;
        }
        count
    })
}

#[no_mangle]
pub extern "C" fn winewayland_foreign_view_next_slot(hwnd: usize) -> u32 {
    with("winewayland_foreign_view_next_slot", &VIEWS, |v| {
        v.next_slot(hwnd)
    })
}

#[no_mangle]
pub extern "C" fn winewayland_foreign_view_toplevel(hwnd: usize) -> usize {
    with("winewayland_foreign_view_toplevel", &VIEWS, |v| {
        v.toplevel_of(hwnd)
    })
}

#[no_mangle]
pub extern "C" fn winewayland_foreign_view_remove(hwnd: usize) -> usize {
    with("winewayland_foreign_view_remove", &VIEWS, |v| {
        v.remove(hwnd)
    })
}

#[no_mangle]
pub extern "C" fn winewayland_foreign_view_take_of_toplevel(toplevel: usize) -> usize {
    with("winewayland_foreign_view_take_of_toplevel", &VIEWS, |v| {
        v.take_of_toplevel(toplevel)
    })
}

#[cfg(test)]
mod tests {
    use super::*;

    fn header(width: i32, height: i32) -> FrameHeader {
        FrameHeader {
            magic: FRAME_MAGIC,
            width,
            height,
            ..Default::default()
        }
    }

    #[test]
    fn frame_is_rejected_when_header_or_size_disagrees() {
        let size = frame_size(10, 20);
        assert_eq!(size, std::mem::size_of::<FrameHeader>() + 800);
        assert!(is_valid_frame(&header(10, 20), 10, 20, size));
        assert!(!is_valid_frame(&header(10, 20), 10, 20, size - 1));
        assert!(!is_valid_frame(&header(10, 21), 10, 20, size));
        assert!(!is_valid_frame(
            &FrameHeader {
                magic: 0,
                ..header(10, 20)
            },
            10,
            20,
            size
        ));
        assert_eq!(frame_size(0, 20), 0);
        assert_eq!(frame_size(MAX_EXTENT + 1, 1), 0);
    }

    #[test]
    fn placement_is_relative_to_toplevel_plus_dc_offset() {
        let child = RawRect {
            left: 110,
            top: 220,
            right: 310,
            bottom: 370,
        };
        let root = RawRect {
            left: 100,
            top: 200,
            right: 700,
            bottom: 600,
        };
        let got = placement(
            child,
            root,
            &FrameHeader {
                offset_x: 2,
                offset_y: 3,
                ..header(50, 40)
            },
        );
        assert_eq!((got.left, got.top, got.right, got.bottom), (12, 23, 62, 63));
    }

    #[test]
    fn producer_is_reused_until_size_or_toplevel_changes() {
        let mut p = Producers::new();
        assert_eq!(p.lookup(1, 10, 10, 100), Lookup::default());
        p.store(
            1,
            10,
            10,
            Producer {
                surface: 7,
                toplevel: 100,
            },
        );
        assert_eq!(
            p.lookup(1, 10, 10, 100),
            Lookup {
                current: 7,
                stale: 0
            }
        );
        assert_eq!(
            p.lookup(1, 20, 10, 100),
            Lookup {
                current: 0,
                stale: 7
            }
        );
        assert_eq!(p.take(1), Producer::default());
        p.store(
            1,
            10,
            10,
            Producer {
                surface: 8,
                toplevel: 100,
            },
        );
        assert_eq!(
            p.lookup(1, 10, 10, 200),
            Lookup {
                current: 0,
                stale: 8
            }
        );
    }

    #[test]
    fn views_stack_descendants_above_and_track_attachment() {
        let mut v = Views::new();
        // 손자(깊이 3)가 먼저 그렸어도 자식(2)은 그 아래
        v.add(30, 3, 10, 10, 100, 3);
        v.add(20, 2, 10, 10, 100, 2);
        v.add(21, 4, 10, 10, 100, 2);
        assert!(v.needs_attach(30, 5));
        for hwnd in [30, 20, 21] {
            v.set_parent(hwnd, 5);
        }
        assert!(!v.needs_attach(30, 5));
        assert!(v.needs_attach(30, 6));
        assert_eq!(v.stack(100, 5).collect::<Vec<_>>(), vec![2, 4, 3]);
        assert_eq!(v.stack(100, 6).count(), 0);
    }

    #[test]
    fn views_replace_on_resize_rotate_buffers_and_drop_with_toplevel() {
        let mut v = Views::new();
        v.add(20, 2, 10, 10, 100, 2);
        assert_eq!(
            v.lookup(20, 10, 10, 100),
            Lookup {
                current: 2,
                stale: 0
            }
        );
        assert_eq!(
            (v.next_slot(20), v.next_slot(20), v.next_slot(20)),
            (0, 1, 0)
        );
        assert_eq!(
            v.lookup(20, 11, 10, 100),
            Lookup {
                current: 0,
                stale: 2
            }
        );
        v.add(20, 5, 11, 10, 100, 2);
        v.add(30, 6, 11, 10, 100, 3);
        assert_eq!(v.toplevel_of(30), 100);
        assert_eq!(v.remove(30), 6);
        assert_eq!((v.take_of_toplevel(100), v.take_of_toplevel(100)), (5, 0));
    }

    #[test]
    fn section_name_depends_on_window_and_size() {
        assert_ne!(section_name(1, 10, 10), section_name(1, 10, 11));
        assert_ne!(section_name(1, 10, 10), section_name(2, 10, 10));
    }
}
