#!/usr/bin/env bash
# Downloads and builds everything the shell needs, at versions known to work together.
# usage: build.sh [NAME..]     all, or only those named: ftxui cava lib m3shapes quickshell cli plugin
# Installs to $PREFIX (~/.local). Sources are kept in $SRC (~/.cache/caelestia-build).
set -euo pipefail

here=$(cd "$(dirname "$(readlink -f "$0")")" && pwd)
repo=$(dirname "$here")
prefix=$(realpath -m "${PREFIX:-$HOME/.local}")
src=$(realpath -m "${SRC:-${XDG_CACHE_HOME:-$HOME/.cache}/caelestia-build}")
jobs=${JOBS:-$((($(nproc) + 1) / 2))}
mkdir -p "$src" "$prefix"
export PKG_CONFIG_PATH=$prefix/lib/pkgconfig

# usage: get NAME URL COMMIT [PATCH]
get() {
    if [[ ! -d $src/$1/.git ]]; then
        git clone -q "$2" "$src/$1"
    elif ! git -C "$src/$1" cat-file -e "$3^{commit}" 2> /dev/null; then
        git -C "$src/$1" fetch -q origin
    fi
    git -C "$src/$1" checkout -q --force "$3"
    git -C "$src/$1" submodule -q update --init --recursive
    [[ -z ${4-} ]] || git -C "$src/$1" apply "$4"
}

# usage: make_install SOURCE BUILD [CMAKE OPTION..]
make_install() {
    local from=$1 build=$2; shift 2
    cmake -S "$from" -B "$build" -G Ninja -DCMAKE_BUILD_TYPE=Release -DCMAKE_INSTALL_PREFIX="$prefix" \
        -DCMAKE_INSTALL_LIBDIR=lib -DCMAKE_PREFIX_PATH="$prefix" -DCMAKE_INSTALL_RPATH="$prefix/lib" "$@"
    cmake --build "$build" -j "$jobs"
    # A running shell has the old libraries open, so they are replaced and not overwritten
    local stage; stage=$(mktemp -d)
    DESTDIR=$stage cmake --install "$build" > /dev/null
    cp -a --remove-destination "$stage$prefix/." "$prefix/"
    rm -rf "$stage"
}

build_ftxui() {
    get ftxui https://github.com/ArthurSonzogni/FTXUI f921fad208912747c17d129a8ef75ec7624b6eec
    make_install "$src/ftxui" "$src/ftxui/build" -DCMAKE_POSITION_INDEPENDENT_CODE=ON \
        -DFTXUI_BUILD_EXAMPLES=OFF -DFTXUI_BUILD_DOCS=OFF -DFTXUI_BUILD_TESTS=OFF
}

build_cava() {
    get cava https://github.com/LukashonakV/cava 8d6e963db9cd29c2b3b5a5df1e46bb65c410f9cc
    meson setup --reconfigure "$src/cava/build" "$src/cava" --prefix="$prefix" --libdir=lib \
        --buildtype=release -Dbuild_target=lib -Dcava_font=false
    ninja -C "$src/cava/build" -j "$jobs" install
}

build_lib() {
    get m3colours https://github.com/soramanew/m3colours f38b9185357d22bd1b63e7dd14c0c044c268c4cd
    get lib https://github.com/caelestia-dots/lib e9b9fa652141e23f661cf44e0a8f60c3a0ac615e "$here/lib-gnome.patch"
    make_install "$src/lib" "$src/lib/build" -DVERSION=0.1.0 -DINSTALL_SUDOERS=OFF \
        -DINSTALL_QMLDIR=lib/qt6/qml -DFETCHCONTENT_SOURCE_DIR_M3COLOURS="$src/m3colours"
}

build_m3shapes() {
    get m3shapes https://github.com/soramanew/m3shapes 32ad9ce328bb77ed349b40a3be10ee9ea610b8ab
    make_install "$src/m3shapes" "$src/m3shapes/build" -DINSTALL_QMLDIR=lib/qt6/qml
}

build_quickshell() {
    get quickshell https://git.outfoxxed.me/quickshell/quickshell 9b0f339b19057f4731bf3b48293307d7ef241671 \
        "$here/quickshell-local.patch"
    make_install "$src/quickshell" "$src/quickshell/build" -DCMAKE_C_COMPILER=clang -DCMAKE_CXX_COMPILER=clang++ \
        -DCMAKE_CXX_FLAGS=-pthread -DINSTALL_QML_PREFIX=lib/qt6/qml -DDISTRIBUTOR="Local build"
    # Quickshell's own link cannot find modules outside /usr
    rm -f "$prefix/bin/qs"
    printf '#!/bin/sh\n# Starts Quickshell with the QML modules installed here\nexport QML_IMPORT_PATH="%s${QML_IMPORT_PATH:+:$QML_IMPORT_PATH}"\nexec "%s" "$@"\n' \
        "$prefix/lib/qt6/qml" "$prefix/bin/quickshell" > "$prefix/bin/qs"
    chmod 755 "$prefix/bin/qs"
}

build_cli() {
    get cli https://github.com/caelestia-dots/cli 1d30663744b1dd0eab9379806a01b94839355265 "$here/cli-gnome.patch"
    make_install "$src/cli" "$src/cli/build" -DVERSION=2.0.0
}

build_plugin() {
    rm -rf "$src/plugin"
    mkdir -p "$src/plugin"
    cp -r "$repo/CMakeLists.txt" "$repo/plugin" "$src/plugin/"
    patch -d "$src/plugin" -p1 -s < "$here/plugin-intel-gpu.patch"
    make_install "$src/plugin" "$src/plugin-build" -DENABLE_MODULES=plugin -DVERSION=1.0.0 \
        -DGIT_REVISION="$(git -C "$repo" rev-parse HEAD)" -DINSTALL_QMLDIR=lib/qt6/qml \
        -DCMAKE_CXX_FLAGS="-isystem $prefix/include"
}

[[ $# -gt 0 ]] || set -- ftxui cava lib m3shapes quickshell cli plugin
for name; do
    echo "== $name"
    log=$src/$name.log
    if ! ( set -e; "build_$name" ) > "$log" 2>&1; then
        grep -nE 'error|Error|FAILED' "$log" | head -15 >&2
        echo "$name failed, see $log" >&2
        exit 1
    fi
done
echo "Installed in $prefix"
