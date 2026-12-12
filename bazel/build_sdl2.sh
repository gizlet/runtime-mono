#!/bin/sh
# Builds SDL2 2.32.10 inside the Debian forky sysroot matching Gizlet OS Runtime 1
# options: KMSDRM + EGL/GLES2/GLES3 + Wayland client + ALSA + evdev/udev.
# Outputs:
#   - relocatable sdl2-dev.tar.gz (headers + sdl2.pc + libSDL2-2.0.so.0)
#   - stripped libSDL2-2.0.so.0 (for Runtime 1 test fixtures)
#   - sdl2.copyright
set -eu

archive=$1
dev_tar=$2
shared_lib=$3
copyright_out=$4
version=2.32.10

mkdir -p /tmp/sdl2-unpack /tmp/sdl2-stage
tar -xzf "/in/$archive" -C /tmp/sdl2-unpack
src=$(echo /tmp/sdl2-unpack/*)
[ -d "$src" ] || { echo "SDL2 archive sources missing" >&2; exit 1; }
mv "$src" /tmp/sdl2

cmake -S /tmp/sdl2 -B /tmp/build -DCMAKE_BUILD_TYPE=Release -DCMAKE_C_COMPILER=gcc \
    -DCMAKE_INSTALL_PREFIX=/usr/local \
    -DCMAKE_C_FLAGS='-ffile-prefix-map=/tmp/sdl2/=sdl2/' \
    -DCMAKE_SHARED_LINKER_FLAGS='-Wl,--as-needed' \
    -DSDL_SHARED=ON -DSDL_STATIC=OFF -DSDL_TEST=OFF -DSDL_TESTS=OFF \
    -DSDL2_DISABLE_SDL2MAIN=ON -DSDL2_DISABLE_INSTALL=OFF -DSDL2_DISABLE_UNINSTALL=ON \
    -DSDL_CCACHE=OFF -DSDL_RPATH=OFF \
    -DSDL_VIDEO=ON -DSDL_KMSDRM=ON -DSDL_KMSDRM_SHARED=ON \
    -DSDL_WAYLAND=ON -DSDL_WAYLAND_SHARED=ON -DSDL_WAYLAND_LIBDECOR=OFF -DSDL_WAYLAND_QT_TOUCH=OFF \
    -DSDL_OPENGLES=ON -DSDL_OPENGL=OFF -DSDL_VULKAN=OFF \
    -DSDL_X11=OFF -DSDL_DIRECTFB=OFF -DSDL_RPI=OFF -DSDL_VIVANTE=OFF \
    -DSDL_OFFSCREEN=OFF -DSDL_DUMMYVIDEO=ON \
    -DSDL_AUDIO=ON -DSDL_ALSA=ON -DSDL_ALSA_SHARED=ON \
    -DSDL_PULSEAUDIO=OFF -DSDL_JACK=OFF -DSDL_PIPEWIRE=OFF -DSDL_OSS=OFF \
    -DSDL_ESD=OFF -DSDL_ARTS=OFF -DSDL_NAS=OFF -DSDL_SNDIO=OFF \
    -DSDL_FUSIONSOUND=OFF -DSDL_LIBSAMPLERATE=OFF -DSDL_DISKAUDIO=OFF -DSDL_DUMMYAUDIO=ON \
    -DSDL_LIBUDEV=ON -DSDL_HIDAPI=ON -DSDL_HIDAPI_LIBUSB=OFF -DSDL_HIDAPI_JOYSTICK=ON \
    -DSDL_VIRTUAL_JOYSTICK=ON -DSDL_JOYSTICK=ON -DSDL_HAPTIC=ON -DSDL_SENSOR=ON \
    -DSDL_DBUS=OFF -DSDL_IBUS=OFF > /tmp/cmake.log || {
    tail -n 60 /tmp/cmake.log >&2
    exit 1
}
cmake --build /tmp/build --parallel 4 > /tmp/build.log 2>&1 || {
    tail -n 60 /tmp/build.log >&2
    exit 1
}
DESTDIR=/tmp/sdl2-stage cmake --install /tmp/build > /tmp/install.log 2>&1 || {
    tail -n 60 /tmp/install.log >&2
    exit 1
}

config_h=/tmp/sdl2-stage/usr/local/include/SDL2/SDL_config.h
[ -f "$config_h" ] || { echo "installed SDL_config.h missing" >&2; exit 1; }
for macro in \
    SDL_VIDEO_DRIVER_KMSDRM \
    SDL_VIDEO_DRIVER_WAYLAND \
    SDL_VIDEO_OPENGL_EGL \
    SDL_VIDEO_OPENGL_ES2 \
    SDL_VIDEO_RENDER_OGL_ES2 \
    SDL_AUDIO_DRIVER_ALSA \
    SDL_INPUT_LINUXEV \
    SDL_JOYSTICK_LINUX \
    HAVE_LIBUDEV_H; do
    grep -Eq "^#define[[:space:]]+${macro}[[:space:]]+1$" "$config_h" || {
        echo "SDL2 missing expected feature $macro" >&2
        exit 1
    }
done
for macro in \
    SDL_VIDEO_DRIVER_X11 \
    SDL_VIDEO_VULKAN \
    SDL_AUDIO_DRIVER_PULSEAUDIO \
    SDL_AUDIO_DRIVER_JACK \
    SDL_AUDIO_DRIVER_PIPEWIRE \
    SDL_AUDIO_DRIVER_OSS; do
    if grep -Eq "^#define[[:space:]]+${macro}([[:space:]]|$)" "$config_h"; then
        echo "SDL2 unexpectedly enabled $macro" >&2
        exit 1
    fi
done

soname=libSDL2-2.0.so.0
library=/tmp/build/$soname
[ -f "$library" ] || { echo "$soname missing" >&2; exit 1; }
dynamic=$(readelf -dW "$library")
actual_soname=$(printf '%s\n' "$dynamic" | sed -n 's/.*(SONAME).*\[\(.*\)\]/\1/p')
[ "$actual_soname" = "$soname" ] || { echo "expected SONAME $soname, got $actual_soname" >&2; exit 1; }
needed=$(printf '%s\n' "$dynamic" | sed -n 's/.*(NEEDED).*\[\(.*\)\]/\1/p' | sort | tr '\n' ' ')
for dep in $needed; do
    case "$dep" in
    libc.so.6|libm.so.6|libdl.so.2|libpthread.so.0|librt.so.1) ;;
    *) echo "unexpected DT_NEEDED $dep in $soname" >&2; exit 1 ;;
    esac
done

# Make sdl2.pc relocatable regardless of unpack prefix.
pc=/tmp/sdl2-stage/usr/local/lib/pkgconfig/sdl2.pc
[ -f "$pc" ] || { echo "sdl2.pc missing" >&2; exit 1; }
sed -i 's|^prefix=.*|prefix=${pcfiledir}/../..|' "$pc"
sed -i 's|-I/usr/local/include|-I${includedir}|g; s|-L/usr/local/lib|-L${libdir}|g; s|-Wl,-rpath,[^ ]*||g; s|-Wl,--enable-new-dtags||g' "$pc"

# Replace the unstripped shared library with the stripped one and verify symlinks.
mkdir -p "$(dirname "/out/$shared_lib")"
strip --strip-unneeded -o "/out/$shared_lib" "$library"
install -m 0755 "/out/$shared_lib" "/tmp/sdl2-stage/usr/local/lib/$soname"

mkdir -p "$(dirname "/out/$copyright_out")"
{
    echo "SDL2 $version ($soname), built with Gizlet OS Runtime 1 options:"
    echo
    cat /tmp/sdl2/LICENSE.txt
} > "/out/$copyright_out"

mkdir -p "$(dirname "/out/$dev_tar")"
tar --sort=name --owner=0 --group=0 --numeric-owner \
    --mtime="@$SOURCE_DATE_EPOCH" -I 'gzip -n' \
    -cf "/out/$dev_tar" -C /tmp/sdl2-stage/usr/local .
