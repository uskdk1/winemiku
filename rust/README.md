# winemiku Rust 모듈 규약

Wine 드라이버·DLL 중 **Linux 측 프로토콜(D-Bus, Wayland 등)과 통신하는 부분**을 Rust `staticlib`(`lib<모듈>_rs.a`)으로 분리해 관리하는 워크스페이스다.

## 1. 책임 경계 (C 어댑터 vs Rust)

```text
[Windows 앱 / win32u / Wine 내부 구조체]
        │  (Wine 버전마다 바뀔 수 있음)
        ▼
[얇은 C 어댑터 (dlls/<모듈>/*.c)]   ← Wine 구조체 해석·판단(Policy)
        │  고정된 평면 C ABI (원시 값, 불투명 핸들, 양방향 콜백)
        ▼
[Rust (rust/crates/<모듈>-rs)]      ← Linux 프로토콜 실행·독립 상태(Mechanism)
        │
        ▼
[Linux (D-Bus, Wayland, Portal 등)]
```

- **Wine 내부 구조체를 Rust에 넘기지 않는다.**
  - `struct wayland_win_data`, `struct wayland_surface`, `NOTIFYICONDATAW`, `RECT` 같은 Wine 헤더 의존 타입은 C 어댑터에서만 다룬다.
  - Rust는 `u64`, `i32`, `*const c_char`(UTF-8), `*const u8` + 길이 같은 평면 C 값만 받는다.
  - 덕분에 Wine 버전이 올라가도 `winemiku-rust-libs`는 Wine 소스와 독립적으로 빌드·캐시된다.
- **판단(Policy)은 C, 실행·독립 상태(Mechanism)는 Rust.**
  - 창이 `managed`인지 `popup`인지, 어느 `owner`에 붙을지처럼 Win32 창 속성에 의존하는 판단은 C 어댑터에 둔다. Wine 창 상태를 Rust에 복제하지 않는다.
  - D-Bus 세션·재등록·디바운스, Freedesktop 알림, 트레이 메뉴 캐처(`wlr-layer-shell`)처럼 Wine 창 트리와 독립적인 Linux 측 상태와 프로토콜 실행은 Rust가 담당한다.

## 2. FFI 및 콜백 규약

- **양방향 콜백과 `user_data`**:
  - C → Rust(명령)와 Rust → C(이벤트) 모두 명시적 `extern "C"` 함수로 정의한다.
  - Rust → C 콜백은 항상 `void *user_data`를 함께 전달한다.
  - 콜백은 Rust 백그라운드 스레드(`zbus` 등)에서 호출될 수 있으므로, C 콜백 본문은 **스레드 안전한 호출**(`NtUserPostMessage`, `NtUserSetProp`, 락/atomic 기반 전달 등)만 수행한다.
- **종료 라이프사이클**:
  - `*_shutdown()` / `*_destroy()`는 Rust 백그라운드 스레드가 완전히 `join`된 뒤에 반환한다. 반환 이후에는 등록된 콜백이나 `user_data`에 절대 접근하지 않는다.
- **패닉 차단과 forced-unwind**:
  - 모든 `extern "C"` 진입점은 `wine_ffi::ffi_guard`로 감싸 패닉이 C 스택으로 unwind되지 않게 막고, 원인을 Wine 로그(`WINEDEBUG`)로 남긴다.
  - 단, Wine이 프로세스 종료 시 `SIGUSR1` → `pthread_exit`(glibc forced-unwind)로 블로킹 스레드를 강제 종료할 수 있으므로, 오래 대기하는 블로킹 구간(`Condvar::wait_timeout` 등)은 `catch_unwind` 바깥에 두어 `FATAL: exception not rethrown`을 방지한다.

## 3. Wayland 불투명 핸들 소유권 규약

- `wl_display*`, `wl_surface*`, `wl_output*` 등은 Wine 내부 구조체가 아니라 `libwayland-client`의 안정된 C ABI이므로 불투명 포인터(`*mut c_void`)로 주고받을 수 있다.
- **소유권은 "만든 쪽이 `destroy`한다"로 고정한다.**
  - C가 만든 `wl_display*` / 창 `wl_surface*`는 Rust가 빌려 쓰기만 하며 절대 `destroy`하지 않는다.
  - Rust가 만든 보조 객체(`zwlr_layer_surface_v1`, 캐처 표면 등)는 Rust가 소유하고 `Drop`에서 정리한다.

## 4. 새 드라이버·모듈 추가 방법

1. `rust/crates/<모듈베이스>-rs` 크레이트 생성 (`crate-type = ["staticlib", "rlib"]`, `wine-ffi` 의존).
   - 예: `winewayland.drv` → `winewayland-rs`, `wpnapps` → `wpnapps-rs`.
2. `flake.nix`의 `winemiku-rust-libs`가 워크스페이스의 모든 `lib*_rs.a`를 자동으로 `$out/lib/`에 설치한다.
3. 로컬에서는 `wm-build <모듈>`이 대응하는 `rust/crates/<모듈베이스>-rs`를 자동 빌드한 뒤 `WINEMIKU_RUST_LIBDIR`를 넘겨 `make`를 실행한다.
4. `rust/Cargo.lock` 변경 시 반드시 git에 함께 커밋한다 (Nix `buildRustPackage` 재현 빌드용).
