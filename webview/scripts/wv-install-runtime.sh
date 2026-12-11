#!/usr/bin/env bash
# 가짜 WebView2 런타임(wm-webview)을 prefix 에 설치한다 (개발·시험용).
#
#   wv-install-runtime.sh <wine 실행 파일> [호스트 실행 파일]
#   (WINEPREFIX 는 환경 변수로. DISPLAY 는 지워서 Wayland 드라이버로 돈다)
#
# 진짜 Edge WebView2 런타임과 같은 자리·레지스트리에 둔다. 그래야 WebView2Loader 가 찾고, 설치 프로그램들이
# "런타임 있음"으로 보고 진짜 런타임을 내려받지 않는다.
#   C:\Program Files (x86)\Microsoft\EdgeWebView\Application\<버전>\
#       msedgewebview2.exe                    (자리만 채운다: 실행되지 않는다)
#       EBWebView\x64\EmbeddedBrowserWebView.dll
#       EBWebView\x86\EmbeddedBrowserWebView.dll
#       EBWebView\{x64,x86}\wm-webview-host.path   (호스트 유닉스 경로)
#   HKLM\SOFTWARE\WOW6432Node\Microsoft\EdgeUpdate\Clients\{F3017226-…}  pv, location, name
#   HKLM\SOFTWARE\WOW6432Node\Microsoft\EdgeUpdate\ClientState\{F3017226-…}  EBWebView
set -euo pipefail

WINE=${1:?wine 실행 파일}
HERE=$(cd "$(dirname "$0")/.." && pwd)
HOST=${2:-$HERE/target/debug/wm-webview-host}
: "${WINEPREFIX:?WINEPREFIX 를 정할 것}"
unset DISPLAY

VER=$(sed -n 's/^pub const FULL_VERSION: &str = "\(.*\)";/\1/p' "$HERE/crates/wv-proto/src/identity.rs")
[ -n "$VER" ] || { echo "버전을 identity.rs 에서 못 읽음" >&2; exit 1; }
GUID='{F3017226-FE2A-4295-8BDF-00C3A9A7E4C5}'
APP="$WINEPREFIX/drive_c/Program Files (x86)/Microsoft/EdgeWebView/Application"
DIR="$APP/$VER"

for arch in x64:x86_64 x86:i686; do
    a=${arch%%:*}
    t=${arch##*:}
    dll="$HERE/target/$t-pc-windows-gnu/debug/embeddedbrowserwebview.dll"
    [ -f "$dll" ] || { echo "없음: $dll (먼저 빌드)" >&2; exit 1; }
    mkdir -p "$DIR/EBWebView/$a"
    # 지우고 복사: 실행 중인 프로세스가 매핑한 파일을 덮어쓰지 않게 (새 inode)
    rm -f "$DIR/EBWebView/$a/EmbeddedBrowserWebView.dll"
    cp "$dll" "$DIR/EBWebView/$a/EmbeddedBrowserWebView.dll"
    printf '%s\n' "$HOST" > "$DIR/EBWebView/$a/wm-webview-host.path"
done
# 자리 채우기 (일부 로더·설치 프로그램이 파일 존재를 본다)
rm -f "$DIR/msedgewebview2.exe"
cp "$HERE/target/x86_64-pc-windows-gnu/debug/wv-sample.exe" "$DIR/msedgewebview2.exe"

WIN_APP='C:\Program Files (x86)\Microsoft\EdgeWebView\Application'
reg() { "$WINE" reg add "$@" /f >/dev/null; }
K='HKLM\SOFTWARE\WOW6432Node\Microsoft\EdgeUpdate'
reg "$K\\Clients\\$GUID" /v pv /t REG_SZ /d "$VER"
reg "$K\\Clients\\$GUID" /v location /t REG_SZ /d "$WIN_APP"
reg "$K\\Clients\\$GUID" /v name /t REG_SZ /d "Microsoft Edge WebView2 Runtime"
reg "$K\\ClientState\\$GUID" /v EBWebView /t REG_SZ /d "$WIN_APP\\$VER"
echo "설치함: $DIR (호스트 $HOST)"
