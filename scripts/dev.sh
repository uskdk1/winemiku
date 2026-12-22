# nix develop 셸에서 source 되는 헬퍼 함수들
# 프로젝트 루트에서 `nix develop` 했다고 가정한다.

WM_ROOT="$PWD"
WM_SRC="$WM_ROOT/src"
WM_OVERRIDE="$WM_ROOT/override"
WM_RUST="$WM_ROOT/rust"
export WINEPREFIX="$WM_ROOT/prefix"
export WINEMIKU_RUST_LIBDIR="$WM_RUST/target/release"

_wm_tree() {
    local d
    d=$(find "$WM_SRC" -mindepth 1 -maxdepth 1 -type d -name 'wine-*' 2>/dev/null | head -n1)
    [ -n "$d" ] || { echo "소스가 없음. 먼저 wm-prepare 실행" >&2; return 1; }
    echo "$d"
}

# 소스 받기 + nixpkgs 패치 + patches/*.patch 적용 + configure
wm-prepare() {
    if _wm_tree >/dev/null 2>&1; then
        echo "$(_wm_tree) 가 이미 있음. 다시 하려면 옮기거나 지우고 실행" >&2
        return 1
    fi
    mkdir -p "$WM_SRC"
    (
        set -e
        cd "$WM_SRC"
        unpackPhase
        cd "$sourceRoot"
        # wine-staging 의 적용 스크립트는 git apply 를 쓴다. git 이 상위의 이 저장소를 찾으면
        # src/ 아래 파일을 오류 없이 건너뛰어 staging 이 통째로 빠지므로 탐색을 막는다.
        export GIT_CEILING_DIRECTORIES="$WM_SRC"
        patchPhase
        # 위의 set -e 는 && 앞에서는 듣지 않으니 적용됐는지 직접 확인한다
        if [[ "${prePatch:-}" == *patchinstall.py* ]] && ! grep -q __wine_staging dlls/ntdll/loader.c; then
            echo "wine-staging 패치가 적용되지 않음" >&2; exit 1
        fi
        # 수정 내역 추적용 git 기준점
        git init -q
        git add -A
        git -c user.name=wm -c user.email=wm@local commit -qm base
        appendToVar configureFlags --disable-tests
        configurePhase
        # configure 가 고친 추적 파일(shebang 등)도 기준점에 포함 -> 패치에 안 섞이게
        git add -u
        git -c user.name=wm -c user.email=wm@local commit -qm configured --allow-empty
    ) && echo "준비 완료: $(_wm_tree)"
}

# Rust 워크스페이스 빌드 / 테스트
# 예: wm-rust-build [crate...] / wm-rust-test
wm-rust-build() {
    [ -f "$WM_RUST/Cargo.toml" ] || { echo "rust/Cargo.toml 이 없음" >&2; return 1; }
    if [ $# -eq 0 ]; then
        cargo build --manifest-path "$WM_RUST/Cargo.toml" --release --workspace
    else
        local args=() c
        for c in "$@"; do args+=(-p "$c"); done
        cargo build --manifest-path "$WM_RUST/Cargo.toml" --release "${args[@]}"
    fi
}

wm-rust-test() {
    [ -f "$WM_RUST/Cargo.toml" ] || { echo "rust/Cargo.toml 이 없음" >&2; return 1; }
    cargo test --manifest-path "$WM_RUST/Cargo.toml" --workspace "$@"
}

# 빌드하고 override/ 에 복사. override/ 는 runtime/ 과 같은 구조(bin/, lib/wine/<arch>/).
# 해당 모듈에 대응하는 rust/crates/<모듈>-rs 가 있으면 자동으로 cargo build --release 를 먼저 실행한다.
# 예: wm-build d3d11 / wm-build winex11.drv / wm-build server (wineserver) / wm-build programs/winemenubuilder
wm-build() {
    [ $# -ge 1 ] || { echo "사용법: wm-build <dlls/ 아래 디렉터리명 | server | programs/<이름>>..." >&2; return 1; }
    local tree; tree=$(_wm_tree) || return 1
    local d
    for d in "$@"; do
        d="${d#dlls/}"
        if [ "$d" = server ]; then
            make -C "$tree" -j"$(nproc)" server/all || return 1
            mkdir -p "$WM_OVERRIDE/bin"; cp -f "$tree/server/wineserver" "$WM_OVERRIDE/bin/"
            echo "override/ 에 wineserver 복사됨"
            continue
        fi
        local top=dlls ext=dll
        if [[ "$d" == programs/* ]]; then top=programs; ext=exe; d="${d#programs/}"; fi
        local base="${d%%.*}"
        if [ -d "$WM_RUST/crates/${base}-rs" ]; then
            wm-rust-build "${base}-rs" || return 1
            # Wine Makefile 은 UNIX_LIBS 의 .a 변경을 .so 의존성으로 추적하지 않으므로 재링크 강제
            rm -f "$tree/$top/$d/${base}.so"
        fi
        make -C "$tree" -j"$(nproc)" LDFLAGS="-L$WINEMIKU_RUST_LIBDIR" "$top/$d/all" || return 1
        local mod="$d"; [[ "$mod" == *.* ]] || mod="$mod.$ext"
        local so="${mod%.*}.so" arch f copied=0
        for arch in x86_64-windows i386-windows; do
            f="$tree/$top/$d/$arch/$mod"
            if [ -f "$f" ]; then
                mkdir -p "$WM_OVERRIDE/lib/wine/$arch"; cp -f "$f" "$WM_OVERRIDE/lib/wine/$arch/"; copied=1
            fi
        done
        if [ -f "$tree/$top/$d/$so" ]; then
            mkdir -p "$WM_OVERRIDE/lib/wine/x86_64-unix"; cp -f "$tree/$top/$d/$so" "$WM_OVERRIDE/lib/wine/x86_64-unix/"; copied=1
        fi
        [ $copied = 1 ] && echo "override/ 에 $mod 복사됨" || echo "경고: $d 결과물을 못 찾음" >&2
    done
}

# runtime/ = 배포용 runtime(WM_WIKU_RUNTIME: vanilla wine + 패치된 모듈, 내장 Tahoma·Arial 제외)의
# 심볼릭 링크 복제본. 그 위에 override/(wm-build 결과)를 덮어쓴다 (wiku 가 --env 때 반영).
# 그래서 override/ 가 비어 있어도 patches/ 가 다 들어간 Wine 으로 돈다.
# Wine 은 ntdll.so 의 realpath 기준 디렉터리를 WINEDLLPATH 보다 먼저 찾기 때문에
# (dlls/ntdll/unix/loader.c set_dll_path) WINEDLLPATH 로는 빌트인 DLL 을 덮어쓸 수 없다.
# 그래서 wine 실행파일과 ntdll.so 만 실제 복사해서 기준 디렉터리를 runtime/ 으로 옮긴다.
#
# prefix 준비는 wiku 가, 실행은 wm-run 이 runtime/bin/wine 으로 직접 한다 (wiku <prefix> --env).
# 배포용 설정(WM_WIKU_CONFIG: prefix 레지스트리·폰트·DXVK·env 는 store)에서 wine 만 runtime/ 으로,
# prefix 는 ./prefix, override/ 반영을 켠 개발용 설정을 .cache/ 에 만든다.
WM_RUNTIME="$WM_ROOT/runtime"
_wm_runtime() {
    # .#rust·.#webview 셸에는 배포용 runtime 이 없다: 기본 셸에서 만들어 둔 runtime/ 과 실행기를 그대로 쓴다
    if [ -z "${WM_WIKU_RUNTIME:-}" ]; then
        if [ -x "$WM_RUNTIME/bin/wine" ] && [ -x "$WM_DEV" ] && [ -d "$(cat "$WM_RUNTIME/.base" 2>/dev/null)/lib/wine" ]; then
            return 0
        fi
        echo "runtime/ 이 없음. 기본 셸(nix develop)에서 wm-run 을 한 번 실행할 것" >&2
        return 1
    fi
    if [ "$(cat "$WM_RUNTIME/.base" 2>/dev/null)" != "$WM_WIKU_RUNTIME" ]; then
        [ -x "$WM_RUNTIME/bin/wineserver" ] && "$WM_RUNTIME/bin/wineserver" -k 2>/dev/null
        rm -rf "$WM_RUNTIME"
        cp -rs "$WM_WIKU_RUNTIME/." "$WM_RUNTIME/" && chmod -R u+w "$WM_RUNTIME" || return 1
        local f
        for f in bin/wine bin/.wine lib/wine/x86_64-unix/{wine,wine-preloader,ntdll.so}; do
            [ -e "$WM_WIKU_RUNTIME/$f" ] || continue
            rm -f "$WM_RUNTIME/$f"; cp -L "$WM_WIKU_RUNTIME/$f" "$WM_RUNTIME/$f"
        done
        # bin/wine 은 배포용 runtime 경로를 박은 셸 래퍼 (wiku 의 rewrap.py) -> runtime/ 으로
        if head -c 9 "$WM_RUNTIME/bin/wine" | grep -q '^#!/bin/sh'; then
            sed -i "s|$WM_WIKU_RUNTIME|$WM_RUNTIME|g" "$WM_RUNTIME/bin/wine" || return 1
        fi
        echo "$WM_WIKU_RUNTIME" > "$WM_RUNTIME/.base"
    fi
    _wm_gcroot runtime "$WM_WIKU_RUNTIME"
    _wm_gcroot wiku "$WM_WIKU"
    rm -f "$WM_ROOT/.gcroots/wine"   # 예전 (vanilla 바탕)
    _wm_dev_config
}

# 개발용 wiku 설정 (.cache/wiku-dev.json) + 그 설정으로 wiku 를 부르는 실행기 (.cache/wiku-dev).
# nix develop 없이도 돌아서, 개발 prefix 의 앱 메뉴 바로가기(.desktop)도 이걸 부른다 (WIKU_SELF).
#   .cache/wiku-dev miku app.exe (배포판처럼 wiku 로 실행) | --env | --reset | --kill | --menus
#   .cache/wiku-dev list | wines | --kill-all
WM_DEV="$WM_ROOT/.cache/wiku-dev"
_wm_dev_config() {
    mkdir -p "$WM_ROOT/.cache"
    PATH="$WM_WIKU_PATH:$PATH" jq \
        --arg rt "$WM_RUNTIME" --arg p "$WM_ROOT/prefix" --arg o "$WM_OVERRIDE" '
        .wines.miku.runtime = $rt
        | .prefixes.miku.path = $p
        | .prefixes.miku.override = $o' "$WM_WIKU_CONFIG" > "$WM_DEV.json.new" || return 1
    mv -f "$WM_DEV.json.new" "$WM_DEV.json"
    cat > "$WM_DEV.new" <<EOF
#!/bin/sh
# scripts/dev.sh 가 만든다: 개발용 설정으로 wiku 실행 (wm-run, 개발 prefix 의 앱 메뉴가 부른다)
export PATH="$WM_WIKU_PATH:\$PATH"
export WIKU_CONFIG="$WM_DEV.json"
export WIKU_USER_CONFIG="$WM_ROOT/.cache/wiku-dev-user.json"
export WIKU_TEMPLATES="$WM_ROOT/.cache/templates"
export WIKU_SELF="$WM_DEV"
exec "$WM_WIKU/libexec/wiku" "\$@"
EOF
    chmod +x "$WM_DEV.new" && mv -f "$WM_DEV.new" "$WM_DEV"
}

# nix-collect-garbage 에서 보호 (.gcroots/<이름> -> store 경로)
_wm_gcroot() {
    [ "$(readlink "$WM_ROOT/.gcroots/$1" 2>/dev/null)" = "$2" ] && return 0
    mkdir -p "$WM_ROOT/.gcroots"
    nix-store --add-root "$WM_ROOT/.gcroots/$1" --realise "$2" >/dev/null
}

# 실행: prefix 준비(생성·갱신, override 반영)와 실행 환경(Wayland, 한국어, 변형 env)은 wiku 가 맞추고,
# wine 은 runtime/bin/wine 으로 직접 띄운다 (앱 메뉴 갱신 등 wiku 의 부가 동작 없음). 예: wm-run winecfg
# 배포판과 똑같이 wiku 로 띄우려면: .cache/wiku-dev miku app.exe
wm-run() {
    _wm_runtime || return 1
    local env; env=$("$WM_DEV" miku --env) || return 1
    (
        eval "$env"
        # .exe 가 아닌 파일(.lnk 등)은 start.exe /exec 로 가는데 상대 유닉스 경로를 못 연다
        if [[ "$1" == */* && "$1" != /* && -e "$1" ]]; then set -- "$(realpath -s -- "$1")" "${@:2}"; fi
        exec "$WIKU_WINE" "$@"
    )
}

# 이 prefix 의 Wine 프로세스 종료 (트레이에 숨은 앱 포함). 모든 prefix: wm-kill --all
wm-kill() {
    _wm_runtime || return 1
    if [ "$1" = --all ]; then "$WM_DEV" --kill-all; else "$WM_DEV" miku --kill; fi
}

# prefix 초기화 (drive_c + 레지스트리 + 이 prefix 의 메뉴 항목). 템플릿에서 즉시 다시 만든다
wm-clean() {
    _wm_runtime || return 1
    "$WM_DEV" miku --reset || return 1
    [ $# -eq 0 ] || wm-run "$@"
}

# 템플릿 버리고 prefix 처음부터 재생성.
# (prefix 레지스트리·폰트는 store 에서 오므로 scripts/gen-prefix-reg.py 를 고쳤으면 nix develop 을 다시 할 것.
#  내용이 바뀌면 템플릿 key 도 바뀌어서 wm-clean 만으로도 새로 만든다)
wm-prefix() {
    _wm_runtime || return 1
    rm -rf "$WM_ROOT/.cache/templates" "$WM_ROOT/.cache/prefix-template"
    wm-clean
}

# override/ 를 비우고 patches/ 만 들어간 상태(배포용 runtime)로 되돌리기
wm-reset() {
    [ -x "$WM_RUNTIME/bin/wineserver" ] && "$WM_RUNTIME/bin/wineserver" -k 2>/dev/null
    rm -rf "$WM_OVERRIDE" "$WM_RUNTIME"
    echo "override/ 와 runtime/ 삭제됨 (다음 wm-run 때 다시 만든다)"
}

# src/wine-* 의 수정사항을 patches/ 에 반영한다. Wine 파일 하나는 패치 하나에만 속한다.
#   wm-patch                 이미 패치에 속한 파일들: 그 패치를 다시 뽑는다 (바뀐 것만)
#   wm-patch <이름>          어느 패치에도 없는 새 파일들을 새 번호 패치로
#   wm-patch <번호, 예 0010> 어느 패치에도 없는 새 파일들을 그 패치에
# 기준은 wm-prepare 의 "configured" 커밋이고 작업 트리를 그대로 비교하므로 src/ 안에서 커밋할 필요는 없다.
# 깨끗한 기준에 patches/ 를 모두 적용한 결과가 작업 트리와 같을 때만 파일을 바꾼다.
wm-patch() {
    [ $# -le 1 ] || { echo "사용법: wm-patch [<새 패치 이름> | <기존 번호>]" >&2; return 1; }
    (
        set -u
        tree=$(_wm_tree) || exit 1
        dir="$WM_ROOT/patches"
        base=$(git -C "$tree" log --format=%H --grep='^configured$' -1)
        [ -n "$base" ] || { echo "$tree 에 configured 커밋이 없음" >&2; exit 1; }
        tmp=$(mktemp -d) || exit 1
        trap 'rm -rf "$tmp"' EXIT
        mkdir "$tmp/new" "$tmp/files" "$tmp/check"
        shopt -s nullglob

        # 패치마다 갖고 있는 파일
        for p in "$dir"/[0-9]*.patch; do
            sed -n 's|^diff --git a/.* b/||p' "$p" > "$tmp/files/$(basename "$p")"
        done
        cat "$tmp"/files/* | sort > "$tmp/owned"
        dup=$(uniq -d "$tmp/owned")
        [ -z "$dup" ] || { printf '두 패치에 함께 있는 파일 (하나로 합칠 것):\n%s\n' "$dup" >&2; exit 1; }

        # 바뀌었는데 어느 패치에도 없는 파일
        { git -C "$tree" diff --name-only --no-renames "$base"
          # 빌드 결과는 뺀다 (소스가 빠진 .o 는 Wine 이 만드는 .gitignore 에 없어 새 파일로 보인다)
          git -C "$tree" ls-files --others --exclude-standard -x '*.o' -x '*-windows/'; } | sort -u > "$tmp/changed"
        comm -23 "$tmp/changed" "$tmp/owned" > "$tmp/unowned"
        if [ $# -eq 0 ]; then
            if [ -s "$tmp/unowned" ]; then
                { echo "어느 패치에도 없는 파일:"; sed 's/^/  /' "$tmp/unowned"
                  echo "새 패치로: wm-patch <이름>, 기존 패치에: wm-patch <번호>"; } >&2
                exit 1
            fi
        else
            [ -s "$tmp/unowned" ] || { echo "어느 패치에도 없는 새 파일이 없음 (그냥 wm-patch 로 다시 뽑을 것)" >&2; exit 1; }
            if [[ "$1" =~ ^[0-9]{4}$ ]]; then
                target=("$dir/$1"-*.patch)
                [ ${#target[@]} -eq 1 ] || { echo "$1 번 패치가 없음" >&2; exit 1; }
                name=$(basename "${target[0]}")
            else
                [[ "$1" =~ ^[A-Za-z0-9._-]+$ ]] || { echo "이름은 영문·숫자·-._ 만" >&2; exit 1; }
                n=$(ls "$tmp/files" | sed 's/-.*//' | sort -n | tail -n1)
                name=$(printf '%04d-%s.patch' $((10#${n:-0} + 1)) "$1")
            fi
            echo "$name 에 넣는 파일:"; sed 's/^/  /' "$tmp/unowned"
            cat "$tmp/unowned" >> "$tmp/files/$name"
            # 추적하지 않는 새 파일도 diff 에 나오게
            (cd "$tree" && xargs -d '\n' git add -N -- < "$tmp/unowned") || exit 1
        fi

        for f in "$tmp"/files/*; do
            name=$(basename "$f")
            mapfile -t files < "$f"
            git -C "$tree" diff --no-ext-diff --no-color --no-renames --src-prefix=a/ --dst-prefix=b/ \
                "$base" -- "${files[@]}" > "$tmp/new/$name" || exit 1
            [ -s "$tmp/new/$name" ] || { echo "$name 이 비게 됨: 필요 없으면 파일을 지우고 다시 실행할 것" >&2; exit 1; }
        done

        # 확인: 기준 + 새 패치 전부 = 작업 트리
        cat "$tmp"/files/* | sort -u > "$tmp/all"
        git -C "$tree" ls-tree -r --name-only "$base" | sort | comm -12 - "$tmp/all" > "$tmp/existing"
        mapfile -t files < "$tmp/existing"
        git -C "$tree" archive "$base" -- "${files[@]}" | tar x -C "$tmp/check" || exit 1
        for p in "$tmp"/new/*; do
            (cd "$tmp/check" && patch -p1 -s -f --no-backup-if-mismatch < "$p") ||
                { echo "$(basename "$p") 적용 실패" >&2; exit 1; }
        done
        while IFS= read -r f; do
            if [ -e "$tree/$f" ] || [ -e "$tmp/check/$f" ]; then
                cmp -s "$tree/$f" "$tmp/check/$f" || { echo "적용 결과가 작업 트리와 다름: $f" >&2; exit 1; }
            fi
        done < "$tmp/all"

        changed=0
        for p in "$tmp"/new/*; do
            name=$(basename "$p")
            cmp -s "$p" "$dir/$name" && continue
            cp "$p" "$dir/$name" || exit 1
            changed=1
            # 새 파일은 git 이 추적해야 flake 가 본다
            git -C "$WM_ROOT" add -N "$dir/$name"
            echo "저장됨: patches/$name"
        done
        [ $changed = 1 ] || echo "바뀐 패치 없음"
        echo "확인됨: patches/ 전체를 적용하면 작업 트리와 같음"
    )
}

if [ -n "${WM_WIKU_RUNTIME:-}" ]; then
    echo "winemiku 개발 셸 (wine $("$WM_WIKU_RUNTIME/bin/wine" --version 2>/dev/null) + patches/)"
else
    echo "winemiku 경량 개발 셸 (wm-run 은 기본 셸에서 만들어 둔 runtime/ 을 쓴다)"
fi
echo "  wm-prepare | wm-build <dll> | wm-run <exe> | wm-patch [이름|번호] | wm-clean | wm-kill | wm-reset | wm-prefix"
