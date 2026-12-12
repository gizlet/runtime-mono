#!/bin/sh
# CI entry: runs unit tests, Bazel build & smoke tests inside the forky VM/namespace,
# packages Schema 3 .gzl, verifies CHECKSUMS & manifest, and generates NOTICE + source tarball.
set -eu

project=$(CDPATH='' cd -- "$(dirname -- "$0")/.." && pwd)
cd "$project"

./scripts/dev.sh test
./scripts/dev.sh package
./scripts/dev.sh smoke
./scripts/dev.sh sources

ls -lh "$project/dist" "$project/dist/sources"
