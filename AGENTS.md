# runtime-mono

`io.gizlet.runtime-mono`: Mono 6.14.1 (.NET 4.x / 4.7.2 BCL + Facades), the FNA native libraries (`libFNA3D.so.0`, `libFAudio.so.0`, `libtheorafile.so`) and `bin/SdlDesktop.exe`, packaged as a Schema 3 `kind = "runtime"` package (`runtime = 1`, `rootfs = "runtime.sqfs"`). `gizlet.toml` sets `entry = "bin/launch"` so apps can use it directly as their runner, and `mount_names = ["mono-6.12.0.122-aarch64.squashfs", "mono-6.12.squashfs", "mono.squashfs"]` so PortMaster ports can mount it. It sets no `runtimes`. See `README.md` for details.

## Runner contract

`bin/launch run --dir=<dir> --entry=<relpath> --save=<save_dir> [--gptk=<relpath>] [--desktop-gl] [-- [--gptk=<relpath>] [--desktop-gl] <app_args...>]`. `bin/launch` is a static `aarch64-unknown-linux-musl` Rust binary built from `src/`.

- If `--dir` is missing it falls back to `GIZLET_PAYLOAD_ROOT`, then `GIZLET_APP_DIR`. If `--save` is missing it falls back to `GIZLET_SAVE_DIR`. `--entry` and `--gptk` must be relative POSIX paths with no `.` or `..` segments, and they must resolve to a regular file inside `--dir`. `--gptk` may also resolve inside `GIZLET_APP_DIR`.
- After `--`, runner flags are read only while they come first. Parsing stops at a second `--`, which is consumed, or at the first unknown argument. Everything after that point goes to the app unchanged.
- **Default launch:** runs `<runner_root>/bin/mono <entry> <args>` in `--dir` through `$GIZLET_RUNTIME_1/bin/gizlet-run`. If that is missing, it uses `lib/ld-linux-aarch64.so.1 --library-path <rt1>/lib:<runner_root>/lib[:…]` instead. `runner_root` is `GIZLET_RUNNER_ROOT`, or else the parent of the launcher's `bin/`. Keep the `bin/mono` symlink path rather than canonicalizing it: Mono finds `etc/mono/config` and `lib/mono/4.5` relative to that path.
- **`--desktop-gl`:** runs `/bin/sh <westonpack>/westonwrap.sh drm gl kiosk system` around Mono + `bin/SdlDesktop.exe`.
  - The westonpack root comes from `GIZLET_RUNTIMES_JSON`: first the entry with id `io.gizlet.runtime-westonpack`, otherwise one with a `weston*` mount name. If neither exists it falls back to `/run/gizlet/mnt/io.gizlet.runtime-westonpack`.
  - It sets `SDL_VIDEODRIVER=wayland`, `SDL_VIDEO_GL_DRIVER`, `SDL_VIDEO_EGL_DRIVER` and `WRAPPED_LIBRARY_PATH`, plus `WESTON_DISABLE_XWAYLAND=1` if that is unset.
  - The *app* declares `runtimes = ["github.com/gizlet/runtime-westonpack"]`. This package must not depend on westonpack.
- **`--gptk`:** before Mono starts, spawns Runtime 1's `bin/gptokeyb2 mono-sgen -c <file>`, with `lib/libinterpose.aarch64.so` in `LD_PRELOAD` for gptokeyb2 only. gptokeyb2 injects input through the inherited `GIZLET_UINPUT_SOCK`. The launcher forwards SIGTERM/SIGINT/SIGHUP to both processes. When Mono exits, it sends gptokeyb2 SIGTERM, then SIGKILL after 1 s.
- **Environment set for children:**
  - `GIZLET_RUNTIME_1`, `GIZLET_RUNNER_ROOT`, `GIZLET_SAVE_DIR`, and `GIZLET_APP_DIR` (only if unset).
  - `HOME`, `TMPDIR`, `XDG_CONFIG_HOME`, `XDG_DATA_HOME`, `XDG_CACHE_HOME` and `MESA_SHADER_CACHE_DIR`, pointing to `home`, `tmp`, `config`, `data`, `cache` and `cache/mesa` under `--save`.
  - `LD_LIBRARY_PATH` with `<runner_root>/lib` prepended.
  - `OPENSSL_MODULES`, only when the loader fallback is used.

## Invariants

- **Runtime 1 provides all system libraries.** The launcher uses `$GIZLET_RUNTIME_1`. If that is unset, it uses the first of `/run/gizlet-ota-runtime`, `/data/device/runtime/1-current` and `/data/device/runtime/1` that has `bin/gizlet-run` or the loader. FNA is built against Runtime 1's SDL2 ABI.
- **`runtime.sqfs` must not bundle system libraries or bad symlinks.** `engine/package_mono.sh` fails if it contains any of these:
  - glibc libraries (`libc`, `libm`, `libmvec`, `libpthread`, `libdl`, `librt`, `libresolv`, `ld-linux-aarch64.so*`) or `gconv/`
  - `libstdc++*` or `libgcc_s*`
  - Mesa/GLVND (`libEGL*`, `libGLES*`, `libGLX*`, `libOpenGL*`, `libGLdispatch*`, `libglvnd*`, `libgbm*`, `libdrm*`, `libgallium*`, `libglapi*`, `libLLVM*`, `dri/`)
  - ALSA (`libasound*`, `alsa-lib/`)
  - any `libSDL*`, `libz`, `libzstd`, `libudev`
  - absolute or broken symlinks

  For what Runtime 1 ships, see gizlet/os `runtime/README.md`.
- **No container, runs unprivileged.** `bin/launch` creates no namespace or container. It execs Mono through Runtime 1, or supervises Mono when `--gptk` is set, as the caller's unprivileged per-app UID. That must work with `no_new_privs`, without `CAP_SYS_ADMIN`, without direct `/dev/uinput`, with a read-only runtime, and with writes only under `--save`. No process may outlive the launcher. `engine/smoke_mono.sh` checks this by running Mono as UID 20001 under `setpriv --no-new-privs`, and it fails if any UID 20001 process is left over.
- **PortMaster compatibility.** Keep `mount_names` and the `runtime.sqfs` layout stable:
  - `bin/mono` → `mono-sgen`
  - `etc/mono/config` dllmaps that map SDL2/FNA3D/FAudio/libtheorafile to the bundled or Runtime 1 `.so` files
  - `lib/mono/4.5`

  Mono must relocate automatically with `MONO_CFG_DIR`, `MONO_CONFIG` and `MONO_PATH` all unset.
- **Debian snapshot.** The forky snapshot in `debian/{forky-build,forky-mono,runtime1}/packages.lock.json` must match gizlet/os `runtime/packages.json`. `debian/bookworm` only bootstraps the build VM.
- **Bazel builds only.** Build and test only through Bazel. `MODULE.bazel` pulls in `gizlet_os` (`debian_rootfs`, `krun_action`) and `rules_rust`. The same targets run on macOS (libkrun) and on `ubuntu-24.04-arm` CI. Never run bare `mmdebstrap`. Validate with `./scripts/ci.sh`, which runs `./scripts/dev.sh test`, `package`, `smoke` and `sources`.
- **Compliance.** The `.gzl` contains `NOTICE.md`. Releases also ship `dist/sources/<id>-<version>-NOTICE.md` and `<id>-<version>-source.tar` (`scripts/notice.py`, `scripts/sources.py`).
