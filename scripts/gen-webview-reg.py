#!/usr/bin/env python3
"""가짜 WebView2 런타임(webview/, WebView2 API → WPE WebKit) 등록 .reg 2개 생성 (UTF-16LE, regedit /S).

wiku 기능 `webview` 로 prefix 마다 켜고 끈다 (flake.nix common.features.webview, 기본 꺼짐).
  on.reg  : 진짜 Edge WebView2 런타임과 같은 레지스트리 자리(EdgeUpdate Clients·ClientState)에 Nix store 의
            런타임 폴더를 Z: 경로로 등록한다. WebView2Loader 가 찾고, 설치 프로그램들이 "런타임 있음"으로 본다.
  off.reg : 그 키를 지운다. wiku 는 켠 적이 있는 prefix 를 끌 때만 적용한다.
            (켜기 전에 진짜 Edge WebView2 를 깔아 두었던 prefix 는 켤 때 그 등록이 덮어써졌으므로, 끈 뒤에는
            진짜 런타임을 다시 설치해야 한다)

사용법: gen-webview-reg.py <출력 폴더> <런타임 버전 폴더> <버전>
  런타임 폴더는 유닉스 경로(Z: 로 바꿔 등록) 또는 C:\\… 같은 Windows 경로(그대로 등록,
  webview/scripts/wv-install-runtime.sh 가 쓴다)
"""
import os
import re
import sys

# Edge WebView2 런타임의 EdgeUpdate 제품 GUID
GUID = "{F3017226-FE2A-4295-8BDF-00C3A9A7E4C5}"
KEY = r"HKEY_LOCAL_MACHINE\Software\Wow6432Node\Microsoft\EdgeUpdate"


def q(s: str) -> str:
    return '"' + s.replace("\\", "\\\\").replace('"', '\\"') + '"'


def write(path: str, lines: list) -> None:
    with open(path, "w", encoding="utf-16", newline="\r\n") as f:
        f.write("\n".join(["Windows Registry Editor Version 5.00", "", *lines, ""]))


def main() -> None:
    out, runtime_dir, version = sys.argv[1], sys.argv[2], sys.argv[3]
    if re.match(r"[A-Za-z]:\\", runtime_dir):
        win_dir = runtime_dir.rstrip("\\")
    else:
        win_dir = "Z:" + runtime_dir.rstrip("/").replace("/", "\\")
    os.makedirs(out, exist_ok=True)
    write(os.path.join(out, "on.reg"), [
        f"[{KEY}\\Clients\\{GUID}]",
        f'"pv"={q(version)}',
        f'"location"={q(win_dir.rsplit(chr(92), 1)[0])}',
        f'"name"={q("Microsoft Edge WebView2 Runtime")}',
        "",
        # WebView2Loader 는 이 폴더의 EBWebView\{x64,x86}\EmbeddedBrowserWebView.dll 을 연다
        f"[{KEY}\\ClientState\\{GUID}]",
        f'"EBWebView"={q(win_dir)}',
    ])
    write(os.path.join(out, "off.reg"), [
        f"[-{KEY}\\Clients\\{GUID}]",
        f"[-{KEY}\\ClientState\\{GUID}]",
    ])


if __name__ == "__main__":
    main()
