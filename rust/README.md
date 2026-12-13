# winemiku Rust 모듈 규약

Wine 드라이버·DLL의 **판단 로직과 Linux 측 프로토콜(D-Bus, Wayland 등) 처리**를 Rust `staticlib`(`lib<모듈>_rs.a`)으로 분리해 관리하는 워크스페이스다.

## 1. 책임 경계 (C 어댑터 vs Rust)

```text
[Windows 앱 / win32u / Wine 내부 구조체]
        │  (Wine 버전마다 바뀔 수 있음)
        ▼
[얇은 C 어댑터 (dlls/<모듈>/*.c)]   ← Win32 값 수집, Win32·Wayland 호출
        │  고정된 평면 C ABI (원시 값, repr(C) 구조체, 불투명 핸들, 양방향 콜백)
        ▼
[Rust (rust/crates/<모듈>-rs)]      ← 판단, 상태, Linux 프로토콜 처리
        │
        ▼
[Linux (D-Bus, Wayland, Portal 등)]
```

- **판단은 Rust, C는 입력 수집과 호출만 한다.**
  - 창이 `managed`인지 `popup`인지, 어느 `owner`에 붙을지처럼 Win32 창 속성에 의존하는 판단도 Rust에 둔다. C는 필요한 값을 뽑아 넘기고 결과대로 호출한다.
  - 새 판단은 C 분기에 끼워 넣지 않는다. 고칠 곳에 C 판단이 남아 있으면 먼저 Rust로 옮긴다.
  - 같은 규칙의 C 복사본(사전 검사 포함)을 두지 않는다.
  - Rust를 링크하지 않는 곳(`win32u`, `server`, PE 쪽 DLL 등)의 로직은 C에 둔다.
- **상태 원본은 한 곳에만 둔다.** Rust가 가진 상태를 C 필드로 복사해 두지 않는다. 예: surface 의 configure 상태(pending → requested → processing → current)는 `WinState` 에만 있고, C 는 읽을 때 getter 로 받고 `xdg_surface_ack_configure` 같은 Wayland 호출만 한다.
- **Wine 내부 구조체를 Rust에 넘기지 않는다.**
  - `struct wayland_win_data`, `struct wayland_surface`, `NOTIFYICONDATAW`, `RECT` 같은 Wine 헤더 의존 타입은 C 어댑터에서만 다룬다.
  - Rust는 `u64`, `i32`, `*const c_char`(UTF-8), `*const u8` + 길이 같은 평면 C 값과, 그런 값으로만 된 `repr(C)` 구조체를 받는다.
  - 덕분에 Wine 버전이 올라가도 `winemiku-rust-libs`는 Wine 소스와 독립적으로 빌드·캐시된다.

### 판단을 Rust에 두는 이유

처음에는 "판단은 C, 실행은 Rust"로 정했지만, 이식을 진행하며 판단도 Rust로 옮기는 것으로 바꿨다.

- **Wine 없이 시험할 수 있다.** 판단이 값만 받는 함수라 `wm-rust-test`(단위 테스트)로 확인한다. C 분기 안에 있으면 Wine을 빌드해 앱을 띄워야 한다.
- **규칙이 한 곳에 모인다.** C와 Rust에 나눠 두면 한쪽만 고쳐 어긋난다.
- **패치가 작아진다.** `rust/`의 코드는 `patches/` 밖에 있어, Wine 버전을 올릴 때 충돌할 수 있는 줄이 줄어든다.

대가도 있다. 구조체와 상수를 C와 Rust 양쪽에서 맞춰야 하고, 옮기면서 동작이 달라질 수 있다(좌표 반올림, 전체화면 크기 판정에서 실제로 어긋난 적이 있다). 옮길 때는 이전 C 분기와 대조하는 테스트를 먼저 쓴다.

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
