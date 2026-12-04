#!/usr/bin/env bash
# The Linux player's mpv, built to go with the app: `libmpv.so.2` with FFmpeg (decoders and
# demuxers only), dav1d, libass, libplacebo and libdisplay-info built into it, and beside it libva
# (`libva.so.2`, `libva-drm.so.2`: libva builds only shared ones), which libmpv finds there
# (its RUNPATH is its own folder). What they still link is what
# every desktop the app runs on has anyway (glibc, libstdc++, zlib, OpenSSL 3, FreeType, HarfBuzz,
# FriBidi, Fontconfig, ALSA, PulseAudio's client library, libEGL, libdrm). Ubuntu's own libmpv drags
# in 226 libraries (214 MB: every encoder, X11, GLib, ...); this one is one file.
#
# Hardware decoding: VA-API (Intel, AMD) through the built-in libva, which loads the system's own
# driver (`*_drv_video.so`, from where the distributions keep them); NVDEC (NVIDIA) through FFmpeg,
# which opens the driver's libcuda as it starts, so nothing is linked for it. Where neither is
# there, mpv decodes in software.
#
#   scripts/build-linux-mpv.sh deps   # the build's packages (Ubuntu 24.04, as the CI's runner)
#   scripts/build-linux-mpv.sh [out]  # builds into out (default: linux/build/mpv): lib/*.so.2
set -euo pipefail

MPV=v0.40.0
FFMPEG=n7.1.1
DAV1D=1.5.1
LIBASS=0.17.3
LIBPLACEBO=v7.351.0
LIBVA=2.22.0
NV_CODEC_HEADERS=n12.2.72.0
LIBDISPLAY_INFO=0.2.0

# Where libva looks for the system's VA-API drivers: Debian and Ubuntu, Fedora (and RPM Fusion's),
# Arch, and a driver built by hand. LIBVA_DRIVERS_PATH still overrides it.
VA_DRIVERS="/usr/lib/x86_64-linux-gnu/dri:/usr/lib/aarch64-linux-gnu/dri:/usr/lib64/dri:/usr/lib64/dri-freeworld:/usr/lib64/dri-nonfree:/usr/lib/dri:/usr/local/lib/dri"

if [[ "${1:-}" == deps ]]; then
  sudo=""
  [[ $(id -u) == 0 ]] || sudo=sudo
  $sudo apt-get update -qq
  DEBIAN_FRONTEND=noninteractive $sudo apt-get install -y -qq --no-install-recommends \
    autoconf automake libtool build-essential ca-certificates git meson ninja-build nasm pkg-config python3 python3-jinja2 \
    patchelf zlib1g-dev libssl-dev libfreetype-dev libharfbuzz-dev libfribidi-dev \
    libfontconfig-dev libasound2-dev libpulse-dev libegl-dev libgl-dev libdrm-dev hwdata
  exit 0
fi

root=$(cd "$(dirname "$0")/.." && pwd)
out=$(realpath -m "${1:-$root/linux/build/mpv}")
work=$(realpath -m "${WORK:-$root/linux/build/mpv-src}")
prefix="$work/prefix"
jobs=$(nproc)
rm -rf "$prefix" "$out"
mkdir -p "$work" "$prefix" "$out/lib"
export PKG_CONFIG_PATH="$prefix/lib/pkgconfig"
export PKG_CONFIG_LIBDIR="$prefix/lib/pkgconfig:$(pkg-config --variable pc_path pkg-config)"

fetch() { # name, tag, repository
  [[ -d "$work/$1" ]] || git -c advice.detachedHead=false clone -q --depth 1 --recurse-submodules --shallow-submodules --branch "$2" "$3" "$work/$1"
}

# Static and position independent: built into the shared libmpv.
static_meson() { # source directory, options
  local src=$1; shift
  meson setup --reconfigure "$src/build" "$src" --prefix="$prefix" --libdir=lib --buildtype=release \
    --default-library=static -Db_staticpic=true "$@" >/dev/null
  ninja -C "$src/build" install >/dev/null
}

echo "-- dav1d $DAV1D"
fetch dav1d "$DAV1D" https://code.videolan.org/videolan/dav1d.git
static_meson "$work/dav1d" -Denable_tools=false -Denable_tests=false

echo "-- libva $LIBVA"
fetch libva "$LIBVA" https://github.com/intel/libva.git
static_meson "$work/libva" -Ddriverdir="$VA_DRIVERS" -Dwith_x11=no -Dwith_glx=no -Dwith_wayland=no \
  -Dwith_win32=no -Denable_docs=false

echo "-- nv-codec-headers $NV_CODEC_HEADERS"
fetch nv-codec-headers "$NV_CODEC_HEADERS" https://github.com/FFmpeg/nv-codec-headers.git
make -C "$work/nv-codec-headers" PREFIX="$prefix" install >/dev/null

echo "-- FFmpeg $FFMPEG"
fetch ffmpeg "$FFMPEG" https://github.com/FFmpeg/FFmpeg.git
(
  cd "$work/ffmpeg"
  ./configure --prefix="$prefix" --libdir="$prefix/lib" --enable-pic --disable-shared --enable-static \
    --disable-programs --disable-doc --disable-debug --disable-encoders --disable-muxers \
    --disable-indevs --disable-outdevs --disable-devices --disable-vdpau \
    --disable-xlib --disable-libxcb --disable-sdl2 --disable-vulkan \
    --enable-encoder=mjpeg,png --enable-muxer=null --pkg-config-flags=--static \
    --enable-vaapi --enable-libdrm --enable-ffnvcodec --enable-nvdec \
    --enable-libdav1d --enable-openssl --enable-zlib --disable-bzlib >/dev/null
  grep -E '^#define CONFIG_(VAAPI|NVDEC|LIBDRM) 1' config.h
  make -j"$jobs" >/dev/null
  make install >/dev/null
)

echo "-- libass $LIBASS"
fetch libass "$LIBASS" https://github.com/libass/libass.git
(
  cd "$work/libass"
  ./autogen.sh >/dev/null
  ./configure --prefix="$prefix" --libdir="$prefix/lib" --with-pic --disable-shared --enable-static \
    --enable-fontconfig --disable-test --disable-profile >/dev/null
  make -j"$jobs" >/dev/null
  make install >/dev/null
)

echo "-- libplacebo $LIBPLACEBO"
fetch libplacebo "$LIBPLACEBO" https://code.videolan.org/videolan/libplacebo.git
static_meson "$work/libplacebo" -Dvulkan=disabled -Dopengl=enabled -Dd3d11=disabled -Dshaderc=disabled \
  -Dglslang=disabled -Dlcms=disabled -Ddovi=enabled -Dlibdovi=disabled -Ddemos=false -Dtests=false

# mpv's DRM support (which VA-API's goes through) needs it.
echo "-- libdisplay-info $LIBDISPLAY_INFO"
fetch libdisplay-info "$LIBDISPLAY_INFO" https://gitlab.freedesktop.org/emersion/libdisplay-info.git
static_meson "$work/libdisplay-info"

echo "-- mpv $MPV"
fetch mpv "$MPV" https://github.com/mpv-player/mpv.git
# Only libmpv, drawn through the render API into the app's GL area: no player, no windows of its
# own, no scripts. VA-API through a DRM device (the player hands mpv the GPU GTK draws with), its
# frames shown in OpenGL as DMA-BUFs; NVDEC's through CUDA's OpenGL interop.
meson setup --reconfigure "$work/mpv/build" "$work/mpv" --prefix="$prefix" --libdir=lib \
  --buildtype=release --default-library=shared -Dlibmpv=true -Dcplayer=false -Dtests=false \
  -Dlua=disabled -Djavascript=disabled -Dcplugins=disabled -Dmanpage-build=disabled \
  -Dx11=disabled -Dwayland=disabled -Dvulkan=disabled -Dvdpau=disabled \
  -Dvaapi=enabled -Dvaapi-drm=enabled -Ddrm=enabled \
  -Dcuda-hwaccel=enabled -Dcuda-interop=enabled -Dgbm=disabled -Dsdl2-audio=disabled -Dsdl2-video=disabled -Djack=disabled \
  -Dpipewire=disabled -Dopenal=disabled -Dsndio=disabled -Dlibarchive=disabled -Dlibbluray=disabled \
  -Ddvdnav=disabled -Dcdda=disabled -Drubberband=disabled -Dzimg=disabled -Duchardet=disabled \
  -Dlcms2=disabled -Diconv=enabled -Dcaca=disabled -Dsixel=disabled -Djpeg=disabled \
  -Dgl=enabled -Degl=enabled -Dplain-gl=enabled -Dalsa=enabled -Dpulse=enabled \
  -Dc_link_args="-Wl,-Bsymbolic -Wl,--exclude-libs,ALL -Wl,--no-as-needed -lstdc++ -Wl,--as-needed" >/dev/null
ninja -C "$work/mpv/build" >/dev/null

cp "$(readlink -f "$work/mpv/build/libmpv.so.2")" "$out/lib/libmpv.so.2"
for va in libva.so.2 libva-drm.so.2; do
  cp "$(readlink -f "$prefix/lib/$va")" "$out/lib/$va"
done
for library in "$out"/lib/*.so.2; do
  strip --strip-unneeded "$library"
  patchelf --set-rpath '$ORIGIN' "$library"
  echo "-- $library ($(du -h "$library" | cut -f1)), linking:"
  patchelf --print-needed "$library" | sed 's/^/   /'
done
