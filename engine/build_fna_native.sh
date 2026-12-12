#!/bin/sh
# Compiles FNA3D (with MojoShader), FAudio, and Theorafile for ARM64 inside the
# Debian forky (20261208T000000Z) sysroot, dynamically linking Runtime 1's
# SDL2 2.32.10 ABI (zero bundled SDL2/Mesa/ALSA/libc).
set -eu

out=$1
cpus=$(nproc 2>/dev/null || echo 4)

mkdir -p /tmp/sdl2 /tmp/fna3d /tmp/faudio /tmp/theorafile \
    /tmp/stage/lib /tmp/stage/doc/fna3d /tmp/stage/doc/mojoshader \
    /tmp/stage/doc/faudio /tmp/stage/doc/theorafile

tar -xzf /in/sdl2-dev.tar.gz -C /tmp/sdl2
[ -e /tmp/sdl2/lib/libSDL2-2.0.so.0 ] || { echo "SDL2 shared library missing" >&2; exit 1; }
ln -sf libSDL2-2.0.so.0 /tmp/sdl2/lib/libSDL2.so

# --- 1. FNA3D + MojoShader (OpenGL/GLES driver, SDL2 ABI) ---
tar -xzf /in/fna3d.tar.gz -C /tmp/fna3d --strip-components=1
rm -rf /tmp/fna3d/MojoShader
mkdir -p /tmp/fna3d/MojoShader
tar -xzf /in/mojoshader.tar.gz -C /tmp/fna3d/MojoShader --strip-components=1

cmake -S /tmp/fna3d -B /tmp/build-fna3d -G Ninja \
    -DCMAKE_BUILD_TYPE=Release \
    -DCMAKE_C_COMPILER=gcc \
    -DCMAKE_C_FLAGS='-ffile-prefix-map=/tmp/fna3d/=fna3d/' \
    -DCMAKE_SHARED_LINKER_FLAGS='-Wl,--as-needed' \
    -DCMAKE_SKIP_RPATH=ON \
    -DBUILD_SHARED_LIBS=ON \
    -DBUILD_SDL3=OFF \
    -DTRACING_SUPPORT=OFF \
    -DSDL2_INCLUDE_DIRS=/tmp/sdl2/include/SDL2 \
    -DSDL2_LIBRARIES=/tmp/sdl2/lib/libSDL2-2.0.so.0 > /tmp/fna3d-cmake.log 2>&1 || {
    tail -n 80 /tmp/fna3d-cmake.log >&2
    exit 1
}
cmake --build /tmp/build-fna3d --parallel "$cpus" > /tmp/fna3d-build.log 2>&1 || {
    tail -n 80 /tmp/fna3d-build.log >&2
    exit 1
}

fna3d_lib=$(find /tmp/build-fna3d -maxdepth 1 -type f -name 'libFNA3D.so.*' | head -n 1)
[ -f "$fna3d_lib" ] || { echo "libFNA3D.so.* missing" >&2; ls -la /tmp/build-fna3d >&2; exit 1; }
fna3d_base=$(basename "$fna3d_lib")
strip --strip-unneeded -o "/tmp/stage/lib/$fna3d_base" "$fna3d_lib"
chmod 0755 "/tmp/stage/lib/$fna3d_base"
ln -s "$fna3d_base" /tmp/stage/lib/libFNA3D.so.0
ln -s libFNA3D.so.0 /tmp/stage/lib/libFNA3D.so

# --- 2. FAudio (XNA_Song + SDL2 backend) ---
tar -xzf /in/faudio.tar.gz -C /tmp/faudio --strip-components=1

cmake -S /tmp/faudio -B /tmp/build-faudio -G Ninja \
    -DCMAKE_BUILD_TYPE=Release \
    -DCMAKE_C_COMPILER=gcc \
    -DCMAKE_C_FLAGS='-ffile-prefix-map=/tmp/faudio/=faudio/' \
    -DCMAKE_SHARED_LINKER_FLAGS='-Wl,--as-needed' \
    -DCMAKE_SKIP_RPATH=ON \
    -DBUILD_SHARED_LIBS=ON \
    -DBUILD_SDL3=OFF \
    -DBUILD_UTILS=OFF \
    -DBUILD_TESTS=OFF \
    -DXNASONG=ON \
    -DSDL2_INCLUDE_DIRS=/tmp/sdl2/include/SDL2 \
    -DSDL2_LIBRARIES=/tmp/sdl2/lib/libSDL2-2.0.so.0 > /tmp/faudio-cmake.log 2>&1 || {
    tail -n 80 /tmp/faudio-cmake.log >&2
    exit 1
}
cmake --build /tmp/build-faudio --parallel "$cpus" > /tmp/faudio-build.log 2>&1 || {
    tail -n 80 /tmp/faudio-build.log >&2
    exit 1
}

faudio_lib=$(find /tmp/build-faudio -maxdepth 1 -type f -name 'libFAudio.so.*' | head -n 1)
[ -f "$faudio_lib" ] || { echo "libFAudio.so.* missing" >&2; ls -la /tmp/build-faudio >&2; exit 1; }
faudio_base=$(basename "$faudio_lib")
strip --strip-unneeded -o "/tmp/stage/lib/$faudio_base" "$faudio_lib"
chmod 0755 "/tmp/stage/lib/$faudio_base"
ln -s "$faudio_base" /tmp/stage/lib/libFAudio.so.0
ln -s libFAudio.so.0 /tmp/stage/lib/libFAudio.so

# --- 3. Theorafile (ARM64 NEON intrinsics) ---
tar -xzf /in/theorafile.tar.gz -C /tmp/theorafile --strip-components=1
rm -f /tmp/theorafile/libtheorafile.a /tmp/theorafile/libtheorafile.so

(
    cd /tmp/theorafile
    make lib \
        CC=gcc \
        CFLAGS='-O3 -fPIC -ffile-prefix-map=/tmp/theorafile/=theorafile/' \
        LDFLAGS='-Wl,-soname,libtheorafile.so -Wl,--as-needed'
) > /tmp/theorafile-build.log 2>&1 || {
    tail -n 80 /tmp/theorafile-build.log >&2
    exit 1
}
[ -f /tmp/theorafile/libtheorafile.so ] || { echo "libtheorafile.so missing" >&2; exit 1; }
strip --strip-unneeded -o /tmp/stage/lib/libtheorafile.so /tmp/theorafile/libtheorafile.so
chmod 0755 /tmp/stage/lib/libtheorafile.so
ln -s libtheorafile.so /tmp/stage/lib/libtheorafile.so.0

# --- Verify ELF architecture, SONAME, DT_NEEDED, and zero RPATH/RUNPATH ---
check_lib() {
    lib=$1
    expected_soname=$2
    real=$(readlink -f "$lib")
    readelf -h "$real" | grep -q 'Machine:.*AArch64' || { echo "$lib is not AArch64" >&2; exit 1; }
    dyn=$(readelf -dW "$real")
    actual_soname=$(printf '%s\n' "$dyn" | sed -n 's/.*(SONAME).*\[\(.*\)\]/\1/p')
    [ "$actual_soname" = "$expected_soname" ] || {
        echo "expected SONAME $expected_soname for $lib, got $actual_soname" >&2
        exit 1
    }
    if printf '%s\n' "$dyn" | grep -qE '\((RPATH|RUNPATH)\)'; then
        echo "unexpected RPATH/RUNPATH in $lib" >&2
        printf '%s\n' "$dyn" | grep -E '\((RPATH|RUNPATH)\)' >&2
        exit 1
    fi
    needed=$(printf '%s\n' "$dyn" | sed -n 's/.*(NEEDED).*\[\(.*\)\]/\1/p' | sort | tr '\n' ' ')
    echo "$(basename "$real") DT_NEEDED: $needed"
    for dep in $needed; do
        case "$dep" in
        libc.so.6|libm.so.6|libdl.so.2|libpthread.so.0|librt.so.1|ld-linux-aarch64.so.1|libSDL2-2.0.so.0) ;;
        *) echo "unexpected DT_NEEDED $dep in $lib" >&2; exit 1 ;;
        esac
    done
}

check_lib /tmp/stage/lib/libFNA3D.so.0 libFNA3D.so.0
check_lib /tmp/stage/lib/libFAudio.so.0 libFAudio.so.0
check_lib /tmp/stage/lib/libtheorafile.so libtheorafile.so

# --- Collect upstream licenses ---
install -m 0644 /tmp/fna3d/LICENSE /tmp/stage/doc/fna3d/copyright
install -m 0644 /tmp/fna3d/MojoShader/LICENSE.txt /tmp/stage/doc/mojoshader/copyright
install -m 0644 /tmp/faudio/LICENSE /tmp/stage/doc/faudio/copyright
install -m 0644 /tmp/theorafile/licenses/LICENSE /tmp/stage/doc/theorafile/copyright
install -m 0644 /tmp/theorafile/licenses/libogg.LICENSE /tmp/stage/doc/theorafile/libogg.LICENSE
install -m 0644 /tmp/theorafile/licenses/libvorbis.LICENSE /tmp/stage/doc/theorafile/libvorbis.LICENSE
install -m 0644 /tmp/theorafile/licenses/libtheora.LICENSE /tmp/stage/doc/theorafile/libtheora.LICENSE

mkdir -p "$(dirname "/out/$out")"
tar --sort=name --owner=0 --group=0 --numeric-owner \
    --mtime="@$SOURCE_DATE_EPOCH" -I 'gzip -n' \
    -cf "/out/$out" -C /tmp/stage .
