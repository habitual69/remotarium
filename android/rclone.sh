#!/usr/bin/env bash
# Fetches the rclone programs that go into the app, and compares them with rclone.sha256.
# usage: bash android/rclone.sh [arm64-v8a armeabi-v7a x86_64 x86]
set -euo pipefail
cd "$(dirname "$0")"
version=v1.76.1
sum() { if command -v sha256sum > /dev/null; then sha256sum "$1"; else shasum -a 256 "$1"; fi | cut -d' ' -f1; }
[ $# -gt 0 ] || set -- arm64-v8a armeabi-v7a x86_64 x86
for abi in "$@"; do
  case $abi in
    arm64-v8a) name=armv8a ;; armeabi-v7a) name=armv7a ;; x86_64) name=x64 ;; x86) name=x86 ;;
    *) echo "unknown: $abi" >&2; exit 1 ;;
  esac
  file=rclone-android-21-$name.gz
  want=$(awk -v f="$version/$file" '$2 == f {print $1}' rclone.sha256)
  [ -n "$want" ] || { echo "no sum for $version/$file" >&2; exit 1; }
  # Android runs only files that look like a library of the app.
  to=app/src/main/jniLibs/$abi/librclone.so
  mkdir -p build/rclone "$(dirname "$to")"
  got=build/rclone/$version-$file
  [ -f "$got" ] && [ "$(sum "$got")" = "$want" ] || {
    rm -f "$to"
    curl -sSfL -o "$got.part" "https://beta.rclone.org/$version/testbuilds/$file"
    [ "$(sum "$got.part")" = "$want" ] || { rm -f "$got.part"; echo "$file is not the file we know" >&2; exit 1; }
    mv "$got.part" "$got"
  }
  gzip -dc "$got" > "$to.part"
  mv "$to.part" "$to"
  echo "$to"
done
