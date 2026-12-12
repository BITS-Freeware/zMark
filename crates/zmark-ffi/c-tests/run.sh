#!/bin/sh
# Builds the shared library, compiles the C contract test against the
# generated header, and runs it. The C compiler and the shared-library
# naming are the only platform bits here; Windows is skipped until a
# binding needs it there (tests/ffi.rs pins the same contract from
# Rust on every platform).
set -eu
cd "$(dirname "$0")/../../.."

if ! command -v cc >/dev/null 2>&1; then
    echo 'no C compiler on PATH; skipping the C contract tests'
    exit 0
fi
case "$(uname -s)" in
    *MINGW*|*MSYS*|*CYGWIN*)
        echo 'skipping the C contract tests on Windows (tests/ffi.rs pins the same contract from Rust)'
        exit 0
        ;;
esac

echo '== building zmark-ffi (release) =='
cargo build -p zmark-ffi --release

cd crates/zmark-ffi
case "$(uname -s)" in
    Darwin)
        lib=../../target/release/libzmark_ffi.dylib
        rpath="-Wl,-rpath,$PWD/../../target/release"
        ;;
    *)
        lib=../../target/release/libzmark_ffi.so
        rpath="-Wl,-rpath,$PWD/../../target/release"
        ;;
esac

echo '== compiling test_ffi.c =='
cc -std=c11 -Wall -Wextra -Werror -Iinclude c-tests/test_ffi.c "$lib" \
    $rpath -o c-tests/test_ffi

echo '== running the C contract tests =='
./c-tests/test_ffi

# The header promises C++ use as it is (decision 0069): included twice
# and compiled as C++, it must declare everything once, inside
# extern "C".
if command -v c++ >/dev/null 2>&1; then
    echo '== compiling the header as C++ =='
    c++ -std=c++17 -Wall -Wextra -Werror -Iinclude c-tests/header.cpp "$lib" $rpath \
        -o c-tests/header_cpp
    ./c-tests/header_cpp
fi
