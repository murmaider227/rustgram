#!/usr/bin/env bash
# Builds a .deb from the portable archive. usage: deb.sh <rustgram-linux-x64.tar.gz> <version> <output folder>
set -euo pipefail

archive=$1
# Debian sorts "~" before everything, so 0.2.0~alpha.7 is older than 0.2.0.
version=${2/-/\~}
out_dir=$3
id=io.github.murmaider227.rustgram

stage=$(mktemp -d)
trap 'rm -rf "$stage"' EXIT
pkg="$stage/pkg"
lib="$pkg/usr/lib/rustgram"
mkdir -p "$stage/portable" "$lib" "$pkg/usr/bin" "$pkg/usr/share/applications" \
  "$pkg/usr/share/icons/hicolor/scalable/apps" "$pkg/usr/share/doc/rustgram" "$pkg/DEBIAN" "$out_dir"
tar -xzf "$archive" -C "$stage/portable" --strip-components=1

install -m 755 "$stage/portable/rustgram" "$lib/rustgram"
cp -r "$stage/portable/lib" "$lib/lib"
ln -s ../lib/rustgram/rustgram "$pkg/usr/bin/rustgram"
install -m 644 "$stage/portable/$id.desktop" "$pkg/usr/share/applications/"
install -m 644 "$stage/portable/$id.svg" "$pkg/usr/share/icons/hicolor/scalable/apps/"
cat "$stage/portable/LEGAL" "$stage/portable/THIRD_PARTY_NOTICES.txt" > "$pkg/usr/share/doc/rustgram/copyright"
install -m 644 "$stage/portable/PRIVACY.txt" "$pkg/usr/share/doc/rustgram/"

cat > "$pkg/DEBIAN/control" <<CONTROL
Package: rustgram
Version: $version
Architecture: amd64
Maintainer: Rustgram Authors <61215080+murmaider227@users.noreply.github.com>
Section: net
Priority: optional
Homepage: https://github.com/murmaider227/rustgram
Installed-Size: $(du -sk "$pkg/usr" | cut -f1)
Depends: libc6 (>= 2.35), libasound2t64 | libasound2, libgl1, libxkbcommon0, libx11-6, libxcursor1, libxi6, xdg-utils
Recommends: libwayland-client0, xdg-desktop-portal
Description: unofficial Telegram desktop client written in Rust
 Rustgram is a port of Telegram Desktop. It speaks the Telegram protocol itself
 and is not affiliated with Telegram. This is pre-release software.
CONTROL

dpkg-deb --root-owner-group --build "$pkg" "$out_dir/rustgram_${version}_amd64.deb"
