# Packs the program for servers: a zip on Windows, a tar.gz on Linux.
# Run from the top of the repository, after building and packaging/licences.py.
set -e
target=${CARGO_TARGET_DIR:-target}
version=$(sed -n 's/^version = "\(.*\)"/\1/p' Cargo.toml | head -1)
name=remotarium-cli
dir=$target/cli/$name
rm -rf "$target/cli"
mkdir -p "$dir" "$target/packages"
cp LICENSE-MIT "$dir/LICENSE-MIT.txt"
cp LICENSE-APACHE "$dir/LICENSE-APACHE.txt"
cp "$target/THIRD-PARTY.txt" "$dir/"
if [ "$(uname)" = Linux ]; then
  install -m 755 "$target/release/$name" "$dir/"
  # Servers have no libraries for windows, so it must start without them.
  if ldd "$dir/$name" | grep -Ei 'x11|xcb|xkb|wayland|libgl|libegl|vulkan|fontconfig|gtk|dbus'; then
    echo "It needs these to start, which servers don't have." >&2
    exit 1
  fi
  to=$target/packages/${name}_${version}.tar.gz
  tar -czf "$to" --owner=0 --group=0 -C "$target/cli" "$name"
else
  cp "$target/release/$name.exe" "$dir/"
  to=$target/packages/${name}_${version}.zip
  python - "$target/cli" "$to" <<'END'
import pathlib, sys, zipfile
root = pathlib.Path(sys.argv[1])
with zipfile.ZipFile(sys.argv[2], "w", zipfile.ZIP_DEFLATED) as z:
    for p in sorted(root.rglob("*")):
        z.write(p, p.relative_to(root))
END
fi
echo "$to"
