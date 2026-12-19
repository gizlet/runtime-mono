# gizlet/runtime-mono

Shared **Mono 6.14.1** (.NET Framework 4.x / 4.7.2 BCL + Facades) and **FNA native libraries** (`libFNA3D.so.0`, `libFAudio.so.0`, `libtheorafile.so`) ARM64 runtime for Gizlet OS — usable directly as a Schema 3 `runner` (via `bin/launch`) or mounted as a shared runtime for legacy PortMaster ports.

Built with **Bazel + `@gizlet_os`** as a Schema 3 `kind = "runtime"` package (`io.gizlet.runtime-mono`) sharing Gizlet OS `Runtime 1` (`libc6`, `ld-linux-aarch64.so.1`, `zlib1g`, Mesa EGL/GLES/GBM/DRM, ALSA, and `libSDL2-2.0.so.0`).

Invariants for contributors (runner contract, environment, forbidden libraries, PortMaster layout): [AGENTS.md](AGENTS.md). Cross-repo runtime guide: [runtimes.md](https://github.com/gizlet/skill/blob/main/skills/gizlet-dev/references/runtimes.md).

## Direct Runner Usage

Mono and FNA games can target `io.gizlet.runtime-mono` directly in `gizlet.toml` without `runtime-pm`:

```toml
[[packages]]
runner = "github.com/gizlet/runtime-mono"
entry = "Game.exe"
args = ["--gptk=controls.gptk"]
```

- **Entry binary**: `bin/launch` (static `aarch64-unknown-linux-musl` binary placed alongside `runtime.sqfs` inside the `.gzl`).
- **Runner protocol**: `bin/launch run --dir=<dir> --entry=<relpath> --save=<save_dir> [-- [--gptk=<relpath>] [--desktop-gl] <app_args...>]`. Runner options are accepted before `--` and as leading options after `--` (stopping at a second `--` or the first unrecognized flag).
- **Default launch**: runs `bin/mono` (keeping the symlink path so Mono auto-relocates to `<runner_root>/etc/mono/config` and `<runner_root>/lib/mono/4.5`) via Runtime 1 (`bin/gizlet-run`, falling back to `lib/ld-linux-aarch64.so.1 --library-path <rt1>/lib:<runner_root>/lib[:<existing>]`), prepending `<runner_root>/lib` to `LD_LIBRARY_PATH`.
- **`--desktop-gl`**: opt-in Wayland desktop OpenGL mode (see below). Apps that pass `--desktop-gl` must declare `runtimes = ["github.com/gizlet/runtime-westonpack"]` in their own `gizlet.toml` (`runtime-mono` itself does not depend on `runtime-westonpack`).
- **`--gptk=<relpath>`**: optionally spawns Runtime 1's `bin/gptokeyb2 mono-sgen -c <file>` (resolving `<relpath>` inside `--dir`, or `GIZLET_APP_DIR` if separate, and preloading `lib/libinterpose.aarch64.so` on `gptokeyb2` only), forwarding `SIGTERM`/`SIGINT`/`SIGHUP` and cleanly terminating `gptokeyb2` when Mono exits.
- **Legacy PortMaster compatibility**: `mount_names` (`mono-6.12.0.122-aarch64.squashfs`, `mono-6.12.squashfs`, `mono.squashfs`) and the `runtime.sqfs` layout are kept stable for existing `io.gizlet.runtime-pm` ports. `runtime-pm` is frozen; new ports use the direct runner or a native launcher ([porting guide](https://github.com/gizlet/skill/blob/main/skills/gizlet-dev/references/porting.md)).

## Contents of `runtime.sqfs`

- **Mono runtime** (Debian `forky` `6.14.1+ds2-3`, from the snapshot pinned in gizlet/os `runtime/packages.json`):
  - `bin/mono` (symlink to `mono-sgen`), `bin/mono-sgen`, `bin/mono-hang-watchdog`
  - `lib/libMonoPosixHelper.so`, `lib/libMonoSupportW.so`, `lib/libmono-btls-shared.so`, `lib/libmono-native.so.0`
  - `lib/mono/4.5/mscorlib.dll`, standard .NET 4.x / 4.7.2 BCL assemblies (`lib/mono/4.5/`, `lib/mono/gac/`), and `lib/mono/4.5/Facades/` (`netstandard.dll`, `System.Runtime.dll`, etc.)
  - `etc/mono/config` mapping `SDL2.dll` / `SDL2` -> `libSDL2-2.0.so.0`, `FNA3D.dll` / `FNA3D` -> `libFNA3D.so.0`, `FAudio.dll` / `FAudio` -> `libFAudio.so.0`, `libtheorafile` / `libtheorafile.dll` -> `libtheorafile.so`
- **FNA native libraries** (compiled from upstream source inside the pinned `forky` sysroot against `Runtime 1` SDL2 `2.32.10` ABI):
  - `lib/libFNA3D.so.0` (`FNA3D 26.12` + `MojoShader`, OpenGL/GLES driver, `-DBUILD_SDL3=OFF`)
  - `lib/libFAudio.so.0` (`FAudio 26.12`, XNA_Song + SDL2 backend, `-DBUILD_SDL3=OFF`)
  - `lib/libtheorafile.so` (`Theorafile`, ARM64 NEON intrinsics)
- **Mount aliases**: `mono-6.12.0.122-aarch64.squashfs`, `mono-6.12.squashfs`, `mono.squashfs`
- **`bin/SdlDesktop.exe`**: the desktop-OpenGL launcher (see below), compiled against the bundled BCL.
- **No duplicate system libraries**: glibc, `libstdc++`/`libgcc_s`, Mesa/GLVND, ALSA, SDL and zlib come from Runtime 1; `engine/package_mono.sh` fails the build if any are bundled (full list in [AGENTS.md](AGENTS.md)).

## SDL2 desktop OpenGL on Wayland

Some managed games ask SDL2 for an OpenGL window without selecting a profile. On a GLES-default SDL2 build an engine that expects desktop framebuffer extensions may then fail during graphics initialization.

With the direct runner, pass `--desktop-gl` in the app's `args` and declare `runtimes = ["github.com/gizlet/runtime-westonpack"]` on the app package:

```toml
[[packages]]
runner = "github.com/gizlet/runtime-mono"
runtimes = ["github.com/gizlet/runtime-westonpack"]
entry = "Game.exe"
args = ["--desktop-gl"]
```

`bin/launch` resolves `io.gizlet.runtime-westonpack` from `GIZLET_RUNTIMES_JSON` (by id, else by a `weston*` mount name, falling back to `/run/gizlet/mnt/io.gizlet.runtime-westonpack`), verifies `<runner_root>/bin/SdlDesktop.exe`, sets `WESTON_DISABLE_XWAYLAND=1` (when unset/empty), `SDL_VIDEODRIVER=wayland`, `SDL_VIDEO_GL_DRIVER`, `SDL_VIDEO_EGL_DRIVER`, and `WRAPPED_LIBRARY_PATH`, and executes `westonwrap.sh drm gl kiosk system` wrapping Mono and `bin/SdlDesktop.exe`.

Existing `runtime-pm` ports (legacy only; new ports must not depend on `runtime-pm`) can invoke the bundled `bin/SdlDesktop.exe` with Mono in an existing Wayland session that has desktop GL and EGL. For example, with the PM environment already set up and the working directory set to the game directory:

```sh
mono=/run/pm/runtimes/mono.squashfs
weston=/run/pm/runtimes/weston_pkg_0.2.squashfs
export WESTON_DISABLE_XWAYLAND=1 SDL_VIDEODRIVER=wayland
export SDL_VIDEO_GL_DRIVER="$weston/usr/lib/aarch64-linux-gnu/libGL.so.1"
export SDL_VIDEO_EGL_DRIVER="$GIZLET_RUNTIME_1/lib/libEGL.so.1"
export LD_LIBRARY_PATH="$GIZLET_RUNTIME_1/lib:$mono/lib:$LD_LIBRARY_PATH"
exec "$weston/westonwrap.sh" drm gl kiosk system \
    "$mono/bin/mono" "$mono/bin/SdlDesktop.exe" ./Game.exe "one argument"
```

Such a port declares `runtime-mono` and `runtime-westonpack`. `SdlDesktop.exe` initializes SDL2 video on the calling thread and sets the default profile mask to zero before executing the target in its own application domain. It keeps the working directory, sets the assembly directory and configuration file for that domain, passes the remaining arguments to the target's Main method and returns its exit code. Process-level command-line inspection still sees the launcher. Engines that reset SDL2 video or GL attributes can overwrite the selection. Plain Mono, explicit GLES apps and native KMSDRM apps do not need `SdlDesktop.exe`. No private copy of SDL2 or change to a game's DLL mapping is needed.

## Local development & CI

```sh
./scripts/dev.sh build      # Build bin/launch (static musl), FNA3D/FAudio/Theorafile (forky arm64 sysroot), and runtime.sqfs
./scripts/dev.sh test       # Lint scripts, run packaging & Rust unit tests, and run krun_vm_test under UID 20001
./scripts/dev.sh package    # Build bin/launch + runtime.sqfs and package dist/io.gizlet.runtime-mono-<version>-aarch64-unknown-linux-gnu-lite.gzl
./scripts/dev.sh smoke      # Verify .gzl checksums, bin/launch, Schema 3 manifest, and re-run krun_vm_test
./scripts/dev.sh sources    # Generate dist/sources/*-NOTICE.md and *-source.tar
./scripts/ci.sh             # Full CI pipeline
```

On Apple Silicon macOS, Bazel runs guest build and test steps inside `libkrun`; on ARM64 Linux (`ubuntu-24.04-arm`), the same targets run inside Linux namespaces.
