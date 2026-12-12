# Gizlet Shared Runtime Contract (Phase 2)

This repository (`gizlet/runtime-mono`) is part of the Gizlet Schema 3 `kind = "runtime"` architecture.

## Invariants
1. **Debian snapshot alignment**: Build against Debian `forky` arm64 snapshot `20261208T000000Z` (matching `gizlet/os/runtime/packages.json`).
2. **No duplicate system libraries**: NEVER bundle `libc6`, `ld-linux-aarch64.so.1`, Mesa (`libEGL*`, `libGLES*`, `libgbm*`, `libdrm*`, `dri/*`), ALSA (`libasound*`), or `libSDL2*` inside `runtime.sqfs`. All `runtime-*` packages share Gizlet OS `Runtime 1` (`GIZLET_RUNTIME_1`, default `/data/device/runtime/1`) and run via `Runtime 1/lib/ld-linux-aarch64.so.1` (or `Runtime 1/bin/gizlet-run`).
3. **Schema 3 `kind = "runtime"`**: `gizlet.toml` sets `kind = "runtime"`, `runtime = 1`, `[[packages]]` sets `rootfs = "runtime.sqfs"` (plus `entry` for runnable runners such as `runtime-bunjs`, or `mount_names` for engine/compat runtimes), and `manifest.json` emits `"schema": 3`.
4. **Non-root compatibility (`gizlet/os#180`)**: Must run cleanly under an unprivileged per-app UID (20000+) with `NoNewPrivileges` and without access to `/dev/uinput` or `CAP_SYS_ADMIN`. Never leave orphan background processes on exit.
5. **Compliance**: Ship `NOTICE.md` and `-source.tar` in `dist/sources/` for all GPL/LGPL and Debian components included in the package.
6. **Bazel + `@gizlet_os` build system**: Use **Bazel** (`MODULE.bazel` depending on `gizlet_os`, `debian_rootfs`, and `krun_action`, following `gizlet/runtime-frt`, `gizlet/runtime-retroarch`, and `gizlet/runtime-pm`) so Apple Silicon macOS (`bazel build ...` via `libkrun`) and GitHub `ubuntu-24.04-arm` CI (via Linux namespaces) execute the exact same reproducible build. Do NOT use bare `mmdebstrap` outside Bazel.
