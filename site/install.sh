#!/bin/sh
# Installs the latest Remotarium on Linux or macOS, for your account only. Run it again to update.
#   curl -fsSL https://habitual69.github.io/remotarium/install.sh | sh
# Only the program for servers, without a window:
#   curl -fsSL https://habitual69.github.io/remotarium/install.sh | sh -s -- --server
set -eu

page=${REMOTARIUM_PAGE:-https://habitual69.github.io/remotarium}

stop() { echo "$*" >&2; exit 1; }

# get ADDRESS FILE
get() {
  if command -v curl > /dev/null; then curl -fsSL -o "$2" "$1"
  elif command -v wget > /dev/null; then wget -qO "$2" "$1"
  else stop "This needs curl or wget."; fi || stop "$1 could not be downloaded."
}

sum() {
  if command -v sha256sum > /dev/null; then sha256sum "$1"; else shasum -a 256 "$1"; fi | cut -d ' ' -f 1
}

linux_app() {
  to=$HOME/.local/bin/remotarium
  data=${XDG_DATA_HOME:-$HOME/.local/share}
  mkdir -p "$HOME/.local/bin" "$data/applications" "$data/icons/hicolor/256x256/apps"
  chmod 755 "$file"
  # A copy that is open goes on with the old file until it quits.
  mv -f "$file" "$to"
  icon=$data/icons/hicolor/256x256/apps/remotarium.png
  get "$page/img/icon.png" "$icon"
  # The same entry that the app keeps for itself.
  cat > "$data/applications/remotarium.desktop" << END
[Desktop Entry]
Type=Application
Name=Remotarium
Comment=Browse, copy, sync, mount and share cloud storage with rclone
Exec="$to"
TryExec=$to
Icon=$icon
Categories=Utility;
Terminal=false
StartupWMClass=remotarium
END
  echo "Remotarium $version is installed. Open it from your list of apps, or with $to"
  if ! command -v fusermount3 > /dev/null && ! command -v fusermount > /dev/null; then
    echo "It needs FUSE to start. On Ubuntu and Debian: sudo apt install fuse3"
  fi
}

mac_app() {
  if pgrep -x remotarium > /dev/null; then
    stop "Remotarium is open. Quit it, then run this again."
  fi
  apps=/Applications
  if [ ! -w "$apps" ]; then apps=$HOME/Applications; mkdir -p "$apps"; fi
  mkdir "$tmp/disk"
  # It shows the licence, MIT or Apache-2.0, and waits for a yes.
  yes 2> /dev/null | PAGER=cat hdiutil attach "$file" -nobrowse -readonly -mountpoint "$tmp/disk" > /dev/null ||
    stop "The disk image could not be opened."
  disk=$tmp/disk
  ditto "$disk/Remotarium.app" "$apps/.Remotarium.new"
  rm -rf "$apps/Remotarium.app"
  mv "$apps/.Remotarium.new" "$apps/Remotarium.app"
  echo "Remotarium $version is installed in $apps."
}

server() {
  to=$HOME/.local/bin
  if [ "$(id -u)" = 0 ]; then to=/usr/local/bin; fi
  mkdir -p "$to"
  tar -xzf "$file" -C "$tmp"
  mv -f "$tmp/remotarium-cli/remotarium-cli" "$to/remotarium-cli"
  echo "remotarium-cli $version is installed."
  echo "To run it as a service, and get a code for your own computer:"
  echo "  sudo $to/remotarium-cli service install"
}

clean() {
  if [ -n "$disk" ]; then hdiutil detach "$disk" -quiet || true; fi
  rm -rf "$tmp"
}

# All of it is read before anything runs, so a broken download does nothing.
main() {
  case "$(uname -s) $(uname -m) ${1:-}" in
    "Linux x86_64 ") end=-linux-x64.AppImage act=linux_app ;;
    "Linux x86_64 --server") end=-linux-x64.tar.gz act=server ;;
    "Darwin arm64 ") end=-macos-arm64.dmg act=mac_app ;;
    "Darwin x86_64 ") end=-macos-x64.dmg act=mac_app ;;
    "Darwin "*" --server") stop "On a Mac it is part of the app: Remotarium.app/Contents/MacOS/remotarium-cli" ;;
    *" " | *" --server") stop "There is no Remotarium for $(uname -s) on $(uname -m) yet." ;;
    *) stop "Unknown choice: $1. There is only --server." ;;
  esac
  disk=
  tmp=$(mktemp -d)
  trap clean EXIT
  trap 'exit 1' HUP INT TERM

  get "$page/release.json" "$tmp/release.json"
  version=$(sed -n 's/.*"tag_name": *"v\([^"]*\)".*/\1/p' "$tmp/release.json")
  name=$(sed -n 's/.*"name": *"\([^"/]*\)".*/\1/p' "$tmp/release.json" | grep -e "$end\$" | head -n 1) || true
  [ -n "$name" ] || stop "The latest version has no file for this system: $page"

  echo "Downloading $name"
  file=$tmp/$name
  get "$page/files/$name" "$file"
  get "$page/files/SHA256SUMS" "$tmp/sums"
  grep -qxF "$(sum "$file")  $name" "$tmp/sums" ||
    stop "The download is damaged, so nothing was installed. Run this again."
  "$act"
}
main "$@"
