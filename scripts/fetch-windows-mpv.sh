#!/usr/bin/env bash
# The Windows player's mpv: `libmpv-2.dll` of mpv's own release (its LGPL build: no x264, x265 or
# other GPL parts, which only encode), one file that needs nothing but what Windows has. The app
# loads it from beside itself (`src/player/mpv_windows.rs`). Pinned, and checked by its hash.
#
#   scripts/fetch-windows-mpv.sh [out]   # into out (default: windows/build/mpv)
set -euo pipefail

VERSION=v0.42.0
SHA256=8e5f77430efc53ef175804ba6618527e3af0448a0dcabf04d3cc72659d1a6fce

root=$(cd "$(dirname "$0")/.." && pwd)
out="${1:-$root/windows/build/mpv}"
name="libmpv-$VERSION-x86_64-w64-mingw32-lgpl.zip"
work=$(mktemp -d)
trap 'rm -rf "$work"' EXIT

curl -fsSL --retry 3 -o "$work/$name" "https://github.com/mpv-player/mpv/releases/download/$VERSION/$name"
if command -v sha256sum >/dev/null; then sum=$(sha256sum "$work/$name"); else sum=$(shasum -a 256 "$work/$name"); fi
[[ "${sum%% *}" == "$SHA256" ]] || { echo "$name is not the file expected: ${sum%% *}" >&2; exit 1; }

mkdir -p "$out"
# (GitHub's Windows machines have 7-Zip and no unzip.)
if command -v unzip >/dev/null; then
  unzip -oq "$work/$name" libmpv-2.dll LICENSE.LGPL -d "$out"
else
  (cd "$out" && 7z x -y "$work/$name" libmpv-2.dll LICENSE.LGPL >/dev/null)
fi
mv "$out/LICENSE.LGPL" "$out/libmpv-LICENSE.txt"
ls -la "$out"
