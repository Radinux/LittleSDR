#!/usr/bin/env bash
# Cross-compiles Codec2 (LGPL-2.1, the M17 voice codec) for Android (arm64-v8a, x86_64) as a
# shared library the engine loads at run time: kit/jniLibs/<abi>/libcodec2.so.
# Codec2 builds its codebooks with a tool of its own: built first for this machine.
# Needs: ANDROID_NDK_HOME (default: the app's NDK), cmake, ninja, curl, a host C compiler.
set -euo pipefail
cd "$(dirname "$0")/.."
ENGINE=$PWD
NDK=${ANDROID_NDK_HOME:-$HOME/Android/Sdk/ndk/29.0.14206865}
API=28
CODEC2_VERSION=1.2.0
TC=$NDK/build/cmake/android.toolchain.cmake
[ -f "$TC" ] || { echo "NDK not found: $NDK" >&2; exit 1; }

SRC=$ENGINE/third_party/codec2-src
if [ ! -f "$SRC/CMakeLists.txt" ]; then
    mkdir -p "$SRC"
    curl -fsSL "https://github.com/drowe67/codec2/archive/refs/tags/$CODEC2_VERSION.tar.gz" | tar xz -C "$SRC" --strip-components=1
fi

# The codebook generator, for this machine
echo "== Codec2 generate_codebook (host)"
H=$ENGINE/third_party/codec2-build/host
mkdir -p "$H"
cmake -S "$SRC" -B "$H" -G Ninja -DCMAKE_BUILD_TYPE=Release -DUNITTEST=OFF > "$H.log" 2>&1 || { cat "$H.log"; exit 1; }
cmake --build "$H" --target generate_codebook >> "$H.log" 2>&1 || { tail -40 "$H.log"; exit 1; }
GEN=$(find "$H" -name generate_codebook -type f | head -1)

for ABI in arm64-v8a x86_64; do
    echo "== Codec2 $ABI"
    B=$ENGINE/third_party/codec2-build/$ABI
    cmake -S "$SRC" -B "$B" -G Ninja -DCMAKE_TOOLCHAIN_FILE="$TC" -DANDROID_ABI="$ABI" -DANDROID_PLATFORM="android-$API" \
        -DCMAKE_BUILD_TYPE=Release -DUNITTEST=OFF -DINSTALL_EXAMPLES=OFF -DGENERATE_CODEBOOK="$GEN" \
        -DCMAKE_PLATFORM_NO_VERSIONED_SONAME=ON > "$B.log" 2>&1 || { cat "$B.log"; exit 1; }
    cmake --build "$B" --target codec2 >> "$B.log" 2>&1 || { tail -40 "$B.log"; exit 1; }
    mkdir -p "$ENGINE/../kit/jniLibs/$ABI"
    cp "$(find "$B" -name 'libcodec2.so' | head -1)" "$ENGINE/../kit/jniLibs/$ABI/libcodec2.so"
done
ls -la "$ENGINE"/../kit/jniLibs/*/libcodec2.so
