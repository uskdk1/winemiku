{
  # 단독으로 배포하지 않는다: wiku 의 변형(programs.wiku.wines)으로 쓰고, 이 저장소에서는 개발만 한다
  description = "winemiku - 커스텀 패치를 얹은 Wine (Wayland, 한국어, DXVK). wiku 변형";

  # 빌드된 패치 모듈·DXVK 를 받는 바이너리 캐시 (없으면 직접 빌드: 모듈 약 4분 + DXVK 약 10분)
  nixConfig = {
    extra-substituters = [ "https://winemiku.cachix.org" ];
    extra-trusted-public-keys = [ "winemiku.cachix.org-1:BbEx+MwxsPdW3eekGCtxLQZlyemmnOXwvpgCijKVfxk=" ];
  };

  inputs = {
    nixpkgs.url = "github:NixOS/nixpkgs/nixos-unstable";
    # 웹뷰(WPE WebKit, 웹뷰 런타임·개발 셸)만 쓰는 nixpkgs. 위 nixpkgs 를 올려도 WebKit(몇 시간 빌드)을
    # 다시 빌드하지 않게 고정해 둔다. WebKit 을 올릴 때만 이 rev 를 바꾼다 (CI 가 한 번 빌드해 cachix 에 올림)
    nixpkgs-webview.url = "github:NixOS/nixpkgs/f4a03c008967841f2a0b3cb7c436fc6fc31671f6";
    # Wine 변형·prefix 관리 틀 (모듈만 빌드, runtime, DXVK, prefix, wiku 명령).
    wiku = {
      url = "github:uskdk1/wiku";
      inputs.nixpkgs.follows = "nixpkgs";
    };
  };

  outputs = { self, nixpkgs, nixpkgs-webview, wiku }:
    let
      system = "x86_64-linux";
      pkgs = nixpkgs.legacyPackages.${system};
      # 웹뷰 쪽 (nixpkgs-webview 설명 참고)
      pkgsWebview = nixpkgs-webview.legacyPackages.${system};
      lib = nixpkgs.lib;

      # 바탕 wine: nixpkgs 캐시에 있는 빌드된 wine-staging (컴파일 없음)
      wine-vanilla = pkgs.wineWow64Packages.stagingFull;

      # 한글 폰트 (static 버전: Wine 은 가변 폰트 처리가 불완전)
      cjkFonts = "${pkgs.noto-fonts-cjk-sans-static}/share/fonts/opentype/noto-cjk";
      # prefix 에 넣는 CJK 폰트는 Regular·Bold 두 개만 (FontLink 의 고정폭 글꼴 등)
      winemiku-cjk-fonts = pkgs.runCommand "winemiku-cjk-fonts" { } ''
        mkdir -p $out
        ln -s ${cjkFonts}/NotoSansCJK-Regular.ttc ${cjkFonts}/NotoSansCJK-Bold.ttc $out/
      '';

      # Arimo (Arial 대체, Google Fonts. 가변 폰트 -> gen-fonts.py 가 고정 굵기로)
      arimo = pkgs.fetchurl {
        name = "Arimo-wght.ttf";
        url = "https://raw.githubusercontent.com/google/fonts/5bb28733cec313b63fbd415b574b5ae35c8aa8b8/ofl/arimo/Arimo%5Bwght%5D.ttf";
        hash = "sha256-5DiYsUPsgmrIy0A0gWRYpwR/vgg2VY3iofjGIjrj4Mo=";
      };

      # prefix 에 넣을 고정 굵기 폰트: Segoe UI = Noto Sans, Malgun Gothic = Noto Sans CJK KR,
      # DejaVu Sans(Tahoma 대체), Arimo(Arial 대체), Noto Emoji = Segoe UI Emoji. scripts/gen-fonts.py 설명 참고
      winemiku-fonts = pkgs.runCommand "winemiku-fonts"
        { nativeBuildInputs = [ (pkgs.python3.withPackages (p: [ p.fonttools ])) ]; } ''
        python3 -I ${./scripts/gen-fonts.py} ${pkgs.noto-fonts}/share/fonts/noto/NotoSans.ttf \
          ${cjkFonts}/NotoSansCJK-Regular.ttc ${cjkFonts}/NotoSansCJK-Bold.ttc \
          ${pkgs.dejavu_fonts}/share/fonts/truetype/DejaVuSans.ttf \
          ${pkgs.dejavu_fonts}/share/fonts/truetype/DejaVuSans-Bold.ttf \
          ${arimo} ${pkgs.noto-fonts-monochrome-emoji}/share/fonts/noto/NotoEmoji.ttf $out
      '';

      # prefix 레지스트리 (폰트 등록·대체·FontLink, 트레이 창 끄기). scripts/gen-prefix-reg.py
      # (Wayland 드라이버, DXVK override 는 wiku 토글이, winemenubuilder 끄기·앱 메뉴는 wiku 가 한다)
      winemiku-reg = pkgs.runCommand "winemiku-reg" { nativeBuildInputs = [ pkgs.python3 ]; } ''
        mkdir -p $out
        python3 -I ${./scripts/gen-prefix-reg.py} $out/prefix.reg
      '';

      # 가짜 WebView2 런타임 등록 켜기(on.reg)·되돌리기(off.reg). wiku 기능 webview 로 prefix 마다. scripts/gen-webview-reg.py
      winemiku-webview-reg = pkgs.runCommand "winemiku-webview-reg" { nativeBuildInputs = [ pkgs.python3 ]; } ''
        python3 -I ${./scripts/gen-webview-reg.py} $out ${wm-webview-runtime.dir} ${wm-webview-runtime.version}
      '';

      # 드라이버/모듈별 Rust staticlib (rust/crates/*-rs -> $out/lib/lib*_rs.a)
      # 어떤 Wine 드라이버든 rust/crates/<모듈>-rs 를 추가하면 자동으로 빌드되어 WINEMIKU_RUST_LIBDIR 에 깔린다.
      winemiku-rust-libs = pkgs.rustPlatform.buildRustPackage {
        pname = "winemiku-rust-libs";
        version = "0.1.0";
        src = lib.cleanSourceWith {
          src = ./rust;
          filter = path: type:
            let rel = lib.removePrefix (toString ./rust + "/") (toString path);
            in rel != "target" && !(lib.hasPrefix "target/" rel);
        };
        cargoLock.lockFile = ./rust/Cargo.lock;
        cargoBuildFlags = [ "--workspace" ];
        installPhase = ''
          runHook preInstall
          mkdir -p $out/lib
          found=0
          for f in target/*/release/lib*_rs.a target/release/lib*_rs.a; do
            [ -f "$f" ] || continue
            install -Dm644 "$f" "$out/lib/$(basename "$f")"
            found=1
          done
          [ "$found" = 1 ] || { echo "lib*_rs.a 산출물을 찾지 못함" >&2; exit 1; }
          runHook postInstall
        '';
      };

      # MSIX/AppX 설치 도구 (appx/, 호스트에서 돈다). 스토어 앱 지원 1단계.
      # rust/ 와 따로 빌드한다: rust/ 가 바뀌면 Wine 모듈이 다시 빌드되기 때문
      wm-appx = pkgs.rustPlatform.buildRustPackage {
        pname = "wm-appx";
        version = "0.1.0";
        src = lib.cleanSourceWith {
          src = ./appx;
          filter = path: type:
            let rel = lib.removePrefix (toString ./appx + "/") (toString path);
            in rel != "target" && !(lib.hasPrefix "target/" rel);
        };
        cargoLock.lockFile = ./appx/Cargo.lock;
      };

      # 두 변형의 공통 설정
      common = {
        inherit pkgs;
        base = wine-vanilla;
        prefix = {
          reg = "${winemiku-reg}/prefix.reg";
          fonts = [ winemiku-fonts winemiku-cjk-fonts ];
        };
        # 내장 Tahoma/Arial 빼기: Wine 이 만든 대체품이라 작은 글씨가 깨진다. prefix.reg 의
        # Replacements 로 DejaVu Sans / Arimo 에 연결하는데, 같은 이름의 폰트가 있으면 무시된다
        runtimeHook = "rm -f $out/share/wine/fonts/{tahoma,tahomabd,arial}.ttf";
        # patches/0002: prefix 에 넣은 DXVK DLL 도 "서명된" 것으로 본다 (LINE 설치기)
        # WIKU_LOG: 실사용 중 멈춤·크래시가 어디서 날지 모르므로 Wine 로그를 늘 남긴다
        #   (~/.local/state/wiku/logs/<prefix>/, 멈췄을 때는 scripts/wm-freeze-dump 가 함께 모은다)
        env = { dxvk, ... }: {
          WINEMIKU_SIGNED_DLL_DIRS = "${dxvk.x64}:${dxvk.x32}";
          WIKU_LOG = "1";
        };
        defaults = { locale = "ko_KR.UTF-8"; wayland = true; dxvk = true; };
      } // lib.optionalAttrs (lib.functionArgs wiku.lib.mkWine ? features) {
        # prefix 마다 켜는 기능 (wiku: programs.wiku.prefixes.<이름>.features.webview = true, 또는
        # wiku set <이름> --feature webview=on). 기본은 꺼짐: 켠 prefix 에만 가짜 WebView2 런타임을 등록한다
        features.webview = {
          description = "가짜 WebView2 런타임 (WebView2 API → WPE WebKit, webview/)";
          default = false;
          on.reg = "${winemiku-webview-reg}/on.reg";
          off.reg = "${winemiku-webview-reg}/off.reg";
        };
      };

      # 캐시의 vanilla wine + 패치된 모듈만 (Wine 전체를 다시 빌드하지 않는다)
      # + patches/dxvk/*.patch 를 얹은 DXVK
      # 패치 순서: patches/uwp (wine-uwp, 스토어 앱) → patches/00NN (winemiku). 둘 다 nixpkgs 의 staging 위에 얹는다.
      # 패치에는 생성 파일(configure, server_protocol.h, request_*.h)이 없어서 패치 뒤에 다시 만든다
      # (wine-uwp 가 모듈을 새로 더하고 서버 요청을 늘린다). 만드는 법은 scripts/wm-uwp-patches.sh
      winemiku = wiku.lib.mkWine (common // {
        name = "miku";
        patches = wiku.lib.patchesIn ./patches/uwp ++ wiku.lib.patchesIn ./patches;
        dxvkPatches = wiku.lib.patchesIn ./patches/dxvk;
      } // lib.optionalAttrs (lib.functionArgs wiku.lib.mkWine ? moduleAttrs) {
        moduleAttrs = o: {
          buildInputs = (o.buildInputs or [ ]) ++ [ winemiku-rust-libs ];
          WINEMIKU_RUST_LIBDIR = "${winemiku-rust-libs}/lib";
          postPatch = (o.postPatch or "") + ''
            autoreconf -f
            perl tools/make_requests
          '';
        };
      });
      # 패치 없이 캐시의 wine 으로 (빌드 없이 바로 받음. UAC/바로가기 등 Wine 패치 빠짐, DXVK 는 같은 것)
      winemiku-unpatched = wiku.lib.mkWine (common // {
        name = "miku-unpatched";
        inherit (winemiku) dxvk;
      });

      wpewebkit = pkgsWebview.callPackage ./webview/nix/wpewebkit.nix { };
      # 가짜 WebView2 런타임 (WebView2 API → WPE WebKit). wiku 기능 webview 가 진짜 Edge WebView2 런타임 자리에 등록한다
      wm-webview-runtime = pkgsWebview.callPackage ./webview/nix/runtime.nix { inherit wpewebkit; };

      webviewShell =
        cross: arch: extra: extraRustflags:
        let
          T = lib.toUpper arch;
        in
        pkgsWebview.mkShell {
          nativeBuildInputs = [
            pkgsWebview.git
            cross.buildPackages.rustc
            cross.buildPackages.gcc
            pkgsWebview.cargo
            pkgsWebview.clippy
            pkgsWebview.rustfmt
            pkgsWebview.rust-analyzer
            pkgsWebview.pkg-config
          ]
          ++ extra;
          # mingw pthread 는 Windows 대상 링크에만 (buildInputs 에 두면 리눅스 링크에 섞인다)
          "CARGO_TARGET_${T}_PC_WINDOWS_GNU_LINKER" = "${arch}-w64-mingw32-gcc";
          "CARGO_TARGET_${T}_PC_WINDOWS_GNU_RUSTFLAGS" = "-L native=${cross.windows.pthreads}/lib ${extraRustflags}";
          WV_TARGET = "${arch}-pc-windows-gnu";
          # wv-host 가 https 용 TLS 모듈 경로를 실행 파일에 넣는다
          WM_GIO_MODULES = "${pkgsWebview.glib-networking}/lib/gio/modules";
          shellHook = ''
            source ${./scripts/dev.sh}
          '';
        };
    in
    {
      packages.${system} = {
        default = winemiku;
        inherit winemiku winemiku-unpatched wine-vanilla winemiku-fonts winemiku-cjk-fonts winemiku-reg winemiku-webview-reg winemiku-rust-libs;
        # 패치된 Wine 전체 (약 1시간, 확인용. 배포에는 안 씀)
        wine-miku = winemiku.wine-full;
        # 패치가 건드리는 모듈만 빌드한 결과 (dll·so·wineserver)
        wine-miku-modules = winemiku.modules;
        # WebView2 → WebKit 번역 계층(webview/)이 쓰는 WPE WebKit
        inherit wpewebkit wm-webview-runtime;
        # MSIX/AppX 설치 도구 (appx/)
        inherit wm-appx;
      };

      # 개발 셸: wine 빌드 의존성 전부 + Rust 툴체인 + 실행용 vanilla wine + 헬퍼 함수
      devShells.${system} = {
        default = winemiku.wine-full.overrideAttrs (o: {
          nativeBuildInputs = (o.nativeBuildInputs or [ ]) ++ [
            pkgs.git
            pkgs.rustc
            pkgs.cargo
            pkgs.clippy
            pkgs.rustfmt
            pkgs.rust-analyzer
            pkgs.pkg-config
          ];
          # runtime/ 의 바탕: vanilla wine + 패치된 모듈 (캐시에서 받음). 그 위에 override/ (wm-build)
          WM_WIKU_RUNTIME = winemiku.runtime;
          # prefix 준비·실행 환경은 wiku 가 개발용 설정(runtime/, override/, ./prefix)으로 맞추고 (--env),
          # wm-run 은 runtime/bin/wine 을 직접 실행한다
          WM_WIKU = winemiku;
          WM_WIKU_CONFIG = winemiku.config;
          WM_WIKU_PATH = winemiku.path;
          shellHook = ''
            source ${./scripts/dev.sh}
          '';
        });

        # WebView2 → WebKit 번역 계층 개발 셸 (webview/):
        # Windows PE DLL 과 리눅스 쪽을 같은 cargo 로 빌드한다. 32비트 앱(교보 등)용 DLL 은 webview32 에서
        # (mingw rustc 는 대상 하나의 std 만 가지므로 셸을 나눈다)
        webview = webviewShell pkgsWebview.pkgsCross.mingwW64 "x86_64" [ wpewebkit pkgsWebview.libxkbcommon ] ""; # wv-host 가 WPE 에 링크 (WPE 헤더가 xkbcommon 을 포함)
        # i686 는 DWARF 예외 처리라 libgcc_eh 가 mcfgthread 를 부른다 → 정적 링크 (DLL 을 따로 배포하지 않게)
        webview32 = webviewShell pkgsWebview.pkgsCross.mingw32 "i686" [ ] "-C link-arg=-L${pkgsWebview.pkgsCross.mingw32.windows.mcfgthreads}/lib -C link-arg=-l:libmcfgthread.a -C link-arg=-lkernel32 -C link-arg=-lntdll";

        # 경량 개발 셸: patches/ 변경 시 wine-miku-modules 재빌드 없이 Rust 테스트·wm-build 즉시 실행
        rust = wine-vanilla.overrideAttrs (o: {
          nativeBuildInputs = (o.nativeBuildInputs or [ ]) ++ [
            pkgs.git
            pkgs.rustc
            pkgs.cargo
            pkgs.clippy
            pkgs.rustfmt
            pkgs.rust-analyzer
            pkgs.pkg-config
          ];
          shellHook = ''
            source ${./scripts/dev.sh}
          '';
        });
      };
    };
}
