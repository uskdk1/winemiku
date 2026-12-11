# WPE WebKit (WPE 2.0 API + WPEPlatform). nixpkgs 에 없어서 webkitgtk_6_0 정의를 바탕으로 만든다.
#
# wm-webview-host 가 직접 WPEDisplay/WPEView 를 구현해서(우리 플랫폼) 프레임 버퍼를 받고 입력을 넣으므로
# WPE 가 제공하는 Wayland·DRM 플랫폼과 레거시 libwpe API 는 끈다. headless 는 시험용으로 둔다.
# CI(4코어, 디스크 약 14GB, 6시간)에 맞추려고 디버그 정보·introspection·문서·WebDriver 도 끈다.
{
  lib,
  fetchurl,
  webkitgtk_6_0,
  libsoup_3,
  glib,
  libdrm,
  libjpeg,
  libpng,
  zlib,
  pcre2,
  libffi,
  util-linux,
  fontconfig,
}:

(webkitgtk_6_0.override {
  enableGeoLocation = false;
  withLibsecret = false;
}).overrideAttrs
  (o: rec {
    pname = "wpewebkit";
    version = "2.54.4";
    name = "wpewebkit-${version}";

    src = fetchurl {
      url = "https://wpewebkit.org/releases/wpewebkit-${version}.tar.xz";
      hash = "sha256-HCbwmZM2ZsFKh0JJB6Z7DLCCY+jqfHBlr2RIF8BQUfc=";
    };

    outputs = [
      "out"
      "dev"
    ];
    separateDebugInfo = false;

    # gtk4 가 전파하던 것 중 WPE 가 직접 찾는 것들
    buildInputs = o.buildInputs ++ [
      libdrm
      libjpeg
      libpng
      zlib
      pcre2
      libffi
      util-linux
      fontconfig
    ];
    # gtk4 는 필요 없다
    propagatedBuildInputs = [
      glib
      libsoup_3
    ];

    cmakeFlags =
      # bubblewrap·xdg-dbus-proxy 경로는 원본 그대로
      (lib.filter (f: lib.hasPrefix "-DBWRAP_EXECUTABLE" f || lib.hasPrefix "-DDBUS_PROXY_EXECUTABLE" f) o.cmakeFlags)
      ++ [
        "-DPORT=WPE"
        "-DENABLE_WPE_PLATFORM=ON"
        "-DENABLE_WPE_PLATFORM_HEADLESS=ON"
        "-DENABLE_WPE_PLATFORM_WAYLAND=OFF"
        "-DENABLE_WPE_PLATFORM_DRM=OFF"
        "-DENABLE_WPE_LEGACY_API=OFF"
        "-DENABLE_WPE_QT_API=OFF"
        "-DENABLE_INTROSPECTION=OFF"
        "-DENABLE_DOCUMENTATION=OFF"
        "-DENABLE_WEBDRIVER=OFF"
        "-DENABLE_GAMEPAD=OFF"
        "-DENABLE_EXPERIMENTAL_FEATURES=OFF"
      ];

    postFixup = "";
    # CI 러너에는 big-parallel 기능이 없다
    requiredSystemFeatures = [ ];
    passthru = { };

    meta = (removeAttrs o.meta [ "mainProgram" ]) // {
      description = "Web content rendering engine, WPE port (WPEPlatform, for wm-webview)";
      homepage = "https://wpewebkit.org/";
      pkgConfigModules = [
        "wpe-webkit-2.0"
        "wpe-platform-2.0"
        "wpe-web-process-extension-2.0"
      ];
    };
  })
