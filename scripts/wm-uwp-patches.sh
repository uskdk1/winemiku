#!/usr/bin/env bash
# ~/src/wine-123/tree 의 정리된 커밋에서 flake 용 패치를 만든다.
#
# 트리(git, 저장소 밖)의 태그·브랜치:
#   v11.22, v11.23       Wine 원본 tarball
#   v11.23-staging       nixos-unstable wineWow64Packages.stagingFull 의 `nix develop --unpack` + `--phase patch`
#                        결과 (staging 의 patches/ 묶음·autom4te.cache 는 뺌). v11.23 의 자식
#   uwp-final-11.23      v11.23-staging + designgears/wine-uwp (11.22 기준을 git rebase --onto 로 옮김, 충돌은 staging 우선)
#                        + 정리 커밋 (dcomp·dxgi 합성 스왑체인은 wine-uwp, 서버 요청은 protocol.def 끝으로, 원래 저작권 문구 되살림)
#   miku-final           uwp-final-11.23 + winemiku 패치 커밋 0001~0016 (11.21 기반 커밋을 rebase --onto), 0019
# Wine 버전을 올릴 때: 새 원본·staging 커밋을 만들고 같은 방법으로 uwp·miku 커밋을 옮긴 뒤 이 스크립트로 다시 뽑는다.
#   patches/uwp/<영역>.patch : v11.23-staging..uwp-final-11.23 (wine-uwp), 영역(모듈·include·server·build)별
#   patches/00NN-<이름>.patch : miku-final 의 winemiku 커밋 하나씩
# 생성 파일(configure, server_protocol.h, request_*.h)은 빼고 빌드에서 다시 만든다. libs/vkd3d 는 뺀다(모듈이 아님).
set -euo pipefail
T=$HOME/src/wine-123/tree
OUT=${1:?출력 디렉터리}
EXCL=(':!configure' ':!include/wine/server_protocol.h' ':!server/request_handlers.h' ':!server/request_trace.h' ':!libs/vkd3d' ':!.gitignore')
mkdir -p "$OUT/uwp"
cd "$T"
git diff --name-only v11.23-staging uwp-final-11.23 -- . "${EXCL[@]}" | awk -F/ '{
    if ($1 == "dlls" || $1 == "programs") print $1 "/" $2; else if ($1 == "configure.ac") print "build"; else print $1 }' | sort -u |
while read -r area; do
    case "$area" in
        build) paths=(configure.ac) ;;
        *) paths=("$area") ;;
    esac
    name=$(echo "$area" | tr '/' '-')
    git diff --no-color --no-renames v11.23-staging uwp-final-11.23 -- "${paths[@]}" "${EXCL[@]}" > "$OUT/uwp/$name.patch"
    [ -s "$OUT/uwp/$name.patch" ] || rm -f "$OUT/uwp/$name.patch"
done
base=uwp-final-11.23
for c in $(git rev-list --reverse "$base..miku-final"); do
    subj=$(git log -1 --format=%s "$c")
    git diff --no-color --no-renames "$c^" "$c" -- . "${EXCL[@]}" > "$OUT/$subj.patch"
done
ls "$OUT/uwp" | wc -l; ls "$OUT"/*.patch | wc -l
