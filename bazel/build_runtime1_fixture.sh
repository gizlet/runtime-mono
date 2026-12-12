#!/bin/sh
# Assembles a Runtime 1 test fixture tarball from locked forky Runtime 1 .deb
# packages and the Runtime 1-matched libSDL2-2.0.so.0.
set -eu

out=$1
unpack=/tmp/rt1-unpack
rt1=/tmp/rt1
mkdir -p "$unpack" "$rt1/lib" "$rt1/share/glvnd/egl_vendor.d" "$rt1/share/alsa"

for deb in /in/debs/*.deb; do
    dpkg-deb -x "$deb" "$unpack"
done

for dir in "$unpack/usr/lib/aarch64-linux-gnu" "$unpack/lib/aarch64-linux-gnu"; do
    if [ -d "$dir" ]; then
        cp -a "$dir/." "$rt1/lib/"
    fi
done
rm -rf "$rt1/lib/pkgconfig"

if [ -d "$unpack/usr/share/glvnd/egl_vendor.d" ]; then
    cp "$unpack"/usr/share/glvnd/egl_vendor.d/*.json "$rt1/share/glvnd/egl_vendor.d/"
fi
if [ -d "$unpack/usr/share/alsa" ]; then
    cp -a "$unpack/usr/share/alsa/." "$rt1/share/alsa/"
fi

if [ ! -e "$rt1/lib/ld-linux-aarch64.so.1" ]; then
    for cand in "$unpack/lib/ld-linux-aarch64.so.1" "$unpack/usr/lib/ld-linux-aarch64.so.1"; do
        if [ -e "$cand" ]; then
            cp -a "$cand" "$rt1/lib/ld-linux-aarch64.so.1"
            break
        fi
    done
fi
[ -e "$rt1/lib/ld-linux-aarch64.so.1" ] || { echo "Runtime 1 fixture lacks ld-linux-aarch64.so.1" >&2; exit 1; }

install -m 0755 /in/libSDL2-2.0.so.0 "$rt1/lib/libSDL2-2.0.so.0"
ln -sf libSDL2-2.0.so.0 "$rt1/lib/libSDL2.so"

mkdir -p "$(dirname "/out/$out")"
tar --sort=name --owner=0 --group=0 --numeric-owner \
    --mtime="@$SOURCE_DATE_EPOCH" -I 'gzip -n' \
    -cf "/out/$out" -C "$rt1" .
