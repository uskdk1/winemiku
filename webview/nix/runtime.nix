# 가짜 WebView2 런타임 패키지 (WebView2 → WPE WebKit 번역 계층).
#
#   host       리눅스 쪽: bin/wm-webview-host, lib/wm-webview/webext/libwm_webview_webext.so
#   dll64/32   Windows 쪽: EmbeddedBrowserWebView.dll, msedgewebview2.exe (자리 채우기)
#   runtime    진짜 Edge WebView2 런타임과 같은 모양의 폴더
#                Application/<버전>/EBWebView/{x64,x86}/EmbeddedBrowserWebView.dll
#                Application/<버전>/EBWebView/{x64,x86}/wm-webview-host.path   (호스트의 store 경로)
#                Application/<버전>/msedgewebview2.exe
#              wiku 기능 webview(scripts/gen-webview-reg.py)가 이 폴더를 그대로 (Z:) 런타임으로 등록한다.
{ lib, pkgs, wpewebkit }:
let
  src = lib.cleanSourceWith {
    src = ./..;
    filter = path: type:
      let rel = lib.removePrefix (toString ./.. + "/") (toString path);
      in !(rel == "target" || lib.hasPrefix "target/" rel || rel == "nix" || lib.hasPrefix "nix/" rel);
  };
  cargoLock.lockFile = ../Cargo.lock;

  # 알리는 런타임 버전 = 폴더 이름 (wv-proto/src/identity.rs 의 FULL_VERSION)
  version =
    let
      line = lib.findFirst (l: lib.hasPrefix "pub const FULL_VERSION" l) null
        (lib.splitString "\n" (builtins.readFile ../crates/wv-proto/src/identity.rs));
    in
    builtins.head (builtins.match ''.*"([^"]+)".*'' line);

  host = pkgs.rustPlatform.buildRustPackage {
    pname = "wm-webview-host";
    inherit version src cargoLock;
    cargoBuildFlags = [ "-p" "wv-host" "-p" "wv-webext" ];
    cargoTestFlags = [ "-p" "wv-proto" "-p" "wv-host" "-p" "wv-webext" "-p" "wv-idl" ];
    nativeBuildInputs = [ pkgs.pkg-config ];
    buildInputs = [ wpewebkit pkgs.libxkbcommon ];
    # https 용 GIO TLS 모듈 경로를 실행 파일에 넣는다 (Wine 이 띄울 때 환경에 없다)
    WM_GIO_MODULES = "${pkgs.glib-networking}/lib/gio/modules";
    installPhase = ''
      runHook preInstall
      rel=$(find target -path '*/release/wm-webview-host' -type f | head -1)
      ext=$(find target -path '*/release/libwm_webview_webext.so' -type f | head -1)
      [ -n "$rel" ] && [ -n "$ext" ] || { echo "산출물을 찾지 못함" >&2; exit 1; }
      install -Dm755 "$rel" $out/bin/wm-webview-host
      install -Dm755 "$ext" $out/lib/wm-webview/webext/libwm_webview_webext.so
      runHook postInstall
    '';
    meta.mainProgram = "wm-webview-host";
  };

  # cross: pkgsCross.mingwW64 / mingw32
  dll = cross: extraRustflags:
    cross.rustPlatform.buildRustPackage {
      pname = "wm-webview-dll";
      inherit version src cargoLock;
      cargoBuildFlags = [ "-p" "wv-runtime" "-p" "wv-stub" ];
      doCheck = false;
      buildInputs = [ cross.windows.pthreads ];
      RUSTFLAGS = "-L native=${cross.windows.pthreads}/lib ${extraRustflags}";
      installPhase = ''
        runHook preInstall
        d=$(find target -path '*/release/embeddedbrowserwebview.dll' -type f | head -1)
        e=$(find target -path '*/release/msedgewebview2.exe' -type f | head -1)
        [ -n "$d" ] && [ -n "$e" ] || { echo "산출물을 찾지 못함" >&2; exit 1; }
        install -Dm644 "$d" $out/EmbeddedBrowserWebView.dll
        install -Dm755 "$e" $out/msedgewebview2.exe
        runHook postInstall
      '';
    };

  dll64 = dll pkgs.pkgsCross.mingwW64 "";
  # i686 는 DWARF 예외 처리라 libgcc_eh 가 mcfgthread 를 부른다 → 정적 링크 (flake.nix webview32 셸과 같게)
  dll32 =
    let m = pkgs.pkgsCross.mingw32.windows.mcfgthreads;
    in dll pkgs.pkgsCross.mingw32 "-C link-arg=-L${m}/lib -C link-arg=-l:libmcfgthread.a -C link-arg=-lkernel32 -C link-arg=-lntdll";

  runtime = pkgs.runCommand "wm-webview-runtime-${version}"
    {
      passthru = { inherit version host dll64 dll32; dir = "${runtime}/Application/${version}"; };
    } ''
    d=$out/Application/${version}
    for a in x64:${dll64} x86:${dll32}; do
      install -Dm644 "''${a#*:}/EmbeddedBrowserWebView.dll" "$d/EBWebView/''${a%%:*}/EmbeddedBrowserWebView.dll"
      echo ${lib.getExe host} > "$d/EBWebView/''${a%%:*}/wm-webview-host.path"
    done
    install -Dm755 ${dll64}/msedgewebview2.exe $d/msedgewebview2.exe
  '';
in
runtime
