#!/usr/bin/env bash
# The Linux app as a Debian package, an AppImage and a Flatpak, made from the packaged directory
# (`nsh package --target linux`, with libmpv put in its `lib/`). `nsh package --format deb|appimage|
# flatpak` makes these too, but from a directory of its own made fresh, so without libmpv, and its
# .deb depends on WebKitGTK, which the app does not use.
#
#   scripts/package-linux.sh deb|appimage|flatpak path/to/Remux out-dir version
#
# Each installs the directory the way NSH lays it out: the app in `lib/<id>`, its executable linked
# from `bin`, the desktop entry, icon and metainfo under `share`. The player finds libmpv beside
# the executable it really is (player/mpv_linux.rs: `current_exe` resolves the link).
#
# deb needs dpkg-dev; appimage downloads appimagetool; flatpak needs flatpak and flatpak-builder.
set -euo pipefail

format="$1"
app="$(cd "$2" && pwd)"
mkdir -p "$3"
out="$(cd "$3" && pwd)"
version="$4"

id=com.github.remux
exe=Remux
name=remux
arch_deb=amd64
arch=x86_64
appimagetool_version=1.9.1
# The Flatpak has every device (`--device=all`), not the GPU alone (`dri`): a controller is read from
# /dev/input (src/linux/gamepad.rs), which `dri` leaves out. Flatpak's own `--device=input` is only
# there from 1.15.6 on, and Ubuntu 24.04 and Debian 12 (and the CI) have 1.14.
# The GNOME runtime of the Flatpak (GTK 4), as NSH's manifest has it.
gnome=49

work="$(mktemp -d)"
trap 'rm -rf "$work"' EXIT

# The directory installed under the prefix $1.
install_prefix() {
  local prefix="$1"
  mkdir -p "$prefix/lib/$id" "$prefix/bin" "$prefix/share/applications" \
    "$prefix/share/metainfo" "$prefix/share/icons/hicolor/256x256/apps"
  cp -a "$app/." "$prefix/lib/$id/"
  rm -f "$prefix/lib/$id/$id.desktop" "$prefix/lib/$id/$id.png" "$prefix/lib/$id/$id.metainfo.xml"
  ln -s "../lib/$id/$exe" "$prefix/bin/$exe"
  install -m644 "$app/$id.desktop" "$prefix/share/applications/$id.desktop"
  install -m644 "$app/$id.metainfo.xml" "$prefix/share/metainfo/$id.metainfo.xml"
  install -m644 "$app/$id.png" "$prefix/share/icons/hicolor/256x256/apps/$id.png"
}

case "$format" in
  deb)
    root="$work/root"
    install_prefix "$root/usr"
    # What the executable and libmpv link, as the packages of this system name them (Ubuntu
    # 24.04: GTK 4.14, which the app needs); libmpv's own libraries come with it.
    # (Its own libraries come from no package: --ignore-missing-info.)
    mkdir -p "$work/debian" "$root/DEBIAN"
    printf 'Source: %s\n\nPackage: %s\nArchitecture: any\n' "$name" "$name" > "$work/debian/control"
    depends=$(cd "$work" && dpkg-shlibdeps -O --ignore-missing-info -l"$root/usr/lib/$id/lib" \
      "$root/usr/lib/$id/$exe" "$root/usr/lib/$id"/lib/*.so.* \
      | sed -n 's/^shlibs:Depends=//p')
    [ -n "$depends" ] || { echo "dpkg-shlibdeps found no dependencies" >&2; exit 1; }
    cat > "$root/DEBIAN/control" <<EOF
Package: $name
Version: $version
Architecture: $arch_deb
Maintainer: Remux <noreply@github.com>
Installed-Size: $(du -sk "$root/usr" | cut -f1)
Depends: $depends
Section: video
Priority: optional
Homepage: https://github.com/lostb1t/remux-client
Description: Jellyfin client
 Remux plays your Jellyfin library, with mpv as its video player.
EOF
    dpkg-deb --root-owner-group --build "$root" "$out/remux-linux.deb"
    dpkg-deb --info "$out/remux-linux.deb"
    ;;

  appimage)
    appdir="$work/Remux.AppDir"
    install_prefix "$appdir/usr"
    cp "$app/$id.desktop" "$app/$id.png" "$appdir/"
    ln -s "$id.png" "$appdir/.DirIcon"
    cat > "$appdir/AppRun" <<EOF
#!/bin/sh
HERE="\$(dirname "\$(readlink -f "\$0")")"
exec "\$HERE/usr/lib/$id/$exe" "\$@"
EOF
    chmod 755 "$appdir/AppRun"
    tool="$work/appimagetool"
    curl -fsSL -o "$tool" \
      "https://github.com/AppImage/appimagetool/releases/download/$appimagetool_version/appimagetool-$arch.AppImage"
    chmod +x "$tool"
    # Runs without FUSE, as on a CI runner. The AppImage runs on the system's GTK 4, as the
    # .tar.gz does.
    APPIMAGE_EXTRACT_AND_RUN=1 ARCH=$arch "$tool" --no-appstream "$appdir" "$out/remux-linux.AppImage"
    ;;

  flatpak)
    src="$work/src"
    cp -a "$app" "$src"
    manifest="$work/$id.yml"
    cat > "$manifest" <<EOF
id: $id
runtime: org.gnome.Platform
runtime-version: '$gnome'
sdk: org.gnome.Sdk
command: $exe
finish-args:
  - --share=ipc
  - --socket=wayland
  - --socket=x11
  - --device=all
  - --share=network
  - --socket=pulseaudio
modules:
  - name: remux
    buildsystem: simple
    build-commands:
      - mkdir -p /app/lib/$id /app/bin
      - cp -a . /app/lib/$id/
      - rm -f /app/lib/$id/$id.desktop /app/lib/$id/$id.png /app/lib/$id/$id.metainfo.xml
      - ln -s ../lib/$id/$exe /app/bin/$exe
      - install -Dm644 $id.desktop /app/share/applications/$id.desktop
      - install -Dm644 $id.metainfo.xml /app/share/metainfo/$id.metainfo.xml
      - install -Dm644 $id.png /app/share/icons/hicolor/256x256/apps/$id.png
    sources:
      - type: dir
        path: $src
EOF
    flatpak --user remote-add --if-not-exists flathub https://dl.flathub.org/repo/flathub.flatpakrepo
    flatpak-builder --user --install-deps-from=flathub --force-clean --disable-rofiles-fuse \
      --repo="$work/repo" "$work/build" "$manifest"
    flatpak build-bundle --runtime-repo=https://dl.flathub.org/repo/flathub.flatpakrepo \
      "$work/repo" "$out/remux-linux.flatpak" "$id"
    ;;

  *)
    echo "usage: $0 deb|appimage|flatpak path/to/Remux out-dir version" >&2
    exit 2
    ;;
esac
ls -la "$out"
