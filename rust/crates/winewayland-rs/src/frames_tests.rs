use super::*;

fn rect(left: i32, top: i32, right: i32, bottom: i32) -> RawRect {
    RawRect {
        left,
        top,
        right,
        bottom,
    }
}

#[test]
fn layouts_match_c() {
    // protocol.def / hwnd_dmabuf.h 와 같아야 한다
    assert_eq!(std::mem::size_of::<FrameDesc>(), 184);
    assert_eq!(std::mem::offset_of!(FrameDesc, modifier), 104);
    assert_eq!(std::mem::offset_of!(FrameDesc, release_token), 128);
    assert_eq!(std::mem::size_of::<Release>(), 64);
    assert_eq!(std::mem::size_of::<FrameInfo>(), 88);
    assert_eq!(std::mem::offset_of!(FrameInfo, visible), 64);
}

#[test]
fn producer_rejects_bad_sizes() {
    assert!(Producer::new(0, 10).is_none());
    assert!(Producer::new(10, -1).is_none());
    assert!(Producer::new(8193, 10).is_none());
    let p = Producer::new(100, 50).unwrap();
    assert_eq!((p.stride, p.size), (400, 20000));
}

#[test]
fn producer_first_copy_is_full_then_damage() {
    let mut p = Producer::new(100, 50).unwrap();
    p.channel_opened();
    let (slot, copy) = p.begin().unwrap();
    assert_eq!((slot, copy), (0, rect(0, 0, 100, 50)));
    let desc = p.commit(slot, rect(10, 10, 20, 20)).unwrap();
    assert_eq!(desc.image_id, 0);
    assert_eq!(desc.dirty_count, 1);
    assert_eq!(desc.dirty_rects[0], [10, 10, 20, 20]);
    assert_eq!(desc.flags, FLAG_SHM | FLAG_STABLE_SLOT);
    assert!(desc_is_valid(&desc, Some(p.size as u64)));

    // 슬롯 1 은 처음이라 전체, 슬롯 0 은 돌려받은 뒤 그 사이 손상만
    p.add_damage(rect(0, 0, 5, 5));
    let (slot1, copy1) = p.begin().unwrap();
    assert_eq!((slot1, copy1), (1, rect(0, 0, 100, 50)));
    let d1 = p.commit(slot1, rect(0, 0, 5, 5)).unwrap();
    p.add_damage(rect(50, 40, 200, 200));
    let rel = Release {
        producer_unique_id: desc.producer_unique_id,
        release_token: desc.release_token,
        image_id: 0,
        ring_generation: desc.ring_generation,
        ..Default::default()
    };
    assert!(p.release(&rel));
    assert!(!p.release(&rel), "토큰은 한 번만");
    let (slot0, copy0) = p.begin().unwrap();
    assert_eq!(slot0, 0);
    // 슬롯 0 은 (0,0,5,5) 와 (50,40,100,50) 을 놓쳤다
    assert_eq!(copy0, rect(0, 0, 100, 50));
    assert_ne!(d1.release_token, desc.release_token);
}

#[test]
fn producer_ring_full_and_stale_release() {
    let mut p = Producer::new(10, 10).unwrap();
    p.channel_opened();
    let mut descs = Vec::new();
    for _ in 0..RING_SIZE {
        let (s, _) = p.begin().unwrap();
        descs.push(p.commit(s, rect(0, 0, 10, 10)).unwrap());
    }
    assert!(p.begin().is_none(), "모두 들고 있으면 기다린다");

    // 다른 생산자·세대의 release 는 무시
    let mut rel = Release {
        producer_unique_id: descs[1].producer_unique_id,
        release_token: descs[1].release_token,
        image_id: 1,
        ring_generation: descs[1].ring_generation + 1,
        ..Default::default()
    };
    assert!(!p.release(&rel));
    rel.ring_generation = descs[1].ring_generation;
    rel.producer_unique_id += 1000;
    assert!(!p.release(&rel));

    // 채널을 다시 열면 모두 비고 새 id·세대
    let old = (descs[0].producer_unique_id, descs[0].ring_generation);
    p.channel_opened();
    let (s, _) = p.begin().unwrap();
    let d = p.commit(s, rect(0, 0, 1, 1)).unwrap();
    assert_ne!((d.producer_unique_id, d.ring_generation), old);
}

#[test]
fn producer_publish_failed_frees_slot() {
    let mut p = Producer::new(10, 10).unwrap();
    p.channel_opened();
    let (s, _) = p.begin().unwrap();
    p.commit(s, rect(0, 0, 1, 1)).unwrap();
    p.publish_failed(s);
    assert_eq!(p.begin().unwrap().0, s);
}

fn desc(producer: u64, generation: u32, image_id: u32, token: u64) -> FrameDesc {
    let mut d = FrameDesc {
        version: DESC_VERSION_V1,
        flags: FLAG_SHM | FLAG_STABLE_SLOT,
        width: 10,
        height: 10,
        fourcc: SHM_XRGB8888,
        stride: 40,
        producer_unique_id: producer,
        ring_generation: generation,
        image_id,
        release_token: token,
        ..Default::default()
    };
    d.frame_seq = token as u32;
    d
}

#[test]
fn desc_validation() {
    let d = desc(1, 1, 0, 1);
    assert!(desc_is_valid(&d, Some(400)));
    assert!(!desc_is_valid(&d, Some(399)), "fd 가 작음");
    let mut bad = d;
    bad.stride = 39;
    assert!(!desc_is_valid(&bad, None));
    bad = d;
    bad.flags = FLAG_SHM;
    assert!(!desc_is_valid(&bad, None), "안정 슬롯만 받는다");
    bad = d;
    bad.width = 0;
    assert!(!desc_is_valid(&bad, None));
    bad = d;
    bad.fourcc = 0;
    assert!(!desc_is_valid(&bad, None));
    bad = d;
    bad.release_token = 0;
    assert!(!desc_is_valid(&bad, None));
}

const TOP: usize = 0x100;
const HWND: usize = 0x200;
const VIEW: usize = 0xa000;

fn consumer_with_view() -> Consumer {
    let mut c = Consumer::new();
    c.begin(TOP);
    assert_eq!(c.view(TOP, HWND), ViewLookup::default());
    c.add_view(TOP, HWND, VIEW);
    c
}

#[test]
fn consumer_imports_then_reuses_slot() {
    let mut c = consumer_with_view();
    let d0 = desc(7, 1, 0, 1);
    assert_eq!(c.frame(HWND, &d0, Some(400)).kind, ACTION_IMPORT);
    c.import_done(HWND, &d0, 0xb0);
    assert_eq!(c.present(HWND), 0xb0);
    assert_eq!(c.current_size(HWND), (10, 10));

    // 슬롯 1 의 새 프레임: 가져와 붙이면 컴포지터가 슬롯 0 을 놓는다
    let d1 = desc(7, 1, 1, 2);
    assert_eq!(c.frame(HWND, &d1, Some(400)).kind, ACTION_IMPORT);
    c.import_done(HWND, &d1, 0xb1);
    assert_eq!(c.present(HWND), 0xb1);
    c.buffer_released(0xb0);
    let rel = c.take_releases(8);
    assert_eq!(rel.len(), 1);
    assert_eq!(rel[0].view, VIEW);
    assert_eq!(rel[0].release.release_token, 1);
    assert_eq!(rel[0].release.image_id, 0);
    assert_eq!(rel[0].release.flags, RELEASE_PRESENTED);

    // 슬롯 0 을 다시 쓰면 같은 버퍼를 다시 쓴다
    let d2 = desc(7, 1, 0, 3);
    assert_eq!(
        c.frame(HWND, &d2, None),
        FrameAction {
            kind: ACTION_REUSE,
            buffer: 0xb0
        }
    );
    assert_eq!(c.present(HWND), 0xb0);
    assert!(c.take_dead(8).is_empty());
}

#[test]
fn consumer_drops_unpresented_frame() {
    let mut c = consumer_with_view();
    let d0 = desc(7, 1, 0, 1);
    c.frame(HWND, &d0, Some(400));
    c.import_done(HWND, &d0, 0xb0);
    // 붙이기 전에 다음 프레임이 왔다
    let d1 = desc(7, 1, 1, 2);
    c.frame(HWND, &d1, Some(400));
    c.import_done(HWND, &d1, 0xb1);
    let rel = c.take_releases(8);
    assert_eq!(rel.len(), 1);
    assert_eq!((rel[0].release.release_token, rel[0].release.flags), (1, RELEASE_DROPPED));
    assert_eq!(c.present(HWND), 0xb1);
    // 슬롯 0 을 다시 받으면 그대로 쓸 수 있다
    let d2 = desc(7, 1, 0, 3);
    assert_eq!(c.frame(HWND, &d2, None).kind, ACTION_REUSE);
}

#[test]
fn consumer_new_producer_drops_old_buffers() {
    let mut c = consumer_with_view();
    for (slot, token, buf) in [(0, 1, 0xb0), (1, 2, 0xb1)] {
        let d = desc(7, 1, slot, token);
        c.frame(HWND, &d, Some(400));
        c.import_done(HWND, &d, buf);
        c.present(HWND);
    }
    c.buffer_released(0xb0);
    c.take_releases(8);

    // 표면이 다시 만들어져 생산자가 바뀌었다
    let d = desc(8, 1, 0, 1);
    assert_eq!(c.frame(HWND, &d, Some(400)).kind, ACTION_IMPORT);
    // 붙어 있는 0xb1 은 남기고 0xb0 은 지운다
    assert_eq!(c.take_dead(8), vec![0xb0]);
    c.import_done(HWND, &d, 0xc0);
    assert_eq!(c.present(HWND), 0xc0);
    c.buffer_released(0xb1);
    let rel = c.take_releases(8);
    assert_eq!(rel.len(), 1);
    assert_eq!(rel[0].release.producer_unique_id, 7);
}

#[test]
fn consumer_ignores_reuse_of_held_slot() {
    let mut c = consumer_with_view();
    let d0 = desc(7, 1, 0, 1);
    c.frame(HWND, &d0, Some(400));
    c.import_done(HWND, &d0, 0xb0);
    c.present(HWND);
    // 돌려받지 않은 슬롯 0 을 다시 보냈다
    assert_eq!(c.frame(HWND, &desc(7, 1, 0, 2), None).kind, ACTION_IGNORE);
}

#[test]
fn consumer_size_change_reimports() {
    let mut c = consumer_with_view();
    let d0 = desc(7, 1, 0, 1);
    c.frame(HWND, &d0, Some(400));
    c.import_done(HWND, &d0, 0xb0);
    c.present(HWND);
    c.buffer_released(0xb0);
    c.take_releases(8);
    let mut d1 = desc(7, 1, 0, 2);
    d1.width = 20;
    d1.stride = 80;
    d1.height = 5;
    assert_eq!(c.frame(HWND, &d1, Some(400)).kind, ACTION_IMPORT);
    assert_eq!(c.take_dead(8), vec![0xb0]);
}

#[test]
fn consumer_failed_import_releases() {
    let mut c = consumer_with_view();
    let d0 = desc(7, 1, 2, 5);
    c.frame(HWND, &d0, Some(400));
    c.import_done(HWND, &d0, 0);
    let rel = c.take_releases(8);
    assert_eq!((rel[0].release.image_id, rel[0].release.flags), (2, RELEASE_FAILED));
    assert_eq!(c.present(HWND), 0);
}

#[test]
fn consumer_end_removes_unseen_and_orphans() {
    let mut c = consumer_with_view();
    let d0 = desc(7, 1, 0, 1);
    c.frame(HWND, &d0, Some(400));
    c.import_done(HWND, &d0, 0xb0);
    c.present(HWND);
    assert_eq!(c.end(TOP, 8), Vec::<usize>::new(), "이번에 봤으면 남는다");
    c.begin(TOP);
    assert_eq!(c.end(TOP, 8), vec![VIEW]);
    assert_eq!(c.take_dead(8), vec![0xb0]);
    let rel = c.take_releases(8);
    assert_eq!(rel[0].release.flags, RELEASE_ORPHANED);
    assert!(!c.has_views(TOP));
}

#[test]
fn consumer_end_in_batches() {
    let mut c = Consumer::new();
    for i in 0..5 {
        c.add_view(TOP, HWND + i, VIEW + i);
    }
    let mut all = Vec::new();
    loop {
        let part = c.remove_toplevel(TOP, 2);
        if part.is_empty() {
            break;
        }
        all.extend(part);
    }
    assert_eq!(all.len(), 5);
}

#[test]
fn consumer_view_moved_to_other_toplevel() {
    let mut c = consumer_with_view();
    assert_eq!(c.view(TOP + 1, HWND), ViewLookup { stale: VIEW, ..Default::default() });
    assert!(!c.has_views(TOP));
}

#[test]
fn consumer_reattach_presents_again() {
    let mut c = consumer_with_view();
    assert!(c.needs_attach(HWND, 3));
    c.set_parent(HWND, 3);
    assert!(!c.needs_attach(HWND, 3));
    let d0 = desc(7, 1, 0, 1);
    c.frame(HWND, &d0, Some(400));
    c.import_done(HWND, &d0, 0xb0);
    c.present(HWND);
    // 부모 표면이 바뀌었다: 같은 버퍼를 다시 붙인다
    c.set_parent(HWND, 4);
    c.buffer_released(0xb0); // 옛 표면과 함께 놓였다
    assert!(c.take_releases(8).is_empty(), "다시 붙일 버퍼는 아직 돌려주지 않는다");
    assert_eq!(c.present(HWND), 0xb0);
    // 새 프레임이 오고 나서 컴포지터가 놓으면 돌려준다
    let d1 = desc(7, 1, 1, 2);
    c.frame(HWND, &d1, Some(400));
    c.import_done(HWND, &d1, 0xb1);
    c.present(HWND);
    c.buffer_released(0xb0);
    let rel = c.take_releases(8);
    assert_eq!(rel.len(), 1);
    assert_eq!(rel[0].release.release_token, 1);
}

#[test]
fn consumer_present_returns_already_released_previous() {
    let mut c = consumer_with_view();
    let d0 = desc(7, 1, 0, 1);
    c.frame(HWND, &d0, Some(400));
    c.import_done(HWND, &d0, 0xb0);
    c.present(HWND);
    c.set_parent(HWND, 2);
    c.buffer_released(0xb0); // pending 이라 보류
    // 다시 붙이기 전에 새 프레임이 왔다: 0xb0 은 pending 에서 밀려 DROPPED 처리 없이 current 로 남는다
    let d1 = desc(7, 1, 1, 2);
    c.frame(HWND, &d1, Some(400));
    c.import_done(HWND, &d1, 0xb1);
    assert_eq!(c.present(HWND), 0xb1);
    let rel = c.take_releases(8);
    assert_eq!(rel.len(), 1, "놓인 이전 버퍼의 토큰을 돌려준다");
    assert_eq!(rel[0].release.release_token, 1);
}

#[test]
fn geometry_full_and_clipped() {
    let host = HostGeometry {
        client_x: 8,
        client_y: 30,
        client_width: 400,
        client_height: 300,
    };
    let mut info = FrameInfo {
        client: rect(10, 20, 110, 70),
        visible: rect(10, 20, 110, 70),
        visible_rects: 1,
        ..Default::default()
    };
    let g = compute_geometry(&info, &host, 100, 50);
    assert_eq!(g.visible, 1);
    assert_eq!(g.full_source, 1);
    assert_eq!(g.dst, rect(18, 50, 118, 100));

    // 최상위 client 영역 밖으로 나간 부분은 잘린다
    info.client = rect(350, 280, 450, 330);
    info.visible = info.client;
    let g = compute_geometry(&info, &host, 100, 50);
    assert_eq!(g.full_source, 0);
    assert_eq!(g.dst, rect(358, 310, 408, 330));
    assert_eq!((g.src_x, g.src_y, g.src_width, g.src_height), (0, 0, 50 * 256, 20 * 256));

    // 가려진 부분(보이는 영역)으로도 잘린다
    info.client = rect(0, 0, 100, 50);
    info.visible = rect(0, 10, 100, 50);
    let g = compute_geometry(&info, &host, 100, 50);
    assert_eq!(g.dst, rect(8, 40, 108, 80));
    assert_eq!((g.src_y, g.src_height), (10 * 256, 40 * 256));
}

#[test]
fn geometry_scales_during_resize_and_hides() {
    let host = HostGeometry {
        client_x: 0,
        client_y: 0,
        client_width: 400,
        client_height: 300,
    };
    let mut info = FrameInfo {
        client: rect(0, 0, 200, 100),
        visible: rect(0, 0, 200, 100),
        visible_rects: 1,
        ..Default::default()
    };
    // 창은 커졌는데 버퍼는 아직 옛 크기: 창 크기로 늘인다
    let g = compute_geometry(&info, &host, 100, 50);
    assert_eq!(g.dst, rect(0, 0, 200, 100));
    assert_eq!((g.src_width, g.src_height), (100 * 256, 50 * 256));

    info.visible_rects = 0;
    assert_eq!(compute_geometry(&info, &host, 100, 50).visible, 0);
    info.visible_rects = 1;
    info.client = rect(500, 0, 600, 10);
    info.visible = info.client;
    assert_eq!(compute_geometry(&info, &host, 100, 10).visible, 0);
}

#[test]
fn geometry_change_and_order_tracking() {
    let mut c = consumer_with_view();
    let g = Geometry {
        visible: 1,
        dst: rect(0, 0, 1, 1),
        ..Default::default()
    };
    assert!(c.set_pieces(HWND, g, &[]));
    assert!(!c.set_pieces(HWND, g, &[]));
    c.set_parent(HWND, 5);
    assert_eq!(c.restack(TOP, 5, &[VIEW], false), vec![Restack { view: VIEW, sibling: 0 }]);
    assert!(c.restack(TOP, 5, &[VIEW], false).is_empty(), "그대로면 요청 없음");
    assert_eq!(c.restack(TOP, 5, &[VIEW], true).len(), 1, "다시 붙였으면 강제로");
}

// 2026-12-08 niri 를 죽인 경우: 서버 목록의 모든 창이 같은 값으로 와서 같은 view 가 쌓기 순서에
// 여러 번 들어가 place_above(view, view) 가 나갔다.
#[test]
fn duplicate_window_in_list_is_skipped() {
    let mut c = consumer_with_view();
    c.begin(TOP);
    assert_eq!(c.view(TOP, HWND).view, VIEW);
    assert_eq!(c.view(TOP, HWND), ViewLookup { duplicate: 1, ..Default::default() });
    // 같은 hwnd·handle 을 두 번 넣지 않는다
    c.add_view(TOP, HWND, VIEW + 1);
    c.add_view(TOP, HWND + 1, VIEW);
    assert_eq!(c.views.len(), 1);
}

#[test]
fn restack_never_places_relative_to_itself() {
    for order in [vec![1, 1, 1, 1], vec![3, 2, 3, 1, 2, 0], vec![0, 0], vec![7], vec![]] {
        let (unique, plan) = restack_plan(&order);
        let mut placed = vec![0usize];
        for r in &plan {
            assert_ne!(r.view, r.sibling, "{order:?}");
            assert!(placed.contains(&r.sibling), "기준은 부모(0)이거나 먼저 놓은 view: {order:?}");
            assert!(!placed.contains(&r.view), "한 view 를 두 번 놓지 않는다: {order:?}");
            placed.push(r.view);
        }
        assert_eq!(plan.len(), unique.len());
    }
    // 위에서 아래 [3,2,1] → 3 을 부모 아래, 2 를 3 아래, 1 을 2 아래
    let (_, plan) = restack_plan(&[3, 2, 1]);
    assert_eq!(
        plan,
        vec![
            Restack { view: 3, sibling: 0 },
            Restack { view: 2, sibling: 3 },
            Restack { view: 1, sibling: 2 }
        ]
    );
}

fn host_geometry() -> HostGeometry {
    HostGeometry {
        client_x: 4,
        client_y: 30,
        client_width: 400,
        client_height: 300,
    }
}

#[test]
fn view_holes_clip_and_offset() {
    let host = host_geometry();
    let client = rect(10, 20, 210, 120);
    // 형제 컨트롤이 가운데를 가린 보이는 영역 (3개) + 서버의 빈 사각형 + 밖으로 나간 것
    let rects = [
        rect(10, 20, 210, 50),
        rect(10, 50, 60, 120),
        rect(160, 50, 210, 120),
        rect(0, 0, 0, 0),
        rect(500, 500, 600, 600),
    ];
    let holes = view_holes(&rects, client, &host);
    assert_eq!(
        holes,
        vec![rect(14, 50, 214, 80), rect(14, 80, 64, 150), rect(164, 80, 214, 150)]
    );
    // 최상위 client 밖으로 나간 부분은 잘린다
    let holes = view_holes(&[rect(350, 250, 450, 350)], rect(350, 250, 450, 350), &host);
    assert_eq!(holes, vec![rect(354, 280, 404, 330)]);
    // 너무 많으면 경계 사각형 하나
    let many: Vec<RawRect> = (0..40).map(|i| rect(i * 2, 0, i * 2 + 1, 10)).collect();
    assert_eq!(view_holes(&many, rect(0, 0, 400, 300), &host), vec![rect(4, 30, 83, 40)]);
}

fn consumer_showing_frame() -> Consumer {
    let mut c = consumer_with_view();
    c.set_parent(HWND, 5);
    let d0 = desc(7, 1, 0, 1);
    c.frame(HWND, &d0, Some(400));
    c.import_done(HWND, &d0, 0xb0);
    c
}

#[test]
fn holes_only_for_presented_visible_views() {
    let mut c = consumer_showing_frame();
    let shown = Geometry {
        visible: 1,
        dst: rect(0, 0, 10, 10),
        ..Default::default()
    };
    c.set_pieces(HWND, shown, &[]);
    c.set_view_holes(HWND, vec![rect(0, 0, 10, 10)]);
    // 아직 붙이지 않았다: 구멍 없음 (호스트 내용이 보여야 한다)
    assert!(!c.commit_holes(TOP));
    assert_eq!(c.holes(TOP), (vec![], 0));
    c.present(HWND);
    assert!(c.commit_holes(TOP), "새 구멍은 flush 를 기다린다");
    let (rects, version) = c.holes(TOP);
    assert_eq!(rects, vec![rect(0, 0, 10, 10)]);
    c.holes_applied(TOP, version);
    assert!(!c.holes_pending(TOP));
    assert!(!c.commit_holes(TOP), "그대로면 버전 그대로");
    // 가려지면 구멍이 사라진다
    c.set_pieces(HWND, Geometry::default(), &[]);
    c.detach(HWND);
    assert!(c.commit_holes(TOP));
    assert_eq!(c.holes(TOP).0, vec![]);
    assert!(c.holes(TOP).1 > version);
}

#[test]
fn holes_applied_ignores_future_versions_and_removal_clears() {
    let mut c = consumer_showing_frame();
    c.set_pieces(
        HWND,
        Geometry {
            visible: 1,
            dst: rect(0, 0, 10, 10),
            ..Default::default()
        },
        &[],
    );
    c.present(HWND);
    c.set_view_holes(HWND, vec![rect(0, 0, 10, 10)]);
    c.commit_holes(TOP);
    let (_, v) = c.holes(TOP);
    c.holes_applied(TOP, v + 5);
    assert!(c.holes_pending(TOP), "모르는 버전은 반영으로 치지 않는다");
    // view 가 사라지면 구멍도 사라진다
    c.begin(TOP);
    c.end(TOP, 8);
    assert!(c.commit_holes(TOP));
    assert_eq!(c.holes(TOP).0, vec![]);
    c.remove_toplevel(TOP, 8);
    assert_eq!(c.holes(TOP), (vec![], 0));
}

#[test]
fn restack_only_attached_views_of_this_parent() {
    let mut c = Consumer::new();
    c.add_view(TOP, HWND, VIEW);
    c.add_view(TOP, HWND + 1, VIEW + 1);
    c.add_view(TOP + 1, HWND + 2, VIEW + 2);
    c.set_parent(HWND, 9);
    c.set_parent(HWND + 2, 9);
    // VIEW+1 은 아직 안 붙었고, VIEW+2 는 다른 최상위 창, 0xdead 는 모르는 값
    let plan = c.restack(TOP, 9, &[VIEW + 1, VIEW, VIEW + 2, 0xdead, VIEW], true);
    assert_eq!(plan, vec![Restack { view: VIEW, sibling: 0 }]);
    assert!(c.restack(TOP, 0, &[VIEW], true).is_empty(), "부모 id 0 이면 없음");
}

fn assert_source_in_buffer(g: &Geometry, bw: u32, bh: u32) {
    if g.visible == 0 {
        return;
    }
    assert!(g.dst.right > g.dst.left && g.dst.bottom > g.dst.top, "{g:?}");
    if g.full_source != 0 {
        return;
    }
    assert!(g.src_x >= 0 && g.src_y >= 0, "{g:?}");
    assert!(g.src_width > 0 && g.src_height > 0, "{g:?}");
    assert!(g.src_x as i64 + g.src_width as i64 <= bw as i64 * 256, "{g:?}");
    assert!(g.src_y as i64 + g.src_height as i64 <= bh as i64 * 256, "{g:?}");
}

#[test]
fn geometry_source_stays_in_buffer_for_any_input() {
    let host = HostGeometry {
        client_x: 3,
        client_y: 25,
        client_width: 997,
        client_height: 661,
    };
    let edges = [i32::MIN, -100_000, -7, -1, 0, 1, 3, 199, 333, 660, 661, 996, 997, 1000, 70_000, i32::MAX];
    let sizes = [(1u32, 1u32), (3, 7), (300, 200), (8192, 8192)];
    let mut n = 0;
    for &l in &edges {
        for &r in &edges {
            for &(bw, bh) in &sizes {
                let info = FrameInfo {
                    client: rect(l, l / 2, r, r / 3),
                    visible: rect(l.saturating_add(1), i32::MIN, r, i32::MAX),
                    visible_rects: 1,
                    ..Default::default()
                };
                assert_source_in_buffer(&compute_geometry(&info, &host, bw, bh), bw, bh);
                n += 1;
            }
        }
    }
    assert!(n > 1000);
    // 서버가 독(0x55555555) 값을 준 경우도
    let poison = FrameInfo {
        hwnd: 0x5555_5555,
        client: rect(0x5555_5555, 0x5555_5555, 0x5555_5555, 0x5555_5555),
        visible: rect(0x5555_5555, 0x5555_5555, 0x5555_5555, 0x5555_5555),
        visible_rects: 0x5555_5555,
        ..Default::default()
    };
    assert_eq!(compute_geometry(&poison, &host, 10, 10).visible, 0);
    // 버퍼 크기가 비정상이면 숨긴다
    let ok = FrameInfo {
        client: rect(0, 0, 10, 10),
        visible: rect(0, 0, 10, 10),
        visible_rects: 1,
        ..Default::default()
    };
    assert_eq!(compute_geometry(&ok, &host, 0, 10).visible, 0);
    assert_eq!(compute_geometry(&ok, &host, 8193, 10).visible, 0);
}

#[test]
fn geometry_fractional_scale_rounds_inside() {
    // 창 3픽셀 중 가운데만 보이고 버퍼는 7픽셀: 7/3 비율이 1/256 로 떨어지지 않는다
    let host = HostGeometry {
        client_x: 0,
        client_y: 0,
        client_width: 2,
        client_height: 100,
    };
    let info = FrameInfo {
        client: rect(-1, 0, 2, 3),
        visible: rect(-1, 0, 2, 3),
        visible_rects: 1,
        ..Default::default()
    };
    let g = compute_geometry(&info, &host, 7, 7);
    assert_eq!(g.visible, 1);
    assert_source_in_buffer(&g, 7, 7);
}

#[test]
fn producer_registry_reuses_same_size() {
    let mut r = ProducerRegistry::new();
    assert_eq!(r.lookup(HWND, 10, 10), Lookup::default());
    r.store(HWND, 10, 10, 0x50);
    assert_eq!(r.lookup(HWND, 10, 10), Lookup { current: 0x50, stale: 0 });
    // 크기가 바뀌면 빼서 돌려준다
    assert_eq!(r.lookup(HWND, 20, 10), Lookup { current: 0, stale: 0x50 });
    assert_eq!(r.lookup(HWND, 20, 10), Lookup::default());
    r.store(HWND, 20, 10, 0x60);
    assert_eq!(r.take(HWND), 0x60);
    assert_eq!(r.take(HWND), 0);
}

#[test]
fn consumer_detach_presents_again_when_shown() {
    let mut c = consumer_with_view();
    let d0 = desc(7, 1, 0, 1);
    c.frame(HWND, &d0, Some(400));
    c.import_done(HWND, &d0, 0xb0);
    assert_eq!(c.present(HWND), 0xb0);
    c.detach(HWND);
    c.buffer_released(0xb0);
    assert!(c.take_releases(8).is_empty(), "다시 보일 때 쓸 버퍼라 아직 돌려주지 않는다");
    assert_eq!(c.present(HWND), 0xb0);
}

fn rounded_info() -> FrameInfo {
    // 로그인 창처럼 둥근 모서리 모양으로 보이는 창 (client 455x669)
    FrameInfo {
        client: rect(0, 47, 455, 716),
        visible: rect(0, 47, 455, 716),
        visible_rects: 7,
        ..Default::default()
    }
}

fn rounded_rects() -> Vec<RawRect> {
    // 위아래 모서리가 단계적으로 잘린 사각형들 (서버는 영역을 위에서 아래로 가로띠로 준다)
    vec![
        rect(5, 47, 450, 48),
        rect(2, 48, 453, 51),
        rect(0, 51, 455, 710),
        rect(2, 710, 453, 713),
        rect(5, 713, 450, 716),
    ]
}

#[test]
fn pieces_follow_a_shaped_visible_region() {
    let host = HostGeometry {
        client_x: 0,
        client_y: 0,
        client_width: 455,
        client_height: 716,
    };
    let info = rounded_info();
    let rects = rounded_rects();
    let pieces = view_pieces(&info, &rects, &host, 455, 669);
    assert_eq!(pieces.len(), rects.len(), "사각형마다 조각 하나");
    // 조각의 도착지는 사각형 그대로이고, 합치면 경계 상자 안에서 사각형들과 같은 면적이다
    for (g, r) in pieces.iter().zip(&rects) {
        assert_eq!(g.visible, 1);
        assert_eq!(g.dst, *r);
        // 출처는 늘 버퍼 안, 도착지는 양수 크기 (compositor 프로토콜 요구)
        assert!(g.src_x >= 0 && g.src_y >= 0 && g.src_width > 0 && g.src_height > 0);
        assert!(g.src_x as i64 + g.src_width as i64 <= 455 * FIXED_ONE);
        assert!(g.src_y as i64 + g.src_height as i64 <= 669 * FIXED_ONE);
        assert!(g.dst.right > g.dst.left && g.dst.bottom > g.dst.top);
    }
    let covered: i64 = pieces.iter().map(|g| rect_area(g.dst)).sum();
    let expect: i64 = rects.iter().map(|&r| rect_area(r)).sum();
    assert_eq!(covered, expect);
    // 모서리 바깥은 어느 조각도 덮지 않는다
    for corner in [(0, 47), (454, 47), (0, 715), (454, 715)] {
        assert!(
            !pieces
                .iter()
                .any(|g| corner.0 >= g.dst.left && corner.0 < g.dst.right && corner.1 >= g.dst.top && corner.1 < g.dst.bottom),
            "모서리 {corner:?} 는 비어 있어야 한다"
        );
    }
}

#[test]
fn pieces_collapse_to_one_when_the_rects_fill_the_bounds() {
    let host = HostGeometry {
        client_x: 4,
        client_y: 30,
        client_width: 455,
        client_height: 716,
    };
    let info = rounded_info();
    // 빈틈없이 채우는 두 띠 → 하나
    let rects = [rect(0, 47, 455, 300), rect(0, 300, 455, 716)];
    let one = view_pieces(&info, &rects, &host, 455, 669);
    assert_eq!(one.len(), 1);
    assert_eq!(one[0], compute_geometry(&info, &host, 455, 669));
    // 사각형 하나나 없음도 하나
    assert_eq!(view_pieces(&info, &rects[..1], &host, 455, 669).len(), 1);
    assert_eq!(view_pieces(&info, &[], &host, 455, 669).len(), 1);
}

#[test]
fn pieces_merge_neighbours_when_there_are_too_many() {
    let host = HostGeometry {
        client_x: 0,
        client_y: 0,
        client_width: 455,
        client_height: 716,
    };
    let info = rounded_info();
    // 둥근 모서리가 많은 가로띠로 오는 경우 (큰 반경): 조각 상한 이내로 합친다
    let many: Vec<RawRect> = (0..40)
        .map(|i| {
            let inset = if i < 20 { 20 - i } else { i - 19 };
            rect(inset, 47 + i * 16, 455 - inset, 47 + (i + 1) * 16)
        })
        .collect();
    let pieces = view_pieces(&info, &many, &host, 455, 669);
    assert!(pieces.len() > 1 && pieces.len() <= MAX_PIECES, "{}", pieces.len());
    // 합친 조각들은 원래 사각형들을 모두 덮고 (빠진 데가 없고) 서로 겹치지 않는다
    for r in &many {
        let covered: i64 = pieces
            .iter()
            .map(|g| rect_area(intersect(g.dst, *r)))
            .sum();
        assert_eq!(covered, rect_area(*r), "{r:?}");
    }
    for g in &pieces {
        assert!(g.src_x >= 0 && g.src_y >= 0 && g.src_width > 0 && g.src_height > 0);
        assert!(g.src_x as i64 + g.src_width as i64 <= 455 * FIXED_ONE);
        assert!(g.src_y as i64 + g.src_height as i64 <= 669 * FIXED_ONE);
    }
    // 합치기는 이웃끼리만 하므로, 가운데가 가장 넓은 모양에서 위아래 끝 모서리 바깥을 덜 덮는다
    let outside_top_left = pieces.iter().any(|g| g.dst.left == 0 && g.dst.top == 47);
    assert!(!outside_top_left, "맨 위 띠는 모서리까지 가지 않아야 한다");
    // 너무 많으면 경계 상자 하나
    let huge: Vec<RawRect> = (0..(MAX_MERGE_RECTS as i32 + 1)).map(|i| rect(i % 400, 47, i % 400 + 5, 100)).collect();
    let one = view_pieces(&info, &huge, &host, 455, 669);
    assert_eq!(one.len(), 1);
    assert_eq!(one[0], compute_geometry(&info, &host, 455, 669));
}

#[test]
fn pieces_are_empty_when_hidden_and_never_exceed_the_buffer() {
    let host = HostGeometry {
        client_x: 0,
        client_y: 0,
        client_width: 455,
        client_height: 716,
    };
    let mut info = rounded_info();
    // 버퍼가 없거나 영역이 없으면 보이지 않는다
    assert!(view_pieces(&info, &rounded_rects(), &host, 0, 0).is_empty());
    info.visible_rects = 0;
    assert!(view_pieces(&info, &rounded_rects(), &host, 455, 669).is_empty());
    // 크기 조절 중 버퍼가 창과 달라도(작아도 커도) 출처가 버퍼 밖으로 나가지 않는다
    info = rounded_info();
    for (bw, bh) in [(1, 1), (100, 50), (455, 669), (1000, 2000), (456, 670)] {
        for g in view_pieces(&info, &rounded_rects(), &host, bw, bh) {
            assert!(g.src_x >= 0 && g.src_y >= 0 && g.src_width > 0 && g.src_height > 0, "{bw}x{bh}");
            assert!(g.src_x as i64 + g.src_width as i64 <= bw as i64 * FIXED_ONE, "{bw}x{bh}");
            assert!(g.src_y as i64 + g.src_height as i64 <= bh as i64 * FIXED_ONE, "{bw}x{bh}");
        }
    }
    // 잘못된 사각형(빈 것, 거꾸로, 밖)이 섞여도 패닉 없이 보이는 것만 남긴다
    let bad = [rect(0, 0, 0, 0), rect(100, 100, 50, 50), rect(900, 900, 1000, 1000), rect(0, 47, 455, 716)];
    let pieces = view_pieces(&info, &bad, &host, 455, 669);
    assert!(!pieces.is_empty());
    assert!(pieces.iter().all(|g| g.visible == 1));
}

#[test]
fn set_pieces_reports_changes_only() {
    let mut c = consumer_with_view();
    let host = HostGeometry {
        client_x: 0,
        client_y: 0,
        client_width: 455,
        client_height: 716,
    };
    let info = rounded_info();
    let whole = compute_geometry(&info, &host, 455, 669);
    let pieces = view_pieces(&info, &rounded_rects(), &host, 455, 669);
    assert!(c.set_pieces(HWND, whole, &pieces));
    assert!(!c.set_pieces(HWND, whole, &pieces), "그대로면 바뀐 게 아니다");
    assert!(c.set_pieces(HWND, whole, &pieces[..2]), "조각 수가 바뀌면 바뀐 것");
    c.set_parent(HWND, 9);
    assert!(c.set_pieces(HWND, whole, &pieces[..2]), "부모가 바뀌면 처음부터");
    assert!(!c.set_pieces(0xdead, whole, &pieces), "모르는 창은 바뀐 게 없다");
}

fn popup_info(window: RawRect) -> FrameInfo {
    FrameInfo {
        window,
        client: window,
        visible: window,
        visible_rects: 1,
        opened: FRAME_OPENED | FRAME_POPUP,
        ..Default::default()
    }
}

#[test]
fn popup_geometry_is_not_clipped_to_the_host_and_crops_the_buffer_one_to_one() {
    let host = HostGeometry {
        client_x: 4,
        client_y: 30,
        client_width: 455,
        client_height: 716,
    };
    // 호스트 client 왼쪽 아래 모서리에 걸친 말풍선 (window 가 client 밖으로 1px 나간다)
    let info = popup_info(rect(-1, 690, 150, 717));
    // win32u 의 표면은 창보다 128 단위로 크다: 늘이지 않고 왼쪽 위를 잘라 쓴다
    let g = compute_geometry(&info, &host, 256, 128);
    assert_eq!(g.visible, 1);
    assert_eq!(g.full_source, 0);
    assert_eq!(g.dst, rect(3, 720, 154, 747), "호스트 client 오프셋만 더하고 자르지 않는다");
    assert_eq!((g.src_x, g.src_y), (0, 0));
    assert_eq!((g.src_width, g.src_height), (151 * FIXED_ONE as i32, 27 * FIXED_ONE as i32));
    // 버퍼가 창보다 작으면(크기 조절 중) 있는 만큼만 보인다
    let g = compute_geometry(&info, &host, 100, 20);
    assert_eq!(g.dst, rect(3, 720, 103, 740));
    assert_eq!((g.src_width, g.src_height), (100 * FIXED_ONE as i32, 20 * FIXED_ONE as i32));
    // 보이는 영역이 일부면 그만큼만, 출처도 같은 위치에서
    let mut part = info;
    part.visible = rect(50, 700, 150, 717);
    let g = compute_geometry(&part, &host, 256, 128);
    assert_eq!(g.dst, rect(54, 730, 154, 747));
    assert_eq!(g.src_x, 51 * FIXED_ONE as i32);
    assert_eq!(g.src_y, 10 * FIXED_ONE as i32);
    // 모든 경우에 출처는 버퍼 안, 도착지는 양수 크기
    for (bw, bh) in [(1, 1), (256, 128), (151, 27), (152, 28), (4000, 4000)] {
        let g = compute_geometry(&info, &host, bw, bh);
        if g.visible == 0 {
            continue;
        }
        assert!(g.src_x >= 0 && g.src_y >= 0 && g.src_width > 0 && g.src_height > 0, "{bw}x{bh}");
        assert!(g.src_x as i64 + g.src_width as i64 <= bw as i64 * FIXED_ONE, "{bw}x{bh}");
        assert!(g.src_y as i64 + g.src_height as i64 <= bh as i64 * FIXED_ONE, "{bw}x{bh}");
        assert!(g.dst.right > g.dst.left && g.dst.bottom > g.dst.top, "{bw}x{bh}");
    }
}

#[test]
fn popup_geometry_hides_when_empty_or_absurd() {
    let host = HostGeometry {
        client_x: 0,
        client_y: 0,
        client_width: 0, // 호스트 client 가 0 이어도 팝업은 보인다
        client_height: 0,
    };
    let info = popup_info(rect(10, 10, 60, 40));
    assert_eq!(compute_geometry(&info, &host, 64, 64).visible, 1);
    // 영역이 없거나 비었거나 버퍼가 없으면 안 보임
    let mut none = info;
    none.visible_rects = 0;
    assert_eq!(compute_geometry(&none, &host, 64, 64).visible, 0);
    assert_eq!(compute_geometry(&info, &host, 0, 0).visible, 0);
    let mut away = info;
    away.visible = rect(500, 500, 600, 600);
    assert_eq!(compute_geometry(&away, &host, 64, 64).visible, 0);
    // 엄청나게 큰 창과 거꾸로 된 창은 안 보임
    assert_eq!(compute_geometry(&popup_info(rect(0, 0, 1_000_000, 10)), &host, 64, 64).visible, 0);
    assert_eq!(compute_geometry(&popup_info(rect(50, 50, 10, 10)), &host, 64, 64).visible, 0);
    assert_eq!(compute_geometry(&popup_info(rect(i32::MIN, i32::MIN, i32::MAX, i32::MAX)), &host, 64, 64).visible, 0);
}

#[test]
fn popup_stacking_is_separate_from_the_views_below_the_parent() {
    let mut c = Consumer::new();
    for (i, hwnd) in [(0usize, 1usize), (1, 2), (2, 3), (3, 4)] {
        c.begin(TOP);
        let _ = i;
        c.add_view(TOP, hwnd, 0x100 + hwnd);
        c.set_parent(hwnd, 5);
    }
    // 아래 두 개는 부모 아래, 위 두 개는 팝업
    let below = c.restack(TOP, 5, &[0x101, 0x102], false);
    assert_eq!(below, vec![Restack { view: 0x101, sibling: 0 }, Restack { view: 0x102, sibling: 0x101 }]);
    // 팝업은 아래에서 위로 [3, 4]: 3 이 부모 위, 4 가 3 위
    let up = c.restack_popups(TOP, 5, &[0x103, 0x104], false);
    assert_eq!(up, vec![Restack { view: 0x103, sibling: 0 }, Restack { view: 0x104, sibling: 0x103 }]);
    // 각자 그대로면 요청이 없고, 서로의 기억을 건드리지 않는다
    assert!(c.restack(TOP, 5, &[0x101, 0x102], false).is_empty());
    assert!(c.restack_popups(TOP, 5, &[0x103, 0x104], false).is_empty());
    // 팝업 순서만 바뀌면 팝업만 다시 쌓는다
    let up = c.restack_popups(TOP, 5, &[0x104, 0x103], false);
    assert_eq!(up.len(), 2);
    assert!(c.restack(TOP, 5, &[0x101, 0x102], false).is_empty());
    // 강제하면 다시
    assert_eq!(c.restack_popups(TOP, 5, &[0x104, 0x103], true).len(), 2);
    // 자기 자신 기준은 없다
    for r in c.restack_popups(TOP, 5, &[0x103, 0x103, 0x104], true) {
        assert_ne!(r.view, r.sibling);
    }
}

#[test]
fn producer_argb_changes_the_format_of_the_frames() {
    let mut p = Producer::new(100, 50).unwrap();
    p.channel_opened();
    let (slot, _) = p.begin().unwrap();
    let xrgb = p.commit(slot, rect(0, 0, 10, 10)).unwrap();
    assert_eq!(xrgb.fourcc, SHM_XRGB8888);

    let mut p = Producer::new(100, 50).unwrap();
    p.channel_opened();
    p.set_argb();
    let (slot, _) = p.begin().unwrap();
    let argb = p.commit(slot, rect(0, 0, 10, 10)).unwrap();
    assert_eq!(argb.fourcc, SHM_ARGB8888);
    assert!(desc_is_valid(&argb, Some(p.size as u64)));
}
