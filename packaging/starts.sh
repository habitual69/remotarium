# Opens a finished package on this Linux or macOS computer and looks whether the program goes
# on running. Leaves a picture of the screen. For the machines that build releases.
# starts.sh PACKAGE PICTURE
set -eu
package=$1 picture=$2
case "$package" in
  *.AppImage)
    # Its owner may be somebody else than the one who opens it.
    chmod 755 "$package"
    Xvfb :7 -screen 0 1400x900x24 & screen=$!
    trap 'kill $screen 2> /dev/null || true' EXIT
    export DISPLAY=:7
    sleep 2
    "$package" & ;;
  *.dmg)
    at=$(mktemp -d)
    # It shows the licence first and asks for a yes.
    yes | PAGER=cat hdiutil attach "$package" -nobrowse -readonly -mountpoint "$at" > /dev/null
    cp -R "$at"/*.app /tmp/
    hdiutil detach "$at"
    codesign --verify --verbose /tmp/Remotarium.app || echo "The signature is not complete."
    /tmp/Remotarium.app/Contents/MacOS/remotarium & ;;
esac
program=$!
sleep 25
if ! kill -0 $program; then
  echo "The program has ended."
  exit 1
fi
case "$package" in
  *.AppImage) import -window root "$picture" ;;
  *.dmg) screencapture -x "$picture" ;;
esac
kill $program
echo "The program runs."
