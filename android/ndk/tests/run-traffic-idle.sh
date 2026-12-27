#!/usr/bin/env bash
# Run against the lwIP build used by scripts/build-android.sh on one USB arm64 phone.
set -euo pipefail
here=$(cd "$(dirname "$0")" && pwd)
work=${ANDROID_BUILD_ROOT:-"$HOME/.cache/secret-tunnel-android"}
src=${HEV_SOURCE_DIRECTORY:-"$work/hev-socks5-tunnel"}/third-part/lwip/src
archive=${HEV_OBJECT_DIRECTORY:-"$work/ndk-accounting-obj"}/local/arm64-v8a/liblwip.a
ndk=${ANDROID_NDK_HOME:-"${ANDROID_HOME:?}/ndk/27.0.12077973"}
clang=("$ndk"/toolchains/llvm/prebuilt/*/bin/aarch64-linux-android26-clang)
[[ -f "$archive" && -x "${clang[0]}" ]] || { echo "Build Android and lwIP first" >&2; exit 1; }
adb -d shell getprop ro.product.cpu.abilist | grep -q arm64-v8a
tmp=$(mktemp -d)
remote=
cleanup() {
    rm -f "$tmp/test"
    rmdir "$tmp"
    if [[ "$remote" =~ ^/data/local/tmp/st-traffic-[a-zA-Z0-9]+$ ]]; then
        adb -d shell rm -f "$remote"
        adb -d shell test ! -e "$remote"
    fi
}
trap cleanup EXIT
"${clang[0]}" -O2 -DANDROID -DFD_SET_DEFINED -DSOCKLEN_T_DEFINED \
    -I"$src/include" -I"$src/ports/include" "$here/traffic-idle.c" "$archive" \
    -Wl,-z,max-page-size=16384 -o "$tmp/test"
remote=$(adb -d shell mktemp /data/local/tmp/st-traffic-XXXXXX | tr -d '\r')
[[ "$remote" =~ ^/data/local/tmp/st-traffic-[a-zA-Z0-9]+$ ]]
adb -d push "$tmp/test" "$remote"
adb -d shell chmod 700 "$remote"
adb -d shell "$remote"
