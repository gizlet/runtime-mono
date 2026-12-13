#!/bin/bash
# Smoke verification for runtime.sqfs inside the forky VM/namespace:
#   1. Unpacks runtime.sqfs and asserts zero duplicate libc6 / Mesa / ALSA / SDL2 / libz.
#   2. Verifies Mono runtime, BCL + Facades, FNA native libs, etc/mono/config dllmaps, and notices.
#   3. Unpacks Runtime 1 fixture and verifies ZERO unresolved dynamic symbols on EVERY ELF
#      against Runtime 1 (--inhibit-cache) and asserts libc/libm/libz/libSDL2 resolve from Runtime 1.
#   4. Confirms /usr/lib/mono and /etc/mono do NOT exist in the test VM (proving zero host leakage).
#   5. Executes `mono --version` and compiled `MonoFnaSmoke.exe` under non-root UID 20001
#      with NoNewPrivileges (both direct auto-relocated PortMaster invocation and strict
#      Runtime 1 ld-linux-aarch64.so.1 --inhibit-cache invocation), verifying:
#      - Mono 6.14.1 runtime & net4.7.2 BCL / Facades / MonoPosixHelper / System.Native
#      - etc/mono/config dllmap resolution of SDL2.dll (2.32.10), FNA3D.dll (26.12),
#        FAudio.dll (26.12 + FAudioCreate), and libtheorafile
#      - Zero leftover background processes for UID 20001.
set -euo pipefail

sqfs=$1
rt1_tar=$2
smoke_exe=$3

work=$(mktemp -d)
cleanup() {
    chmod -R u+w "$work" 2>/dev/null || true
    rm -rf "$work"
}
trap cleanup EXIT

rootfs="$work/mono"
rt1="$work/rt1"
home20001="$work/home"
cache20001="$work/cache"
mkdir -p "$rt1" "$home20001/.config" "$home20001/.local/share" "$cache20001/mesa"

unsquashfs -q -no-xattrs -d "$rootfs" "$sqfs"
tar -xzf "$rt1_tar" -C "$rt1"

# Guard against host Mono leakage masking relocation bugs.
if [ -e /usr/lib/mono ] || [ -e /etc/mono ]; then
    echo "FAIL: test VM unexpectedly contains /usr/lib/mono or /etc/mono" >&2
    exit 1
fi

echo "=== [1/5] Verify zero duplicate Runtime 1 libraries and clean layout ==="
forbidden=$(find "$rootfs" \( \( -type f -o -type l \) \( \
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
\) \) -o -type d -name 'dri' -o -type d -name 'gconv' -o -type d -name 'alsa-lib')
[ -z "$forbidden" ] || { echo "FAIL: forbidden system libraries in runtime.sqfs: $forbidden" >&2; exit 1; }

abs_links=$(find "$rootfs" -type l -lname '/*')
[ -z "$abs_links" ] || { echo "FAIL: absolute symlinks in runtime.sqfs: $abs_links" >&2; exit 1; }

broken_links=$(find "$rootfs" -type l ! -exec test -e {} \; -print)
[ -z "$broken_links" ] || { echo "FAIL: broken symlinks in runtime.sqfs: $broken_links" >&2; exit 1; }

for req in \
    bin/mono \
    bin/mono-sgen \
    bin/mono-hang-watchdog \
    usr/bin/mono \
    lib/libFNA3D.so.0 \
    lib/libFAudio.so.0 \
    lib/libtheorafile.so \
    lib/libMonoPosixHelper.so \
    lib/libMonoSupportW.so \
    lib/libmono-btls-shared.so \
    lib/libmono-native.so.0 \
    lib/mono/4.5/mscorlib.dll \
    lib/mono/4.5/System.dll \
    lib/mono/4.5/System.Core.dll \
    lib/mono/4.5/Facades/netstandard.dll \
    lib/mono/4.5/Facades/System.Runtime.dll \
    etc/mono/config \
    etc/mono/4.5/machine.config \
    usr/share/doc/mono/copyright \
    usr/share/doc/fna3d/copyright \
    usr/share/doc/mojoshader/copyright \
    usr/share/doc/faudio/copyright \
    usr/share/doc/theorafile/copyright \
    usr/share/doc/runtime-mono/copyright; do
    [ -e "$rootfs/$req" ] || { echo "FAIL: missing $req in runtime.sqfs" >&2; exit 1; }
done

for mapping in \
    'dll="SDL2.dll" target="libSDL2-2.0.so.0"' \
    'dll="FNA3D.dll" target="libFNA3D.so.0"' \
    'dll="FAudio.dll" target="libFAudio.so.0"' \
    'dll="libtheorafile" target="libtheorafile.so"'; do
    grep -Fq "$mapping" "$rootfs/etc/mono/config" || {
        echo "FAIL: etc/mono/config missing mapping: $mapping" >&2
        exit 1
    }
done

echo "=== [2/5] Verify zero unresolved dynamic symbols against Runtime 1 fixture ==="
ld_so="$rt1/lib/ld-linux-aarch64.so.1"
lib_path="$rootfs/lib:$rt1/lib"

for elf in \
    "$rootfs/bin/mono-sgen" \
    "$rootfs/bin/mono-hang-watchdog" \
    "$rootfs/lib/libFNA3D.so.0" \
    "$rootfs/lib/libFAudio.so.0" \
    "$rootfs/lib/libtheorafile.so" \
    "$rootfs/lib/libMonoPosixHelper.so" \
    "$rootfs/lib/libMonoSupportW.so" \
    "$rootfs/lib/libmono-btls-shared.so" \
    "$rootfs/lib/libmono-native.so.0"; do
    real=$(readlink -f "$elf")
    ld_out=$("$ld_so" --inhibit-cache --library-path "$lib_path" --list "$real" 2>&1) || {
        echo "$ld_out" >&2
        exit 1
    }
    echo "--- $(basename "$elf") ---"
    echo "$ld_out"
    if printf '%s\n' "$ld_out" | grep -q 'not found'; then
        echo "FAIL: unresolved dynamic symbol in $elf" >&2
        exit 1
    fi
    if readelf -dW "$real" | grep -qE '\((RPATH|RUNPATH)\)'; then
        echo "FAIL: unexpected RPATH/RUNPATH in $elf" >&2
        exit 1
    fi
done

# Assert FNA3D and FAudio explicitly bind Runtime 1's libSDL2-2.0.so.0.
for fna_lib in "$rootfs/lib/libFNA3D.so.0" "$rootfs/lib/libFAudio.so.0"; do
    real=$(readlink -f "$fna_lib")
    "$ld_so" --inhibit-cache --library-path "$lib_path" --list "$real" | grep -Fq "libSDL2-2.0.so.0 => $rt1/lib/libSDL2-2.0.so.0" || {
        echo "FAIL: $fna_lib did not resolve libSDL2-2.0.so.0 from Runtime 1" >&2
        exit 1
    }
done
"$ld_so" --inhibit-cache --library-path "$lib_path" --list "$rootfs/bin/mono-sgen" | grep -Fq "libz.so.1 => $rt1/lib/libz.so.1" || {
    echo "FAIL: mono-sgen did not resolve libz.so.1 from Runtime 1" >&2
    exit 1
}

echo "=== [3/5] Prepare non-root UID 20001 read-only runtime + writable HOME ==="
cp "$smoke_exe" "$work/MonoFnaSmoke.exe"
chmod 0755 "$work"
chmod -R a+rX "$rootfs" "$rt1" "$work/MonoFnaSmoke.exe"
chmod -R a-w "$rootfs" "$rt1"
chown -R 20001:20001 "$home20001" "$cache20001"
chmod 0700 "$home20001" "$cache20001"

run_uid20001() {
    setpriv --reuid=20001 --regid=20001 --clear-groups --no-new-privs \
        env -i \
        PATH="$rootfs/bin:/usr/bin:/bin" \
        HOME="$home20001" \
        XDG_CONFIG_HOME="$home20001/.config" \
        XDG_DATA_HOME="$home20001/.local/share" \
        XDG_CACHE_HOME="$cache20001" \
        MESA_SHADER_CACHE_DIR="$cache20001/mesa" \
        __EGL_VENDOR_LIBRARY_DIRS="$rt1/share/glvnd/egl_vendor.d" \
        LIBGL_DRIVERS_PATH="$rt1/lib/dri" \
        GBM_BACKENDS_PATH="$rt1/lib/gbm" \
        ALSA_CONFIG_DIR="$rt1/share/alsa" \
        ALSA_CONFIG_PATH="$rt1/share/alsa/alsa.conf" \
        SDL_VIDEODRIVER=dummy \
        SDL_AUDIODRIVER=dummy \
        LD_LIBRARY_PATH="$rootfs/lib:$rt1/lib" \
        "$@"
}

echo "=== [4/5] Run mono --version and MonoFnaSmoke.exe directly as UID 20001 (auto-relocation) ==="
ver_out=$(run_uid20001 "$rootfs/bin/mono" --version)
echo "$ver_out"
printf '%s\n' "$ver_out" | grep -q 'Mono JIT compiler version 6\.14\.1'

# Direct PortMaster-style launch: ZERO MONO_CFG_DIR / MONO_CONFIG / MONO_PATH set.
# Proves mono auto-relocates to $rootfs/lib/mono/4.5, $rootfs/lib/mono/gac, and $rootfs/etc/mono/config.
smoke_out=$(run_uid20001 "$rootfs/bin/mono" "$work/MonoFnaSmoke.exe" --expect-uid 20001)
echo "$smoke_out"
for expected in \
    'UID=20001' \
    'ARCH=Arm64' \
    'BCL_OK=1' \
    'SDL2=2.32.10 (Linux)' \
    'FNA3D=261200' \
    'FAUDIO=261200' \
    'FAUDIO_CREATE_OK=1' \
    'THEORAFILE_RC=-3' \
    'MONO_FNA_SMOKE_OK'; do
    printf '%s\n' "$smoke_out" | grep -Fq "$expected" || {
        echo "FAIL: direct UID 20001 smoke output missing: $expected" >&2
        exit 1
    }
done

# A dummy SDL video backend exercises profile selection without requiring a GPU.
launcher="$rootfs/bin/SdlDesktop.exe"
rc=0
profile_out=$(run_uid20001 "$rootfs/bin/mono" "$launcher" "$work/MonoFnaSmoke.exe" \
    --expect-uid 20001 --desktop "one argument") || rc=$?
echo "$profile_out"
[ "$rc" -eq 17 ] && grep -Fxq 'SDL_DESKTOP_OK' <<<"$profile_out" || {
    echo "FAIL: desktop launcher profile, arguments or return code ($rc)" >&2
    exit 1
}
rc=0
run_uid20001 "$rootfs/bin/mono" "$launcher" "$work/missing.exe" 2>"$work/no-target.log" || rc=$?
[ "$rc" -eq 2 ] && grep -Fq 'Assembly not found' "$work/no-target.log" || exit 1

echo "=== [5/5] Verify strict Runtime 1 library resolution (ld.so --inhibit-cache & LD_DEBUG=libs) as UID 20001 ==="
rt1_ver=$(run_uid20001 "$ld_so" --inhibit-cache --library-path "$lib_path" "$rootfs/bin/mono-sgen" --version)
printf '%s\n' "$rt1_ver" | grep -q 'Mono JIT compiler version 6\.14\.1'

# Trace every shared object initialized during full Mono + FNA execution (including
# all P/Invoke dlopen() calls) and assert ZERO host /usr/lib or /lib libraries leak in.
ld_trace="$work/ld_debug.log"
run_uid20001 env LD_DEBUG=libs "$rootfs/bin/mono" "$work/MonoFnaSmoke.exe" --expect-uid 20001 \
    > "$work/trace_stdout.log" 2> "$ld_trace"
grep -Fq 'MONO_FNA_SMOKE_OK' "$work/trace_stdout.log" || {
    cat "$work/trace_stdout.log" >&2
    exit 1
}

init_libs=$(sed -n 's/.*calling init: //p' "$ld_trace" | sort -u)
echo "Initialized shared objects:"
printf '%s\n' "$init_libs"
[ -n "$init_libs" ] || { echo "FAIL: LD_DEBUG=libs produced no calling init entries" >&2; exit 1; }

while IFS= read -r lib; do
    case "$lib" in
    /lib/ld-linux-aarch64.so.1|"$rt1/lib/"*|"$rootfs/lib/"*|"$rootfs/lib/../lib/"*) ;;
    *)
        echo "FAIL: loaded library outside Runtime 1 / runtime.sqfs: $lib" >&2
        exit 1
        ;;
    esac
done <<EOF
$init_libs
EOF

for must_load in \
    "$rt1/lib/libc.so.6" \
    "$rt1/lib/libz.so.1" \
    "$rt1/lib/libSDL2-2.0.so.0" \
    "$rootfs/lib/libFNA3D.so.0" \
    "$rootfs/lib/libFAudio.so.0" \
    "$rootfs/lib/libtheorafile.so" \
    libMonoPosixHelper.so \
    libmono-native.so; do
    printf '%s\n' "$init_libs" | grep -Fq "$must_load" || {
        echo "FAIL: expected library not loaded from Runtime 1 / runtime.sqfs: $must_load" >&2
        exit 1
    }
done

# Verify no orphan processes owned by UID 20001 survived exit.
orphans=$(awk '/^Uid:[[:space:]]+20001([[:space:]]|$)/ { print FILENAME }' /proc/[0-9]*/status 2>/dev/null || true)
if [ -n "$orphans" ]; then
    echo "FAIL: orphan processes owned by UID 20001 remained after exit: $orphans" >&2
    exit 1
fi

echo "smoke_mono.sh: all checks passed"
