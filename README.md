# winemiku

nixpkgs의 wine-staging(`wineWow64Packages.stagingFull`)에 패치를 얹은 Wine. 카카오톡·LINE 같은 한국 앱을 Wayland에서 쓰기 위한 것이다.

- Wayland 전용, 한국어 로캘·폰트, DXVK, 트레이 아이콘(SNI)·데스크톱 알림
- WebView2 앱용 [가짜 런타임](#webview2-실험) (WPE WebKit, 실험, 기본 꺼짐)
- 마이크로소프트 스토어 앱(MSIX/UWP) 기반: [wine-uwp](https://github.com/designgears/wine-uwp)의 Wine 소스 변경을 가져다 씀 ([출처와 라이선스](#라이선스), 실험)
- 패치 내용은 [PATCHES.md](PATCHES.md), Rust 모듈 규약·이식 현황은 [rust/README.md](rust/README.md) · [rust/PATCHES.md](rust/PATCHES.md)

**Nix 전용이고, 단독으로 배포하지 않는다.** [wiku](https://github.com/uskdk1/wiku)(여러 Wine 변형과 prefix 관리)의 변형 `miku`로 쓴다.
이 저장소는 패치와 prefix 설정, 그리고 그것을 개발하는 환경이다.

## 사용

home-manager에 변형으로 등록하고 `wiku` 명령으로 실행한다. 자세한 것은 wiku README.

```nix
# flake inputs: wiku.url = "github:uskdk1/wiku";  winemiku.url = "github:uskdk1/winemiku";
imports = [ inputs.wiku.homeManagerModules.default ];

programs.wiku = {
  enable = true;
  wines.miku = inputs.winemiku.packages.x86_64-linux.default;
  prefixes.kakao.wine = "miku";
  prefixes.line.wine = "miku";
};
```

```bash
wiku kakao KakaoTalk_Setup.exe    # 설치 (끝나면 앱 메뉴에 "카카오톡 (kakao)")
wiku kakao --reset                # prefix 초기화
wiku kakao --kill                 # 이 prefix 의 Wine 프로세스 종료
```

- prefix는 `~/.local/share/wiku/<이름>`.
- Wine 로그는 실행마다 `~/.local/state/wiku/logs/<이름>/`에 남는다 (`WIKU_LOG=1`, 최근 10개).
- 앱이 멈추면 끄기 전에 `scripts/wm-freeze-dump kakao`: 스레드 상태·CPU, 메모리 맵, 최근 로그, (sudo로) gdb 전체 스레드 스택을
  `~/.cache/winemiku-freeze/<시각>-kakao/`에 모은다. 앱은 잠깐 멈췄다 그대로 계속 돈다.
  winedbg로 붙지 말 것: 카톡처럼 디버거 부착을 막은 앱은 크래시 처리기가 프로세스를 끈다.
- Wayland·DXVK·로캘은 wiku 토글이라 prefix마다 바꿀 수 있다 (기본값: `flake.nix`의 `defaults`).
- `winemiku-unpatched`는 nixpkgs 캐시의 Wine을 그대로 쓴다. 빌드 없이 바로 받지만 Wine 패치가 빠진다 (DXVK·폰트·레지스트리는 같다).

### WebView2 (실험)

Wine에서는 Edge WebView2(Chromium) 런타임이 GPU·창 문제로 제대로 그려지지 않는다. 그래서 그 런타임을 돌리는 대신
WebView2 API를 리눅스의 WPE WebKit으로 옮기는 가짜 런타임(`webview/`)을 둔다. 앱과 `WebView2Loader.dll`은 그대로이고,
64·32비트 앱 모두 쓸 수 있다. 아직 `master`에는 없으니 `winemiku.url = "github:uskdk1/winemiku/rustwaylanddrv";`로 받는다.

기본은 꺼짐이고 prefix마다 켠다:

```nix
programs.wiku.prefixes.<이름>.features.webview = true;
```

```bash
wiku set <이름> --feature webview=on     # 끄기: webview=off
```

- 켜면 그 prefix의 레지스트리에 진짜 Edge WebView2 런타임과 같은 자리로 등록한다. 설치 프로그램은 "런타임 있음"으로 본다.
- **진짜 Edge WebView2를 깔아 둔 prefix는 켤 때 그 등록이 덮어써진다.** 끈 뒤에 진짜 런타임을 다시 설치해야 한다.
- 되는 것: 화면·입력·한글 IME, 쿠키 저장, 새 창, 요청 가로채기, 가상 호스트, 호스트 객체, UserAgent, 클립보드,
  JS 대화 상자, 파일 선택, 다운로드, 오른쪽 클릭 메뉴, 단축키, 권한 요청, 프로세스 종료 이벤트.
- 안 되는 것: GPU 그리기, HiDPI(배율 1.0 고정), 웹 알림 표시, 다운로드 진행 화면, 인쇄·PDF·캡처, DevTools, 위치·카메라.

### 바이너리 캐시

패치된 Wine 모듈과 DXVK는 `https://winemiku.cachix.org`에 있다. 캐시를 쓰지 못하면 직접 빌드한다 (모듈 약 4분 + DXVK 약 10분).
WebView2 기능이 쓰는 WPE WebKit도 여기 올린다. 직접 빌드하면 몇 시간이 걸린다.
Wine 본체는 cache.nixos.org에서 받는다.

home-manager에서 input으로 받을 때는 이 flake의 `nixConfig`가 쓰이지 않으니 시스템 설정에 넣고 `sudo nixos-rebuild switch`:

```nix
nix.settings = {
  substituters = [ "https://winemiku.cachix.org" ];
  trusted-public-keys = [ "winemiku.cachix.org-1:BbEx+MwxsPdW3eekGCtxLQZlyemmnOXwvpgCijKVfxk=" ];
};
```

NixOS가 아니면 `/etc/nix/nix.conf`에 같은 내용을(`extra-substituters`, `extra-trusted-public-keys`) 넣거나 root로 `cachix use winemiku`.
넣지 않으면 `warning: ignoring untrusted substituter` 경고와 함께 직접 빌드한다.

캐시는 CI가 올린다 (`.github/workflows/build.yml`, wiku의 재사용 워크플로). 손으로: `nix build .#winemiku --print-out-paths | cachix push winemiku`.

### 패키지

| 패키지 | 내용 |
|---|---|
| `winemiku` (기본) | 변형 `miku`: 실행기(wiku) + 캐시의 Wine + 패치된 모듈 + 패치된 DXVK + 폰트·레지스트리 |
| `winemiku-unpatched` | 변형 `miku-unpatched`: 캐시의 Wine(패치 없음) + 같은 DXVK·폰트·레지스트리 |
| `wine-miku-modules` | 패치가 건드리는 모듈만 빌드한 결과 (dll·so·wineserver) |
| `winemiku-rust-libs` | `rust/crates/*-rs` 정적 라이브러리 (`lib*_rs.a`, Wine 모듈에 링크) |
| `wine-miku` | 패치된 Wine 전체 (약 1시간, 확인용) |
| `winemiku-reg`, `winemiku-fonts`, `winemiku-cjk-fonts` | prefix 레지스트리와 폰트 ([PATCHES.md](PATCHES.md#prefix-레지스트리폰트)) |
| `wm-webview-runtime` | 가짜 WebView2 런타임 (64·32비트 DLL과 리눅스 호스트) |
| `winemiku-webview-reg` | 그 런타임을 등록·해제하는 `.reg` (wiku 기능 `webview`) |
| `wpewebkit` | 런타임이 쓰는 WPE WebKit (CI: `.github/workflows/wpewebkit.yml`) |

## 개발

시스템에 Wine을 설치하지 않는다. 모든 것이 이 폴더와 `/nix/store` 안에만 있다.

```bash
nix develop          # 빌드 의존성 + Rust 툴체인 + 패치된 Wine(캐시) + 아래 명령
nix develop .#rust   # 경량 셸 (patches/ 수정 시 wine-miku-modules 재빌드 없이 즉시 진입)
wm-prepare           # src/ 에 같은 버전 소스 풀기, 패치 적용, configure (최초 1회)
# src/wine-*/dlls/<dll>/ 또는 rust/crates/<모듈>-rs/ 수정
wm-rust-test         # Rust 워크스페이스 단위 테스트
wm-rust-build [이름] # Rust 정적 라이브러리(lib*_rs.a) 빌드
wm-build <dll>       # 대응하는 rust/crates/<모듈>-rs 자동 빌드 후 모듈 빌드·override/ 복사
wm-run app.exe       # 실행 (prefix 는 ./prefix)
wm-patch <이름>      # 수정사항을 patches/NNNN-<이름>.patch 로 저장
wm-clean [app.exe]   # prefix 초기화 (+ 바로 실행)
wm-kill [--all]      # Wine 프로세스 종료 (트레이에 숨은 앱 포함)
wm-reset             # override/ runtime/ 삭제 (patches/ 만 들어간 상태로)
wm-prefix            # 템플릿 버리고 prefix 처음부터 재생성
```

### 실행 방식

`wm-run`은 두 단계다. **prefix는 wiku가, 실행은 직접.**

1. `wiku miku --env`: prefix 생성·갱신(레지스트리·폰트·DXVK), `override/` 반영을 하고 실행 환경(`WINEPREFIX`, 로캘, Wayland, 변형 env)을 출력한다.
   그래서 개발 prefix는 배포판과 같다.
2. 그 환경으로 `runtime/bin/wine`을 바로 띄운다. 앱 메뉴 갱신 같은 wiku의 부가 동작은 없다.

`runtime/`은 배포용 runtime(vanilla wine + `wine-miku-modules`)의 심볼릭 링크 복제본이고, 그 위에 `override/`(`wm-build` 결과)를 덮어쓴다.
`override/`가 비어 있어도 `patches/`가 다 들어간 Wine으로 돈다. Wine은 설치 디렉터리를 `WINEDLLPATH`보다 먼저 찾기 때문에 이렇게 한다.

`scripts/dev.sh`가 배포용 설정에서 wine만 `runtime/`으로, prefix는 `./prefix`, `override/` 반영을 켠 설정을 `.cache/wiku-dev.json`에,
그 설정으로 wiku를 부르는 실행기를 `.cache/wiku-dev`에 만든다. `nix develop` 밖에서도 돌아서 개발 prefix의 앱 메뉴 바로가기가 이걸 부른다.

```bash
wm-run prefix/drive_c/users/$USER/Desktop/카카오톡.lnk    # 설치한 앱 (.lnk 또는 .exe, "C:\\..." 경로도 됨)
.cache/wiku-dev miku app.exe                              # 배포판과 똑같이 wiku 로 실행 (앱 메뉴도 만든다)
.cache/wiku-dev miku --menus                              # 개발 prefix 의 앱 메뉴 다시 만들기
WIKU_LANG=ja_JP.UTF-8 wm-run app.exe                      # 이번만 로캘 바꾸기
WINEDEBUG=+loaddll wm-run app.exe                         # 어떤 DLL 이 로딩되는지
```

- prefix 초기화는 템플릿(`.cache/templates/<key>`)에서 reflink로 복사해서 거의 즉시다. Wine이나 설정이 바뀌면 템플릿도 자동으로 다시 만든다.
  `rm -rf prefix/drive_c` 해도 다음 실행 때 새로 만든다.
- 앱 메뉴는 `~/.local/share/applications/wiku/miku/`(이름 `카카오톡 (miku)`). wiku로 실행할 때만 갱신된다.
- 배포용 runtime과 wiku 패키지는 `.gcroots/`로 GC에서 보호된다.
- 터미널로 파이프한 출력(`wm-run reg query ... | less`)은 CP949라 깨진다. `| iconv -f CP949`.

### 패치 작업

- 새로 추가한 소스 파일은 `wm-patch` 전에 `git -C src/wine-* add <파일>`.
- 패치를 바꾼 뒤 `nix build .#winemiku`로 확인 (약 4분). 모듈 목록: `nix eval .#wine-miku-modules.buildPhase`.
  헤더(`include/`)나 여러 모듈이 같이 쓰는 코드를 고쳤으면 모듈만 덮어써서는 안 맞을 수 있다. `nix build .#wine-miku`(전체)로 확인할 것.
- `scripts/gen-prefix-reg.py`·`gen-fonts.py`를 고쳤으면 `nix develop`을 다시 한다. 다음 실행 때 prefix에 자동으로 다시 적용된다.
- DXVK: `src/dxvk-<버전>/`에 소스를 풀고 git 기준점을 만든 뒤 고치고 `git diff > patches/dxvk/NNNN-<이름>.patch`.
- wiku를 고쳤으면: 로컬에서 바로 `nix develop --override-input wiku path:/경로/wiku`, 푸시 후 `nix flake update wiku`.
- `rust/`의 크레이트(`wpnapps-rs`, `winewayland-rs` 등)는 `lib*_rs.a` 정적 라이브러리로 빌드되어 Wine 모듈(`.so`)에 링크된다 (`libdbus` 동적 의존성 없음). 새 크레이트나 의존성을 바꾼 뒤에는 `rust/Cargo.lock`도 함께 커밋한다.
- 소스를 처음부터: `rm -rf src && wm-prepare`.

### WebView2 번역 계층 (`webview/`)

별도 cargo 워크스페이스다. 64비트 DLL과 리눅스 쪽은 `.#webview`, 32비트 DLL은 `.#webview32` 셸에서 빌드한다.

```bash
nix develop .#webview   -c bash -c 'cd webview && cargo build -p wv-runtime -p wv-sample --target $WV_TARGET'
nix develop .#webview   -c bash -c 'cd webview && cargo build -p wv-host -p wv-webext'
nix develop .#webview32 -c bash -c 'cd webview && cargo build -p wv-runtime -p wv-sample --target $WV_TARGET'
```

| 크레이트 | 역할 |
|---|---|
| `wv-runtime` | 앱 안에 올라가는 `EmbeddedBrowserWebView.dll` |
| `wv-host` | WPE WebKit을 돌리는 리눅스 프로세스 `wm-webview-host` |
| `wv-proto` | 둘 사이 통신 규약 (AF_UNIX, 화면은 `/dev/shm` 픽셀) |
| `wv-idl`, `wv-com` | WebView2 IDL에서 COM 인터페이스 생성 |
| `wv-webext` | WebKit 웹 프로세스 확장 (Client Hints, 요청 가로채기, UserAgent) |
| `wv-stub` | 자리만 채우는 `msedgewebview2.exe` |
| `wv-sample` | 시험 앱 |

`webview/scripts/wv-install-runtime.sh <wine> [호스트]`는 빌드한 런타임을 `WINEPREFIX`에 설치한다 (개발·시험용).

## 라이선스

Wine은 LGPL-2.1-or-later. 바이너리(Cachix 포함)를 배포하므로 수정 소스인 `patches/`와 `rust/`를 함께 공개한다.

### wine-uwp 에서 가져온 코드

`patches/uwp/`는 [designgears/wine-uwp](https://github.com/designgears/wine-uwp)(커밋 `1d9cf42`, Wine 11.22 기준)의
`wine/` 소스 변경을 Wine 11.23 + staging 위로 옮겨 모듈별로 나눈 것이다. DirectComposition(`dcomp`), 합성 스왑체인(`dxgi`),
앱모델 호스트(`wineuwp`)와 여러 WinRT 모듈이 여기서 왔다. 옮기면서 바꾼 것(staging 과 겹치는 곳은 staging 판, 서버 요청 순서 등)은
[PATCHES.md](PATCHES.md) 맨 위에 적었다. `0019`는 wine-uwp 의 `wineuwp` 를 고친 우리 패치다.

- wine-uwp 는 Wine 과 같은 **LGPL-2.1-or-later** 다. 각 파일의 저작권 표시는 그대로 두었다.
- wine-uwp 가 기존 Wine 파일 두 개(`server/alpc.c`, `include/windows.security.authorization.appcapabilityaccess.idl`)에서
  원래 작성자의 저작권 줄과 보증 부인 문구를 바꿔 놓은 것은 되살렸다 (원래 줄 + `wine-uwp contributors` 줄).
- wine-uwp 안에는 MIT 라이선스 코드 일부가 들어 있다. 각 파일 머리말에 원래 저작권 표시가 있다.
  - `dlls/windows.devices.enumeration`: 오디오 장치 정보 부분, Copyright (c) 2026 yell0wsuit (MIT 전문 포함)
  - `dlls/winexboxauth`: 장치 인증 부분, [xal-rs](https://github.com/OpenXbox/xal-rs) 에서 옮김, Copyright (c) 2023 Team OpenXbox
    (파일에는 이름만 있어 MIT 전문을 [LICENSES/xal-rs-MIT.txt](LICENSES/xal-rs-MIT.txt) 에 둔다)
- **Microsoft 파일은 이 저장소와 배포물에 없다.** wine-uwp 가 쓰는 Windows 구성 요소(XAML, CoreMessaging 등)와 스토어 앱 패키지는
  각 사용자가 자기 컴퓨터에서 Microsoft 의 조건에 따라 받거나 추출한다. 그런 파일(`.msix`·`.appx`, Windows DLL, 시험 prefix)은
  커밋·업로드하지 않는다 (`store/`, `prefix/` 는 `.gitignore`).
