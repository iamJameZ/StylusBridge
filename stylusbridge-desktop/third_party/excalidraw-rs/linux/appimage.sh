#!/bin/bash
# Builds the AppImage and its .zsync file, in target/dist. Runs in the environment of the Dockerfile: see build.ps1.
set -euo pipefail
owner=Venom-a repo=excalidraw-rs name=excalidraw-rs-x86_64.AppImage
cd /app
cargo build --release --locked

dir=$(mktemp -d)/app
mkdir -p "$dir/lib" "$dir/licenses" "$dir/usr/share/applications" "$dir/usr/share/icons/hicolor/256x256/apps"
cp "$CARGO_TARGET_DIR/release/excalidraw-rs" "$dir/"
ln -s excalidraw-rs "$dir/AppRun"

# what the AppImage looks like, and for tools that put it in the menu
cp linux/excalidraw-rs.desktop linux/excalidraw-rs.png "$dir/"
# and for those that keep AppImages up to date
version=$(sed -n 's/^version = "\(.*\)"$/\1/p' Cargo.toml | head -1)
cat >> "$dir/excalidraw-rs.desktop" << END
X-AppImage-Name=Excalidraw RS
X-AppImage-Version=${version:?}
X-AppImage-Arch=x86_64
X-AppImage-Homepage=https://github.com/$owner/$repo
X-AppImage-UpdateURL=https://github.com/$owner/$repo
END
desktop-file-validate "$dir/excalidraw-rs.desktop"
ln -s excalidraw-rs.png "$dir/.DirIcon"
cp "$dir/excalidraw-rs.desktop" "$dir/usr/share/applications/"
cp linux/excalidraw-rs.png "$dir/usr/share/icons/hicolor/256x256/apps/"

# the same as in src/linux/appimage.rs
for l in libxcb-xkb.so.1 libxkbcommon.so.0 libxkbcommon-x11.so.0 libXrender.so.1 libXfixes.so.3 libXcursor.so.1 \
    libXext.so.6 libXi.so.6 libXrandr.so.2; do
    file=/usr/lib/x86_64-linux-gnu/$l
    cp -L "$file" "$dir/lib/"
    package=$(dpkg -S "$file" | cut -d: -f1)
    cp "/usr/share/doc/$package/copyright" "$dir/licenses/$package.txt"
done

cp LICENSE "$dir/LICENSE.txt"
cp licenses/*.txt "$dir/licenses/"
cp linux/LIBRARIES.txt "$dir/licenses/"
cp /opt/appimage/LICENSE "$dir/licenses/AppImage-runtime.txt"

chmod -R u=rwX,go=rX "$dir"
chmod 755 "$dir/excalidraw-rs"
mksquashfs "$dir" /tmp/app.squashfs -root-owned -noappend -comp zstd -Xcompression-level 19 -quiet -no-progress
out=target/dist/$name
mkdir -p target/dist
cat /opt/appimage/runtime /tmp/app.squashfs > "$out"
# where new versions are, in the room there is for that
read -r at size < <(readelf -SW /opt/appimage/runtime | sed -n 's/.* \.upd_info *PROGBITS *[0-9a-f]* \([0-9a-f]*\) \([0-9a-f]*\) .*/\1 \2/p')
where="gh-releases-zsync|$owner|$repo|latest|$name.zsync"
[ ${#where} -lt $((16#$size)) ]
printf %s "$where" | dd of="$out" bs=1 seek=$((16#$at)) conv=notrunc status=none
chmod 755 "$out"
# its parts, so that only those that changed need downloading. It goes next to it in a release
zsyncmake -u "$name" -o "$out.zsync" "$out"
sha256sum "$out" "$out.zsync"
