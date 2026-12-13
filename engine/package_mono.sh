#!/bin/sh
# Assembles the deterministic Mono 6.14.1 + FNA native ARM64 runtime.sqfs
# from pinned Debian forky (20261208T000000Z) Mono packages and our compiled
# FNA3D / FAudio / Theorafile libraries, with zero duplicate Runtime 1 libraries.
set -eu

out=$1
root=/tmp/runtime-root
payload=/tmp/payload
deb_rt=/tmp/deb-mono-runtime
deb_libs=/tmp/deb-mono-libraries
deb_dev=/tmp/deb-mono-devel

mkdir -p "$root/bin" "$root/lib/mono/4.5/Facades" "$root/etc" \
    "$root/share/mono-2.0/mono/cil" "$root/usr/bin" \
    "$root/usr/share/doc/mono" \
    "$payload" "$deb_rt" "$deb_libs" "$deb_dev"

# --- 1. Unpack pinned Debian forky Mono packages ---
for deb in /in/debs/*.deb; do
    case "${deb##*/}" in
    mono-runtime*.deb)    dpkg-deb -x "$deb" "$deb_rt" ;;
    mono-libraries*.deb)  dpkg-deb -x "$deb" "$deb_libs" ;;
    mono-devel*.deb)      dpkg-deb -x "$deb" "$deb_dev" ;;
    *) echo "ERROR: unexpected deb in forky_mono: $deb" >&2; exit 1 ;;
    esac
done

[ -x "$deb_rt/usr/bin/mono-sgen" ] || { echo "mono-sgen missing from mono-runtime deb" >&2; exit 1; }
[ -f "$deb_libs/usr/lib/mono/4.5/mscorlib.dll" ] || { echo "mscorlib.dll missing from mono-libraries deb" >&2; exit 1; }
[ -d "$deb_dev/usr/lib/mono/4.5/Facades" ] || { echo "4.5/Facades missing from mono-devel deb" >&2; exit 1; }

# Runtime binaries
install -m 0755 "$deb_rt/usr/bin/mono-sgen" "$root/bin/mono-sgen"
ln -s mono-sgen "$root/bin/mono"
install -m 0755 "$deb_rt/usr/bin/mono-hang-watchdog" "$root/bin/mono-hang-watchdog"
ln -s ../../bin/mono "$root/usr/bin/mono"
ln -s ../../bin/mono-sgen "$root/usr/bin/mono-sgen"

# Mono native helper libraries (all link only libc/libm/libz/ld-linux from Runtime 1)
for lib in \
    libMonoPosixHelper.so \
    libMonoSupportW.so \
    libmono-btls-shared.so \
    libmono-native.so.0.0.0; do
    install -m 0755 "$deb_rt/usr/lib/$lib" "$root/lib/$lib"
done
ln -s libmono-native.so.0.0.0 "$root/lib/libmono-native.so.0"
ln -s libmono-native.so.0 "$root/lib/libmono-native.so"

# Core BCL (mscorlib + standard net4.x / net4.7.2 assemblies + GAC)
cp -a "$deb_libs/usr/lib/mono/4.5/." "$root/lib/mono/4.5/"
cp -a "$deb_libs/usr/lib/mono/gac" "$root/lib/mono/gac"

# .NET 4.7.2 / netstandard2.0 Facade forwarding assemblies (omit .mdb debug files)
for dll in "$deb_dev/usr/lib/mono/4.5/Facades"/*.dll; do
    [ -f "$dll" ] || continue
    install -m 0644 "$dll" "$root/lib/mono/4.5/Facades/$(basename "$dll")"
done

# Mono configuration & CIL opcode metadata
cp -a "$deb_rt/etc/mono" "$root/etc/mono"
install -m 0644 "$deb_rt/usr/share/mono-2.0/mono/cil/cil-opcodes.xml" "$root/share/mono-2.0/mono/cil/cil-opcodes.xml"
install -m 0644 "$deb_rt/usr/share/doc/mono-runtime/copyright" "$root/usr/share/doc/mono/copyright"

# Build the opt-in desktop profile launcher against the exact BCL we ship.
# Leave the compiler and reference assemblies in the build VM.
LD_LIBRARY_PATH="$root/lib" MONO_CFG_DIR="$root/etc" \
    "$root/bin/mono" "$deb_dev/usr/lib/mono/4.5/mcs.exe" \
    -noconfig -nostdlib -deterministic -optimize+ \
    -r:"$root/lib/mono/4.5/mscorlib.dll" -r:"$root/lib/mono/4.5/System.dll" \
    -out:"$root/bin/SdlDesktop.exe" /in/SdlDesktop.cs
chmod 0644 "$root/bin/SdlDesktop.exe"

# --- 2. Install compiled FNA native libraries & licenses ---
tar -xzf /in/payload.tar.gz -C "$payload"
cp -a "$payload/lib/." "$root/lib/"
cp -a "$payload/doc/." "$root/usr/share/doc/"

for notice in /in/notices/*; do
    [ -f "$notice" ] || continue
    pkg=${notice##*/}
    mkdir -p "$root/usr/share/doc/$pkg"
    install -m 0644 "$notice" "$root/usr/share/doc/$pkg/copyright"
done

# --- 3. Configure etc/mono/config dllmaps for Runtime 1 SDL2 + FNA native libs ---
python3 - "$root/etc/mono/config" <<'PY'
import sys
import xml.etree.ElementTree as ET
from pathlib import Path

cfg = Path(sys.argv[1])
text = cfg.read_text(encoding="utf-8")
marker = "</configuration>"
if marker not in text:
    raise SystemExit(f"{cfg}: missing {marker}")

fna_maps = """\t<!-- Gizlet OS Runtime 1 + FNA native library mappings -->
\t<dllmap dll="SDL2.dll" target="libSDL2-2.0.so.0" os="!windows"/>
\t<dllmap dll="SDL2" target="libSDL2-2.0.so.0" os="!windows"/>
\t<dllmap dll="FNA3D.dll" target="libFNA3D.so.0" os="!windows"/>
\t<dllmap dll="FNA3D" target="libFNA3D.so.0" os="!windows"/>
\t<dllmap dll="FAudio.dll" target="libFAudio.so.0" os="!windows"/>
\t<dllmap dll="FAudio" target="libFAudio.so.0" os="!windows"/>
\t<dllmap dll="libtheorafile" target="libtheorafile.so" os="!windows"/>
\t<dllmap dll="libtheorafile.dll" target="libtheorafile.so" os="!windows"/>
"""

updated = text.replace(marker, fna_maps + marker, 1)
ET.fromstring(updated)
cfg.write_text(updated, encoding="utf-8")
PY

# --- 4. Invariant assertions ---
# Assert zero forbidden system libraries are bundled in runtime.sqfs.
forbidden=$(find "$root" \( -type f -o -type l \) \( \
    -name 'libc.so*' -o -name 'ld-linux-aarch64.so*' -o \
    -name 'libm.so*' -o -name 'libmvec.so*' -o -name 'libpthread.so*' -o \
    -name 'libdl.so*' -o -name 'librt.so*' -o -name 'libresolv.so*' -o \
    -name 'libstdc++*' -o -name 'libgcc_s*' -o \
    -name 'libEGL*' -o -name 'libGLES*' -o -name 'libGLX*' -o \
    -name 'libOpenGL*' -o -name 'libGLdispatch*' -o -name 'libglvnd*' -o \
    -name 'libgbm*' -o -name 'libdrm*' -o -name 'libgallium*' -o \
    -name 'libglapi*' -o -name 'libLLVM*' -o \
    -name 'libasound*' -o -name 'libSDL2*' -o -name 'libSDL3*' -o -name 'libSDL*' -o \
    -name 'libz.so*' -o -name 'libzstd*' -o -name 'libudev*' \
\) -o -type d -name 'dri' -o -type d -name 'gconv' -o -type d -name 'alsa-lib')
if [ -n "$forbidden" ]; then
    echo "ERROR: forbidden system libraries present in runtime.sqfs:" >&2
    echo "$forbidden" >&2
    exit 1
fi

abs_links=$(find "$root" -type l -lname '/*')
[ -z "$abs_links" ] || { echo "ERROR: absolute symlinks in runtime.sqfs: $abs_links" >&2; exit 1; }

# Check zero broken symlinks
broken_links=$(find "$root" -type l ! -exec test -e {} \; -print)
[ -z "$broken_links" ] || { echo "ERROR: broken symlinks in runtime.sqfs: $broken_links" >&2; exit 1; }

# Verify all ELF binaries & shared libraries are AArch64 with zero RPATH/RUNPATH.
for elf in \
    "$root/bin/mono-sgen" \
    "$root/bin/mono-hang-watchdog" \
    "$root/lib/libMonoPosixHelper.so" \
    "$root/lib/libMonoSupportW.so" \
    "$root/lib/libmono-btls-shared.so" \
    "$root/lib/libmono-native.so.0.0.0" \
    "$root/lib/libFNA3D.so.0" \
    "$root/lib/libFAudio.so.0" \
    "$root/lib/libtheorafile.so"; do
    real=$(readlink -f "$elf")
    readelf -h "$real" | grep -q 'Machine:.*AArch64' || { echo "ERROR: $elf is not AArch64" >&2; exit 1; }
    if readelf -dW "$real" | grep -qE '\((RPATH|RUNPATH)\)'; then
        echo "ERROR: unexpected RPATH/RUNPATH in $elf:" >&2
        readelf -dW "$real" | grep -E '\((RPATH|RUNPATH)\)' >&2
        exit 1
    fi
done

epoch=$SOURCE_DATE_EPOCH
find "$root" -exec touch -h -d "@$epoch" {} +
unset SOURCE_DATE_EPOCH
mkdir -p "$(dirname "/out/$out")"
mksquashfs "$root" "/out/$out" -comp zstd -noappend -no-xattrs -all-root \
    -all-time "$epoch" -mkfs-time "$epoch" -no-progress -quiet
