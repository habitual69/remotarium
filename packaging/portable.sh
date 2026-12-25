# Puts the Windows program in a zip that keeps everything in its own folder.
# Run from the top of the repository, after building and packaging/licences.py.
set -e
target=${CARGO_TARGET_DIR:-target}
version=$(sed -n 's/^version = "\(.*\)"/\1/p' Cargo.toml | head -1)
dir=$target/portable/Remotarium
rm -rf "$target/portable"
mkdir -p "$dir/remotarium-data" "$target/packages"
cp "$target/release/remotarium.exe" "$dir/"
cp LICENSE-MIT "$dir/LICENSE-MIT.txt"
cp LICENSE-APACHE "$dir/LICENSE-APACHE.txt"
cp "$target/THIRD-PARTY.txt" "$dir/"
# Zip tools leave empty folders out, and this one makes the copy portable.
echo "Everything that Remotarium saves is kept in this folder." > "$dir/remotarium-data/README.txt"
python - "$target/portable" "$target/packages/Remotarium_${version}_x64-portable.zip" <<'END'
import pathlib, sys, zipfile
root = pathlib.Path(sys.argv[1])
with zipfile.ZipFile(sys.argv[2], "w", zipfile.ZIP_DEFLATED) as z:
    for p in sorted(root.rglob("*")):
        z.write(p, p.relative_to(root))
END
echo "$target/packages/Remotarium_${version}_x64-portable.zip"
