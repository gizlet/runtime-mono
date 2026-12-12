#!/usr/bin/env python3
"""Writes NOTICE.md for io.gizlet.runtime-mono from gizlet.toml, engine/upstream.bzl, and Debian locks."""

import json
import re
import sys
import tomllib
from pathlib import Path


def parse_upstream(path: Path) -> dict[str, str]:
    text = path.read_text(encoding="utf-8")
    out: dict[str, str] = {}
    for key in (
        "FNA3D_VERSION",
        "FNA3D_COMMIT",
        "FNA3D_ARCHIVE",
        "FNA3D_SHA256",
        "MOJOSHADER_VERSION",
        "MOJOSHADER_COMMIT",
        "MOJOSHADER_ARCHIVE",
        "MOJOSHADER_SHA256",
        "FAUDIO_VERSION",
        "FAUDIO_COMMIT",
        "FAUDIO_ARCHIVE",
        "FAUDIO_SHA256",
        "THEORAFILE_VERSION",
        "THEORAFILE_COMMIT",
        "THEORAFILE_ARCHIVE",
        "THEORAFILE_SHA256",
        "SDL2_VERSION",
        "SDL2_ARCHIVE",
        "SDL2_SHA256",
    ):
        match = re.search(rf'^{key}\s*=\s*"([^"]+)"', text, re.M)
        if not match:
            raise ValueError(f"{path}: missing {key}")
        out[key] = match.group(1)
    out["FNA3D_URL"] = f"https://github.com/FNA-XNA/FNA3D/archive/{out['FNA3D_COMMIT']}.tar.gz"
    out["MOJOSHADER_URL"] = f"https://github.com/icculus/mojoshader/archive/{out['MOJOSHADER_COMMIT']}.tar.gz"
    out["FAUDIO_URL"] = f"https://github.com/FNA-XNA/FAudio/archive/{out['FAUDIO_COMMIT']}.tar.gz"
    out["THEORAFILE_URL"] = f"https://github.com/FNA-XNA/Theorafile/archive/{out['THEORAFILE_COMMIT']}.tar.gz"
    out["SDL2_URL"] = f"https://github.com/libsdl-org/SDL/releases/download/release-{out['SDL2_VERSION']}/{out['SDL2_ARCHIVE']}"
    return out


def main() -> None:
    if len(sys.argv) != 4:
        sys.exit(f"usage: {sys.argv[0]} PROJECT_DIR VERSION OUTPUT_MD")

    project = Path(sys.argv[1]).resolve()
    version = sys.argv[2]
    output = Path(sys.argv[3])

    spec = tomllib.loads((project / "gizlet.toml").read_text(encoding="utf-8"))
    up = parse_upstream(project / "engine/upstream.bzl")
    build_lock = json.loads((project / "debian/forky-build/packages.lock.json").read_text(encoding="utf-8"))
    mono_lock = json.loads((project / "debian/forky-mono/packages.lock.json").read_text(encoding="utf-8"))
    rt1_lock = json.loads((project / "debian/runtime1/packages.lock.json").read_text(encoding="utf-8"))

    pkg = spec["packages"][0]
    mount_names = ", ".join(f"`{name}`" for name in pkg.get("mount_names", []))
    release = f"https://github.com/gizlet/runtime-mono/releases/tag/v{version}"

    abi_pkgs = [
        p for p in build_lock["packages"]
        if p["name"] in (
            "libc6-dev",
            "libasound2-dev",
            "libdrm-dev",
            "libegl-dev",
            "libgles-dev",
            "libudev-dev",
            "libwayland-dev",
            "zlib1g-dev",
        )
    ]

    lines = [
        f"# {spec['name']} ({spec['id']}) {version}: notices",
        "",
        f"This package provides the Gizlet Schema 3 shared runtime `{spec['id']}`",
        f"(mount aliases: {mount_names}), assembled for `aarch64-unknown-linux-gnu` inside",
        f"Debian `{build_lock['suite']}` snapshot `{build_lock['snapshot']}`",
        f"(`https://snapshot.debian.org/archive/debian/{build_lock['snapshot']}/`).",
        "",
        "## Runtime 1 alignment & excluded libraries",
        "",
        "`runtime.sqfs` ships the Mono 6.14.1 ARM64 runtime, .NET 4.x / 4.7.2 BCL and",
        "Facade assemblies, `etc/mono/config` `<dllmap>` mappings, compiled FNA native",
        "libraries (`libFNA3D.so.0`, `libFAudio.so.0`, `libtheorafile.so`), and copyright",
        "notices. It excludes `libc6`, `ld-linux-aarch64.so.1`, `libstdc++6`, `libgcc_s`,",
        "`zlib1g`, Mesa (`libEGL*`, `libGLES*`, `libgbm*`, `libdrm*`, `dri/*`), ALSA",
        "(`libasound*`), and `libSDL2*`, reusing Gizlet OS `Runtime 1` at run time.",
        "Full license texts are also embedded inside `runtime.sqfs` under `/usr/share/doc/`.",
        "",
        "## Bundled Mono runtime & BCL (Debian forky)",
        "",
        "Packaged from Debian `forky` (`20261208T000000Z`) source package `mono`",
        "(MIT / Expat, Apache-2.0, MPL-1.1, Ms-PL, GPL-2+, BSD-3-Clause, OpenSSL/BoringSSL;",
        "see `/usr/share/doc/mono/copyright` inside `runtime.sqfs` for the complete per-file",
        "copyright inventory):",
        "",
        "| Package | Version |",
        "| --- | --- |",
    ]
    for p in mono_lock["packages"]:
        lines.append(f"| {p['name']} | {p['version']} |")

    lines += [
        "",
        "## Upstream compiled FNA native components",
        "",
        f"- **FNA3D** (`{up['FNA3D_VERSION']}`, commit `{up['FNA3D_COMMIT'][:12]}`): zlib License",
        f"  - Source: `{up['FNA3D_URL']}`",
        f"  - SHA-256: `{up['FNA3D_SHA256']}`",
        f"- **MojoShader** (commit `{up['MOJOSHADER_COMMIT'][:12]}`): zlib License",
        f"  - Source: `{up['MOJOSHADER_URL']}`",
        f"  - SHA-256: `{up['MOJOSHADER_SHA256']}`",
        f"- **FAudio** (`{up['FAUDIO_VERSION']}`, commit `{up['FAUDIO_COMMIT'][:12]}`): zlib License",
        f"  - Source: `{up['FAUDIO_URL']}`",
        f"  - SHA-256: `{up['FAUDIO_SHA256']}`",
        f"- **Theorafile** (commit `{up['THEORAFILE_COMMIT'][:12]}`): zlib License (embeds BSD-3-Clause libogg, libvorbis, libtheora)",
        f"  - Source: `{up['THEORAFILE_URL']}`",
        f"  - SHA-256: `{up['THEORAFILE_SHA256']}`",
        f"- **SDL2 ABI headers** (`{up['SDL2_VERSION']}`): zlib License (dynamically links Runtime 1 `libSDL2-2.0.so.0`)",
        f"  - Source: `{up['SDL2_URL']}`",
        f"  - SHA-256: `{up['SDL2_SHA256']}`",
        "- **Gizlet packaging & Bazel rules**: MIT License (`https://github.com/gizlet/runtime-mono`)",
        "",
        "## Corresponding source",
        "",
        f"The corresponding source archive is attached to {release} as",
        f"`{spec['id']}-{version}-source.tar`, containing the pinned upstream FNA/SDL2",
        "tarballs, the pinned Debian `mono` and sysroot ABI source packages listed below,",
        "and this repository's Bazel rules and build scripts.",
        "",
        "### Pinned Debian ABI packages (corresponding sources included in `-source.tar`)",
        "",
        "| Package | Version |",
        "| --- | --- |",
    ]
    for p in abi_pkgs:
        lines.append(f"| {p['name']} | {p['version']} |")

    lines += [
        "",
        "### Runtime 1 ABI baseline packages (not bundled in `runtime.sqfs`)",
        "",
        "| Package | Version |",
        "| --- | --- |",
    ]
    for p in rt1_lock["packages"]:
        if p["name"] in ("libc6", "libasound2t64", "libdrm2", "libegl1", "libegl-mesa0", "libgbm1", "libgles2", "libstdc++6", "libwayland-client0", "zlib1g"):
            lines.append(f"| {p['name']} | {p['version']} |")

    output.parent.mkdir(parents=True, exist_ok=True)
    output.write_text("\n".join(lines) + "\n", encoding="utf-8")


if __name__ == "__main__":
    main()
