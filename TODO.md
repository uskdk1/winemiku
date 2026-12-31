# 다음에 할 것

2026-12-13 기준. 끝난 항목은 지운다. `.cache/handoff/` 는 커밋하지 않는 로컬 인수인계 자료다.

## 창·Wayland

- [ ] **주인 창만 옮기면 팝업(subsurface)이 따라가지 않음.** 주인 창을 최대화·이동해도 팝업 위치를 다시 계산하지 않는다. 팝업이 다음에 움직일 때 맞춰진다. 주인 창의 `WindowPosChanged` 에서 딸린 팝업을 찾아 다시 배치해야 한다.
- [ ] **niri 에서 창 전체 투명도가 안 됨.** niri 26.04 에 `wp_alpha_modifier_v1` 이 없어 `SetLayeredWindowAttributes(LWA_ALPHA)` 가 무시된다.
- [ ] **다른 프로세스의 OpenGL 자식 창이 안 보임.** 시험 프로그램에서만 봤고 원인은 보지 않았다 (시험 프로그램 문제일 수도 있다). Wine 11.23 이 win32u 에 다른 프로세스 OpenGL 표시를 새로 넣었으니(`930d6bc`) 다시 볼 것.
- [ ] 개발 런타임의 FL Studio(`daw` prefix)가 체험판 안내를 띄움. 원래 등록해 둔 상태였는지 확인.
- [ ] **Wine 창에서 밖으로 끌어내기.** 0017 은 들어오는 방향만 한다. ole32 `DoDragDrop` 을 `wl_data_source` + `start_drag` 로 넘겨야 한다 (같은 프로세스가 소스·대상이면 이벤트 스레드가 파이프를 기다리다 막히지 않게 할 것). 들어오는 쪽도 지금은 파일·글자만, 이미지(`image/png`)는 안 받음.
- [ ] **카카오톡이 전체 화면·최대화를 오가다 한 번 죽음 (원인 모름, 재현 안 됨).** 2026-12-31 개발 런타임, 채팅창을 보조 모니터에서 메인으로 옮겨 조작하던 중. 마지막 스왑체인은 1920x1080(전체 화면 크기). niri 명령으로 전체 화면 약 120번, 최대화 약 55번을 반복해도 안 죽었다 (마우스 조작과 채팅창을 새로 켠 상태는 시험 안 함). 카카오톡이 예외를 직접 처리해 코어덤프가 없고, 덤프는 `CrashReporter.exe` 가 지운다. 잡으려면 `WINEDEBUG=+timestamp,+pid,+seh` 로 띄우고 prefix 의 `.sentry-native` 에 생기는 덤프를 바로 복사해 둘 것.
- [ ] 앱이 창 크기를 잠깐 바꾸면 컴포지터 전체 화면 상태가 너무 일찍 풀림 (`WinState`, 옮기기 전 `window.c` 때부터 있던 동작)

## Rust 로 옮길 것 (판단은 Rust, C 는 입력 수집과 호출만)

권하는 순서대로.

- [ ] `display.c`: 작업 영역 표, 패널 위치 추정
- [ ] `wpnapps/toast_notification.c`: 알림 XML 파싱 (PE 쪽이라 파싱을 `wpnapps-rs` 로 넘기는 구조 변경 필요)
- [ ] `wayland_surface.c`: 트레이 메뉴 배치 (오버레이 배치는 이미 Rust)
- [ ] `wayland_systray.c`: 클릭을 창 메시지로 바꾸는 규칙
- [ ] `hwnd_frames.c`: 빈 픽셀·알파 검사, 크기 올림, C 와 Rust 에 나뉜 producer 상태
- [ ] `wayland_pointer.c`: 커서 가두기, 메뉴 피하기, 바깥 클릭 닫기 판정

`win32u`, `server`, `ntdll`, `gdiplus`, `wintrust`, UI Automation, COM 인터페이스, 웹뷰 `glue.c` 는 C 로 둔다.

## 중복 정리

2026-12-23 에 정리함. 아래는 일부러 남긴 것.

- 창↔표면 좌표 변환 (`map_rect_*_surface`): C 쪽은 Wine 원본 함수라 두고, Rust 시험이 같은 반올림을 확인한다.
- `reapply_cursor_clipping`: Wine 원본에 있던 중복.

## 입력

- [ ] **한 줄 입력칸 한글이 됐다 안 됐다 함.** Wine 메모장 찾기(Ctrl+F), 웹뷰 prompt 대화 상자. 여러 줄 입력칸은 정상. `user32` `edit.c` 또는 `winewayland` text-input 쪽으로 추정.

## 웹뷰

자세한 내용은 `.cache/handoff/webview-webkit.md`.

- [ ] 웹 알림 표시 (권한은 되지만 `show-notification` 미처리)
- [ ] 다운로드 진행·완료 표시
- [ ] `ContextMenuRequested` (지금은 기본 메뉴만)
- [ ] 앱 종료 뒤 `wm-webview-host` 가 남은 사례: 재현 조건과 앱 감시가 그때 동작하는지 확인. 아래 소켓 이름 충돌 때 한 번 재현됨 (2026-12-23)
- [ ] 소켓 이름 `/tmp/wm-webview-<Wine PID>-<번호>.sock` 이 prefix 끼리 겹칠 수 있음 (Wine PID 는 prefix 마다 따로). 두 prefix 의 앱을 동시에 띄우면 한쪽 웹뷰가 안 뜸 (`wv-runtime` `host.rs`)
- [ ] 앱이 이벤트 처리 함수 안에서 `GetDeferral` 뒤 바로 `Complete` 를 부르면 `E_UNEXPECTED` 가 나고 결정이 끝나지 않음 (`wv-runtime` `DeferralSlot`)
- [ ] 리소스 필터가 `*` 이면 가로챈 요청의 `User-Agent` 가 앱이 정한 값(`put_UserAgent`)이 아니라 기본값으로 나감
- [ ] 리소스 필터가 `*` 이면 iframe 의 첨부 파일 응답에서 `DownloadStarting` 이 안 옴
- 범위 밖: 위치(GeoClue 없음), 카메라·마이크(WPE 캡처 미빌드)

## 앱 호환성

- [ ] Google Drive: Dokan 가상 드라이브 → 리눅스 FUSE 로 옮기는 계층 (큰 작업)
- [ ] CurseForge 설치기: `nsis7z` 플러그인이 압축을 풀었다고 하지만 파일이 안 생김
- [ ] EA 앱 설치기: MSI 서비스 등록에서 1923 (원인 미확인)
- [ ] 스토브: Qt 플러그인 로드 중 로더 잠금 60초 이상

## 화면 없이 시험하는 법

- headless sway: `WLR_BACKENDS=headless WLR_LIBINPUT_NO_DEVICES=1 WLR_RENDERER=gles2`, 캡처는 `grim`.
- 최대화처럼 sway 에 없는 동작은 그 sway 안에 niri 를 띄운다 (`WAYLAND_DISPLAY=<sway> niri -c <설정>`).
- 포인터는 `zwlr_virtual_pointer_v1` 도우미, 트레이는 `dbus-run-session` 안에서.
- 수정 전후 `winewayland.so` 를 같은 시나리오로 돌려 `WAYLAND_DEBUG=1` 기록과 캡처를 비교한다. 위치·표시 문제는 요청 기록만 보지 말고 캡처로 확인한다.
