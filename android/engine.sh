#!/usr/bin/env bash
# Builds the engine for Android, and the Kotlin side of it.
# usage: ANDROID_NDK_HOME=… bash android/engine.sh [arm64-v8a armeabi-v7a x86_64 x86]
set -euo pipefail
cd "$(dirname "$0")/.."
: "${ANDROID_NDK_HOME:?set it to the folder of the NDK (r28 or newer)}"
case "$(uname -s)" in
  Linux) host=linux-x86_64 exe= ;; Darwin) host=darwin-x86_64 exe= ;; *) host=windows-x86_64 exe=.cmd ;;
esac
bin="$ANDROID_NDK_HOME/toolchains/llvm/prebuilt/$host/bin"
ar="$bin/llvm-ar"; [ -z "$exe" ] || ar="$ar.exe"
target=${CARGO_TARGET_DIR:-target}
[ $# -gt 0 ] || set -- arm64-v8a armeabi-v7a x86_64 x86
python=python3; [ -z "$exe" ] || python=python
mkdir -p android/app/src/main/assets
$python packaging/licences.py android/app/src/main/assets/licences.txt android
for abi in "$@"; do
  case $abi in
    arm64-v8a) rust=aarch64-linux-android clang=aarch64-linux-android ;;
    armeabi-v7a) rust=armv7-linux-androideabi clang=armv7a-linux-androideabi ;;
    x86_64) rust=x86_64-linux-android clang=x86_64-linux-android ;;
    x86) rust=i686-linux-android clang=i686-linux-android ;;
    *) echo "unknown: $abi" >&2; exit 1 ;;
  esac
  # Android 8.
  cc="$bin/${clang}26-clang$exe"
  low=${rust//-/_}; up=$(echo "$low" | tr a-z A-Z)
  env "CC_$low=$cc" "AR_$low=$ar" "CARGO_TARGET_${up}_LINKER=$cc" \
    "CARGO_TARGET_${up}_RUSTFLAGS=-C link-arg=-Wl,-z,max-page-size=16384" \
    cargo build --release --locked -p rt-mobile --lib --target "$rust"
  mkdir -p "android/app/src/main/jniLibs/$abi"
  strip="$bin/llvm-strip"; [ -z "$exe" ] || strip="$strip.exe"
  "$strip" -o "android/app/src/main/jniLibs/$abi/librt_mobile.so" "$target/$rust/release/librt_mobile.so"
  last="$target/$rust/release/librt_mobile.so"
done
cargo run --locked -p uniffi-bindgen -- generate --library "$last" \
  --language kotlin --no-format --out-dir android/app/src/main/generated
