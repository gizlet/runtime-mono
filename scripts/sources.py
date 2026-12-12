#!/usr/bin/env python3
"""Collects pinned FNA3D, MojoShader, FAudio, Theorafile, SDL2, Debian Mono/ABI sources, and packaging files into dist/sources/."""

from concurrent.futures import ThreadPoolExecutor
import hashlib
import json
import lzma
from pathlib import Path
import shutil
import subprocess
import sys
import tarfile
from tempfile import TemporaryDirectory
import time
import tomllib
from urllib.error import HTTPError, URLError
from urllib.request import Request, urlopen

from notice import parse_upstream


DEBIAN_ABI_PKGS = (
    "libc6-dev",
    "zlib1g-dev",
    "libasound2-dev",
    "libdrm-dev",
    "libegl-dev",
    "libgles-dev",
    "libwayland-dev",
    "libudev-dev",
)

DEBIAN_MONO_PKGS = (
    "mono-runtime",
    "mono-libraries",
    "mono-devel",
)


def fields(index: str):
    for paragraph in index.split("\n\n"):
        record: dict[str, str] = {}
        key = ""
        for line in paragraph.splitlines():
            if line.startswith((" ", "\t")) and key:
                record[key] += "\n" + line.strip()
            elif ":" in line:
                key, value = line.split(":", 1)
                record[key] = value.strip()
        if record:
            yield record


def read_bytes(url: str) -> bytes:
    last_err: Exception | None = None
    for attempt in range(6):
        try:
            req = Request(url, headers={"User-Agent": "gizlet-runtime-mono-sources/1.0"})
            with urlopen(req, timeout=120) as response:
                return response.read()
        except (HTTPError, URLError, TimeoutError) as err:
            last_err = err
            time.sleep(min(2**attempt, 20))
    raise RuntimeError(f"Failed fetching {url}: {last_err}")


def fetch_verified(url: str, sha256: str, destination: Path, cache_dir: Path | None = None) -> None:
    if cache_dir is not None:
        cache_dir.mkdir(parents=True, exist_ok=True)
        cached = cache_dir / destination.name
        if cached.is_file():
            with cached.open("rb") as stream:
                if hashlib.file_digest(stream, "sha256").hexdigest() == sha256:
                    shutil.copy2(cached, destination)
                    return

    last_err: Exception | None = None
    for attempt in range(6):
        try:
            req = Request(url, headers={"User-Agent": "gizlet-runtime-mono-sources/1.0"})
            part = destination.with_suffix(destination.suffix + ".part")
            with urlopen(req, timeout=300) as response, part.open("wb") as stream:
                shutil.copyfileobj(response, stream)
            with part.open("rb") as stream:
                got = hashlib.file_digest(stream, "sha256").hexdigest()
            if got != sha256:
                part.unlink(missing_ok=True)
                raise ValueError(f"SHA-256 mismatch for {url}: expected {sha256}, got {got}")
            part.rename(destination)
            if cache_dir is not None:
                shutil.copy2(destination, cache_dir / destination.name)
            return
        except (HTTPError, URLError, TimeoutError) as err:
            last_err = err
            time.sleep(min(2**attempt, 20))
    raise RuntimeError(f"Failed fetching {url}: {last_err}")


def collect_debian_sources(
    lock_specs: list[tuple[Path, tuple[str, ...]]],
    dest_dir: Path,
    cache_dir: Path,
) -> list[str]:
    snapshot = None
    suite_name = None
    wanted: dict[str, str] = {}
    for lock_path, pkg_names in lock_specs:
        lock = json.loads(lock_path.read_text(encoding="utf-8"))
        if snapshot is None:
            snapshot = lock["snapshot"]
            suite_name = lock["suite"]
        elif lock["snapshot"] != snapshot or lock["suite"] != suite_name:
            raise ValueError(f"Mismatched snapshot/suite in {lock_path}")
        found = {
            item["name"]: item["version"]
            for item in lock["packages"]
            if item["name"] in pkg_names
        }
        missing_lock = set(pkg_names) - set(found)
        if missing_lock:
            raise ValueError(f"Packages missing from {lock_path}: {sorted(missing_lock)}")
        wanted.update(found)

    base = f"https://snapshot.debian.org/archive/debian/{snapshot}/"
    suite = f"{base}dists/{suite_name}/main/"

    binary_index = fields(lzma.decompress(read_bytes(suite + "binary-arm64/Packages.xz")).decode())
    source_versions: set[tuple[str, str]] = set()
    matched: set[str] = set()
    for entry in binary_index:
        package = entry["Package"]
        version = entry["Version"]
        if wanted.get(package) != version:
            continue
        matched.add(package)
        source, _, override = entry.get("Source", package).partition(" ")
        source_versions.add((source, override.strip("()") or version))
    if missing := set(wanted) - matched:
        raise ValueError(f"Missing binary packages in pinned index: {sorted(missing)}")

    source_index = fields(lzma.decompress(read_bytes(suite + "source/Sources.xz")).decode())
    downloads: dict[str, str] = {}
    resolved_list: list[str] = []
    remaining = set(source_versions)
    for entry in source_index:
        key = (entry["Package"], entry["Version"])
        if key not in remaining:
            continue
        remaining.remove(key)
        resolved_list.append(f"{key[0]}={key[1]}")
        for line in entry["Checksums-Sha256"].splitlines():
            if line:
                checksum, _, filename = line.split()
                downloads[f"{entry['Directory']}/{filename}"] = checksum
    if remaining:
        raise ValueError(f"Missing Debian source packages in pinned index: {sorted(remaining)}")

    with ThreadPoolExecutor(max_workers=4) as workers:
        tasks = [
            workers.submit(fetch_verified, base + path, checksum, dest_dir / Path(path).name, cache_dir)
            for path, checksum in sorted(downloads.items())
        ]
        for task in tasks:
            task.result()

    return sorted(resolved_list)


def main() -> None:
    project = Path(__file__).resolve().parent.parent
    dist_sources = project / "dist/sources"
    dist_sources.mkdir(parents=True, exist_ok=True)
    cache_dir = project / ".cache/sources"

    spec = tomllib.loads((project / "gizlet.toml").read_text(encoding="utf-8"))
    pkg_id = spec["id"]
    version = spec["version"]
    up = parse_upstream(project / "engine/upstream.bzl")

    notice_path = dist_sources / f"{pkg_id}-{version}-NOTICE.md"
    subprocess.run(
        [sys.executable, str(project / "scripts/notice.py"), str(project), version, str(notice_path)],
        check=True,
    )

    with TemporaryDirectory() as tmp:
        stage = Path(tmp)
        upstream_dir = stage / "upstream"
        debian_dir = stage / "debian"
        packaging_dir = stage / "packaging"
        upstream_dir.mkdir()
        debian_dir.mkdir()

        for prefix in ("FNA3D", "MOJOSHADER", "FAUDIO", "THEORAFILE", "SDL2"):
            fetch_verified(
                up[f"{prefix}_URL"],
                up[f"{prefix}_SHA256"],
                upstream_dir / up[f"{prefix}_ARCHIVE"],
                cache_dir,
            )

        resolved_debian = collect_debian_sources(
            [
                (project / "debian/forky-mono/packages.lock.json", DEBIAN_MONO_PKGS),
                (project / "debian/forky-build/packages.lock.json", DEBIAN_ABI_PKGS),
            ],
            debian_dir,
            cache_dir,
        )
        (stage / "sources.list").write_text("\n".join(resolved_debian) + "\n", encoding="utf-8")

        shutil.copytree(
            project,
            packaging_dir,
            ignore=shutil.ignore_patterns(".git", "dist", "bazel-*", ".cache", "__pycache__", "*.pyc", "*.gzl", "*.sqfs"),
        )

        out_tar = dist_sources / f"{pkg_id}-{version}-source.tar"
        with tarfile.open(out_tar, "w") as archive:
            for entry in sorted(stage.iterdir()):
                archive.add(entry, arcname=entry.name)

    print(f"Generated {notice_path} and {out_tar}")


if __name__ == "__main__":
    main()
