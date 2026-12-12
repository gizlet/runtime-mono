#!/bin/sh
# Compiles engine/smoke_app.cs into a real .NET 4.x/4.7.2 CIL executable
# (MonoFnaSmoke.exe) using the pinned Debian forky Mono compiler (mcs)
# unpacked into a temporary directory (so forky-sysroot never carries /usr/lib/mono).
set -eu

out=$1
stage=/tmp/mono-compiler
mkdir -p "$stage"

for deb in /in/debs/*.deb; do
    dpkg-deb -x "$deb" "$stage"
done

export LD_LIBRARY_PATH="$stage/usr/lib:${LD_LIBRARY_PATH:-}"
export MONO_CFG_DIR="$stage/etc"
export MONO_PATH="$stage/usr/lib/mono/4.5:$stage/usr/lib/mono/4.5/Facades"

"$stage/usr/bin/mono-sgen" "$stage/usr/lib/mono/4.5/mcs.exe" \
    -sdk:4.7.2 \
    -lib:"$stage/usr/lib/mono/4.5/Facades" \
    -target:exe \
    -deterministic \
    -r:System.dll \
    -r:System.Core.dll \
    -r:System.IO.Compression.dll \
    -r:System.Numerics.dll \
    -r:System.Xml.dll \
    -r:System.Xml.Linq.dll \
    -r:System.Runtime.InteropServices.RuntimeInformation.dll \
    -out:/tmp/MonoFnaSmoke.exe \
    /in/smoke_app.cs

mkdir -p "$(dirname "/out/$out")"
install -m 0644 /tmp/MonoFnaSmoke.exe "/out/$out"
