#!/bin/sh
# Builds the C library release archive for one platform (decision 0069):
# the header, the static and shared libraries, a relocatable pkg-config
# file and the licenses, so other languages can bind to the C ABI
# without building zMark from source. The release workflow runs it on
# each platform and uploads the archive; RELEASING.md attaches the
# archives to the GitHub release.
#
#   c-library.sh PLATFORM OUT_DIR
#
# PLATFORM is linux-x86_64, linux-aarch64, macos-universal or
# windows-x86_64. The archive is OUT_DIR/zmark-VERSION-PLATFORM.tar.gz,
# with every file under a zmark-VERSION-PLATFORM/ directory:
#
#   include/zmark.h
#   lib/libzmark_ffi.a and lib/libzmark_ffi.so.MAJOR, with the
#       development link lib/libzmark_ffi.so (Linux); lib/libzmark_ffi.a
#       and lib/libzmark_ffi.dylib (macOS, arm64 and x86_64 in one
#       file); lib/zmark_ffi.lib, lib/zmark_ffi.dll and the import
#       library lib/zmark_ffi.dll.lib (Windows)
#   lib/pkgconfig/zmark.pc (Linux and macOS)
#   LICENSE-APACHE, LICENSE-MIT, LICENSE-UNICODE
#
# The Linux shared library's soname carries the major version
# (libzmark_ffi.so.1), so a program linked against 1.x never loads a
# 2.x library; the macOS one is installed as @rpath/libzmark_ffi.dylib.
# Linux builds link through cargo-zigbuild when ZIGBUILD=1, against
# glibc 2.17 like the Python wheels, so the library loads on every
# distribution the wheels do.
#
# Where pkg-config and a C compiler are present, the script then builds
# a small program against the unpacked archive, once through the shared
# library and once through the static one, and runs it.
set -eu
cd "$(dirname "$0")/.."
root=$(pwd)

platform=${1:?usage: c-library.sh PLATFORM OUT_DIR}
out=${2:?usage: c-library.sh PLATFORM OUT_DIR}

version=$(sed -n '/^\[workspace.package\]/,/^\[/s/^version = "\(.*\)"/\1/p' Cargo.toml)
major=${version%%.*}
name="zmark-$version-$platform"

case $platform in
linux-x86_64) triples=x86_64-unknown-linux-gnu ;;
linux-aarch64) triples=aarch64-unknown-linux-gnu ;;
macos-universal) triples="aarch64-apple-darwin x86_64-apple-darwin" ;;
windows-x86_64) triples=x86_64-pc-windows-msvc ;;
*)
    echo "unknown platform $platform" >&2
    exit 1
    ;;
esac

work=$(mktemp -d "${TMPDIR:-/tmp}/zmark-c-library-XXXXXX")
trap 'rm -rf "$work"' EXIT
dist="$work/$name"
mkdir -p "$dist/include" "$dist/lib"

# Builds the three crate types for one triple and records the system
# libraries a static link needs, which rustc prints while it archives
# the static library.
build() {
    triple=$1
    case $platform in
    linux-*) link="-C link-arg=-Wl,-soname,libzmark_ffi.so.$major" ;;
    macos-*) link="-C link-arg=-Wl,-install_name,@rpath/libzmark_ffi.dylib" ;;
    *) link="" ;;
    esac
    rustup target add "$triple" >/dev/null 2>&1 || true
    # With --target, RUSTFLAGS reach only the target's crates, and the
    # link argument only the one linked output, the shared library.
    # Cleaning first makes rustc archive the static library again, so
    # it prints the native libraries every time.
    cargo clean --release --target "$triple" -p zmark-ffi >/dev/null 2>&1 || true
    flags="$link --print native-static-libs"
    if [ "${ZIGBUILD:-0}" = 1 ] && [ "${platform%%-*}" = linux ]; then
        RUSTFLAGS="$flags" cargo zigbuild --color never -p zmark-ffi --lib --release \
            --target "$triple.2.17" 2>"$work/build-$triple.log" || {
            cat "$work/build-$triple.log" >&2
            exit 1
        }
    else
        RUSTFLAGS="$flags" cargo build --color never -p zmark-ffi --lib --release \
            --target "$triple" 2>"$work/build-$triple.log" || {
            cat "$work/build-$triple.log" >&2
            exit 1
        }
    fi
    # --color never keeps escape codes out of the log even where
    # CARGO_TERM_COLOR asks for them; the line goes into zmark.pc.
    sed -n 's/.*native-static-libs: //p' "$work/build-$triple.log" | tail -n 1 >"$work/native-$triple"
    if grep -q "$(printf '\033')" "$work/native-$triple"; then
        echo "the native-static-libs line for $triple has escape codes" >&2
        exit 1
    fi
    [ -s "$work/native-$triple" ] || {
        echo "rustc printed no native-static-libs line for $triple" >&2
        cat "$work/build-$triple.log" >&2
        exit 1
    }
}

for triple in $triples; do
    build "$triple"
done
first=${triples%% *}
release="$root/target/$first/release"

case $platform in
linux-*)
    cp "$release/libzmark_ffi.a" "$dist/lib/"
    cp "$release/libzmark_ffi.so" "$dist/lib/libzmark_ffi.so.$major"
    ln -s "libzmark_ffi.so.$major" "$dist/lib/libzmark_ffi.so"
    ;;
macos-*)
    archives="" dylibs=""
    for triple in $triples; do
        archives="$archives $root/target/$triple/release/libzmark_ffi.a"
        dylibs="$dylibs $root/target/$triple/release/libzmark_ffi.dylib"
    done
    # shellcheck disable=SC2086
    lipo -create $archives -output "$dist/lib/libzmark_ffi.a"
    # shellcheck disable=SC2086
    lipo -create $dylibs -output "$dist/lib/libzmark_ffi.dylib"
    ;;
windows-*)
    cp "$release/zmark_ffi.lib" "$release/zmark_ffi.dll" "$release/zmark_ffi.dll.lib" "$dist/lib/"
    ;;
esac
cp crates/zmark-ffi/include/zmark.h "$dist/include/"
cp LICENSE-APACHE LICENSE-MIT "$dist/"
cp tools/data/UNICODE-LICENSE-V3.txt "$dist/LICENSE-UNICODE"

# pkg-config finds the file through PKG_CONFIG_PATH, and ${pcfiledir}
# makes every path relative to where the archive was unpacked.
case $platform in
linux-* | macos-*)
    mkdir -p "$dist/lib/pkgconfig"
    cat >"$dist/lib/pkgconfig/zmark.pc" <<EOF
prefix=\${pcfiledir}/../..
libdir=\${prefix}/lib
includedir=\${prefix}/include

Name: zmark
Description: The zMark Markdown engine through its C ABI
URL: https://github.com/BITS-Freeware/zMark
Version: $version
Cflags: -I\${includedir}
Libs: -L\${libdir} -lzmark_ffi
Libs.private: $(cat "$work/native-$first")
EOF
    ;;
esac

mkdir -p "$out"
archive="$(cd "$out" && pwd)/$name.tar.gz"
(cd "$work" && tar -czf "$archive" "$name")
tar -xOf "$archive" "$name/LICENSE-UNICODE" | cmp -s - tools/data/UNICODE-LICENSE-V3.txt || {
    echo "$archive is missing LICENSE-UNICODE matching tools/data/UNICODE-LICENSE-V3.txt" >&2
    exit 1
}
echo "built $archive"

# Build and run a program against the unpacked archive.
command -v pkg-config >/dev/null 2>&1 && command -v cc >/dev/null 2>&1 || {
    echo 'skipped the link test: it needs pkg-config and a C compiler'
    exit 0
}
case $platform in
windows-*) exit 0 ;;
esac
check="$work/check"
mkdir -p "$check"
tar -xzf "$archive" -C "$check"
cat >"$check/main.c" <<'EOF'
#include <stdio.h>
#include <string.h>
#include <zmark.h>

int main(void) {
    char err[256] = {0};
    zmark_options *options = zmark_options_create();
    zmark_string html = {NULL, 0};
    zmark_status status = zmark_render_html(options, "*hi*", 4, &html, err, sizeof(err));
    int ok = status == ZMARK_OK && strcmp(html.data, "<p><em>hi</em></p>\n") == 0 &&
             zmark_version_major() == ZMARK_VERSION_MAJOR;
    printf("%s %s", zmark_version(), ok ? "renders\n" : err);
    zmark_string_free(html);
    zmark_options_free(options);
    return ok ? 0 : 1;
}
EOF
PKG_CONFIG_PATH="$check/$name/lib/pkgconfig"
export PKG_CONFIG_PATH
libdir=$(pkg-config --variable=libdir zmark)
# shellcheck disable=SC2046
cc -o "$check/shared" "$check/main.c" $(pkg-config --cflags --libs zmark) -Wl,-rpath,"$libdir"
"$check/shared"
# The static link names the archive itself, because a linker given
# -lzmark_ffi prefers the shared library next to it.
# shellcheck disable=SC2046
cc -o "$check/static" "$check/main.c" $(pkg-config --cflags zmark) "$libdir/libzmark_ffi.a" \
    $(pkg-config --static --libs zmark | sed 's/-L[^ ]*//g; s/-lzmark_ffi//g')
"$check/static"
case $platform in
linux-*)
    soname=$(readelf -d "$libdir/libzmark_ffi.so.$major" | sed -n 's/.*SONAME.*\[\(.*\)\]/\1/p')
    [ "$soname" = "libzmark_ffi.so.$major" ] || {
        echo "the shared library's soname is '$soname', not libzmark_ffi.so.$major" >&2
        exit 1
    }
    ;;
esac
echo "linked and ran a program against $name, shared and static"
