#!/usr/bin/env bash
# Packs the portable Linux build: the program, the FFmpeg libraries it was built against, the desktop entry
# and the licence texts (the notices are the ones of the Windows package). usage: package.sh <folder with the built rustgram> <output folder>
set -euo pipefail

release_dir=$1
out_dir=$2
root=$(cd "$(dirname "$0")/../.." && pwd)
: "${FFMPEG_DIR:?FFMPEG_DIR must point at the FFmpeg build the program was linked against}"

stage=$(mktemp -d)
trap 'rm -rf "$stage"' EXIT
app="$stage/rustgram"
mkdir -p "$app/lib" "$out_dir"

install -m 755 "$release_dir/rustgram" "$app/rustgram"
strip "$app/rustgram"
# The program looks for its libraries in lib/ next to itself (rpath set in crates/tg-app/build.rs).
for name in avformat avcodec avutil swscale swresample; do
  soname=$(objdump -p "$app/rustgram" | awk -v lib="lib$name.so" '$1 == "NEEDED" && index($2, lib) == 1 { print $2 }')
  [ -n "$soname" ] || { echo "error: rustgram is not linked against lib$name" >&2; exit 1; }
  install -m 644 "$(readlink -f "$FFMPEG_DIR/lib/$soname")" "$app/lib/$soname"
done

install -m 644 "$root/packaging/linux/io.github.murmaider227.rustgram.desktop" "$app/"
install -m 644 "$root/assets/icon.svg" "$app/io.github.murmaider227.rustgram.svg"
install -m 644 "$root/LICENSE" "$root/LEGAL" "$app/"
install -m 644 "$root/docs/PRIVACY.md" "$app/PRIVACY.txt"
(cd "$root" && cargo run --quiet --release -p tg-xtask -- notices) > "$app/THIRD_PARTY_NOTICES.txt"

tar --owner=0 --group=0 -C "$stage" -czf "$out_dir/rustgram-linux-x64.tar.gz" rustgram
echo "packed $out_dir/rustgram-linux-x64.tar.gz"
