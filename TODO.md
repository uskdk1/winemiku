# 다음에 할 것

2026-12-13 기준. 끝난 항목은 지운다. `.cache/handoff/` 는 커밋하지 않는 로컬 인수인계 자료다.

## 창·Wayland

- [ ] **주인 창만 옮기면 팝업(subsurface)이 따라가지 않음.** 주인 창을 최대화·이동해도 팝업 위치를 다시 계산하지 않는다. 팝업이 다음에 움직일 때 맞춰진다. 주인 창의 `WindowPosChanged` 에서 딸린 팝업을 찾아 다시 배치해야 한다.
- [ ] **niri 에서 창 전체 투명도가 안 됨.** niri 26.04 에 `wp_alpha_modifier_v1` 이 없어 `SetLayeredWindowAttributes(LWA_ALPHA)` 가 무시된다.
- [ ] **다른 프로세스의 OpenGL 자식 창이 안 보임.** 시험 프로그램에서만 봤고 원인은 보지 않았다 (시험 프로그램 문제일 수도 있다).
- [ ] 개발 런타임의 FL Studio(`daw` prefix)가 체험판 안내를 띄움. 원래 등록해 둔 상태였는지 확인.

## Rust 로 옮길 것 (판단은 Rust, C 는 입력 수집과 호출만)

권하는 순서대로.

- [ ] `display.c`: 작업 영역 표, 패널 위치 추정
- [ ] `wpnapps/toast_notification.c`: 알림 XML 파싱 (PE 쪽이라 파싱을 `wpnapps-rs` 로 넘기는 구조 변경 필요)
- [ ] `wayland_surface.c`: 트레이 메뉴 배치 (오버레이 배치는 이미 Rust)
- [ ] `window.c` `wayland_learn_work_area`: 크기 비교와 이동량 계산
- [ ] `wayland_systray.c`: 클릭을 창 메시지로 바꾸는 규칙
- [ ] `hwnd_frames.c`: 빈 픽셀·알파 검사, 크기 올림, C 와 Rust 에 나뉜 producer 상태
- [ ] `wayland_pointer.c`: 커서 가두기, 메뉴 피하기, 바깥 클릭 닫기 판정

`win32u`, `server`, `ntdll`, `gdiplus`, `wintrust`, UI Automation, COM 인터페이스, 웹뷰 `glue.c` 는 C 로 둔다.

## 중복 정리

- [ ] C·Rust 양쪽의 좌표 변환과 "최대화 창은 작업 영역과 교차" 규칙
- [ ] C·Rust 상수(`ROLE_*`, `STATE_*`, `ACTION_*`, `RING_SIZE`, `MAX_*`)를 컴파일러가 검사하지 않음
- [ ] 아이콘 픽셀 변환: 트레이 `pixels_from_icon` 과 `wayland_shm_buffer_from_color_bitmaps`
- [ ] `make_layer` 와 `make_overlay_layer` 의 출력 고르는 루프
- [ ] DPI 모드를 바꿔 모니터 정보를 읽는 코드 (`window.c` 3곳, `wayland_surface.c` 1곳)
- [ ] `win32u/vulkan.c` 의 같은 `OUT_OF_DATE` 조건 3곳
- [ ] 웹뷰: `wv-install-runtime.sh` 와 `gen-webview-reg.py`, `wv-runtime` 과 `wv-webext` 의 `parse_headers` (웹뷰 Rust 는 일부만 검토했음)

## 입력

- [ ] **한 줄 입력칸 한글이 됐다 안 됐다 함.** Wine 메모장 찾기(Ctrl+F), 웹뷰 prompt 대화 상자. 여러 줄 입력칸은 정상. `user32` `edit.c` 또는 `winewayland` text-input 쪽으로 추정.

## 웹뷰

자세한 내용은 `.cache/handoff/webview-webkit.md`.

- [ ] 웹 알림 표시 (권한은 되지만 `show-notification` 미처리)
- [ ] 다운로드 진행·완료 표시
- [ ] `ContextMenuRequested` (지금은 기본 메뉴만)
- [ ] 앱 종료 뒤 `wm-webview-host` 가 남은 사례: 재현 조건과 앱 감시가 그때 동작하는지 확인
- 범위 밖: 위치(GeoClue 없음), 카메라·마이크(WPE 캡처 미빌드)

## 앱 호환성

- [ ] Google Drive: Dokan 가상 드라이브 → 리눅스 FUSE 로 옮기는 계층 (큰 작업)
- [ ] CurseForge 설치기: `nsis7z` 플러그인이 압축을 풀었다고 하지만 파일이 안 생김
- [ ] EA 앱 설치기: MSI 서비스 등록에서 1923 (원인 미확인)
- [ ] 스토브: Qt 플러그인 로드 중 로더 잠금 60초 이상

## 마이크로소프트 스토어 앱 (브랜치 `msstore`)

목표: Windows 11 기본 앱(메모장, 계산기) → 최종적으로 Apple Music. 세 앱 모두 OS 의 `Windows.UI.Xaml` 에 기대므로 화면이 가장 큰 벽이다.
기본 앱은 Windows 라이선스에 묶여 있어 저장소에 넣지 않는다 (사용자 소유 파일로만 시험).

설치기는 `appx/` (`wm-appx`): 번들 고르기, 풀기, full name·게시자 ID, `.reg` 등록·삭제. 개발 셸에서 `wm-appx-install`.
패키지 파일은 `store/` (gitignore).

계산기 11.2607 = .NET Native(C#) UWP + WinUI 2.8. 의존: VCLibs.140.00, VCLibs.140.00.UWPDesktop, UI.Xaml.2.8,
NET.Native.Framework.2.2, NET.Native.Runtime.2.2. 0017 로 .NET Native 런타임 초기화를 지나 `Windows.UI.Xaml.Application`
활성화까지 간다. 지금 막히는 곳: `Windows.ApplicationModel.Resources.Core.ResourceContext`(MRT) 없음 → 앱이 fail-fast(`c0000602`),
`Windows.UI.Xaml.Application` 없음.

방향(2026-12-16): designgears/wine-uwp(LGPL-2.1)를 따로 빌드해 계산기 동작을 확인했다(Xvfb, X11).
이것을 기준으로 필요한 부분을 winemiku(Wayland)로 옮긴다. Microsoft DLL 은 Windows 11 평가판 ISO 에서 로컬 추출만 한다.

- [ ] wine-uwp 이식 순서 정하기: 552 파일을 영역별로 나눠 우리 0017·0018·`wm-appx` 와 겹치는 것부터 정리
- [ ] wine-uwp 를 Wayland 드라이버로 돌려 보기 (지금은 x11 강제): 어디서 막히는지가 이식의 핵심 과제
- [ ] 0단계 남은 것: 메모장·Apple Music 패키지 확인
- [ ] 1단계 남은 것: 실행 별칭(`ExecutionAliases`), 시작 메뉴 항목(wiku 연결), `ms-resource:` 표시 이름(resources.pri)
실행기 `wm-appx run`(개발 셸 `wm-appx-run`)이 패키지 그래프를 계산해 넘기고, 0018 의 `kernelbase` 가 `GetCurrentPackage*` 에 답한다.

- [ ] 2단계 남은 정체성: `Package.Current`, `ApplicationData.Current`, `ms-appx:///`,
      combase 가 `ActivatableClasses\Package\<FullName>` 에서 패키지 안 클래스 찾기, 다른 프로세스의 패키지(`GetPackageFullName(다른 프로세스)`)
- [ ] 2단계 MRT: `Windows.ApplicationModel.Resources.Core.ResourceContext`·`ResourceManager` (resources.pri 읽기)
- [ ] 3단계 XAML 시험: 사용자 Windows 의 `Windows.UI.Xaml.dll` 등을 native 로 두고 계산기가 어디서 막히는지 기록 → composition 구현 계획
- [ ] 4단계 UWP 활성화: `CoreApplication.Run`, `CoreWindow`, `CoreDispatcher` (계산기·Apple Music)
- [ ] 5단계 Apple Music: `MediaPlayer`·Media Foundation, FairPlay, 로그인, SMTC → MPRIS

## 화면 없이 시험하는 법

- headless sway: `WLR_BACKENDS=headless WLR_LIBINPUT_NO_DEVICES=1 WLR_RENDERER=gles2`, 캡처는 `grim`.
- 최대화처럼 sway 에 없는 동작은 그 sway 안에 niri 를 띄운다 (`WAYLAND_DISPLAY=<sway> niri -c <설정>`).
- 포인터는 `zwlr_virtual_pointer_v1` 도우미, 트레이는 `dbus-run-session` 안에서.
- 수정 전후 `winewayland.so` 를 같은 시나리오로 돌려 `WAYLAND_DEBUG=1` 기록과 캡처를 비교한다. 위치·표시 문제는 요청 기록만 보지 말고 캡처로 확인한다.
