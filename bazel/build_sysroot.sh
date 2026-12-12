#!/bin/sh
# Builds a reproducible Debian arm64 compile sysroot SquashFS from locked .deb
# packages using mmdebstrap (offline copy:// repository, zero network access).
set -eu

out=$1
suite=$2
root=/tmp/sysroot
repo=/tmp/repo

mkdir -p "$repo"
cp /in/debs/*.deb "$repo/"
(cd "$repo" && apt-ftparchive packages . > Packages)
packages=$(cd /in/debs && ls -- *.deb | sed 's/\.deb$//' | paste -sd, -)

mmdebstrap --mode=root --variant=custom --include="$packages" \
    --aptopt='Acquire::Languages "none"' \
    --dpkgopt='path-exclude=/usr/share/doc/*' --dpkgopt='path-include=/usr/share/doc/*/copyright' \
    --dpkgopt='path-exclude=/usr/share/man/*' --dpkgopt='path-exclude=/usr/share/info/*' \
    --dpkgopt='path-exclude=/usr/share/locale/*' --dpkgopt='path-include=/usr/share/locale/locale.alias' \
    --customize-hook='rm -f "$1/etc/apt/sources.list"' \
    "$suite" "$root" "deb [trusted=yes] copy://$repo ./"

# Ensure mount points for krun_action and Linux namespace execution exist and
# omit any /dev device nodes (which namespace unsquashfs cannot mknod).
rm -rf "$root/dev"
mkdir -m 0755 "$root/dev"
for dir in in out proc sys work; do
    mkdir -p "$root/$dir"
done
mkdir -p "$root/tmp"
chmod 1777 "$root/tmp"

rm -rf "$root"/var/cache/apt/* "$root"/var/lib/apt/lists/* "$root"/var/log/*
mkdir -p "$root/var/lib/apt/lists/partial" "$root/var/cache/apt/archives/partial"

epoch=$SOURCE_DATE_EPOCH
find "$root" -exec touch -h -d "@$epoch" {} +
unset SOURCE_DATE_EPOCH
mkdir -p "$(dirname "/out/$out")"
mksquashfs "$root" "/out/$out" -comp zstd -noappend -no-xattrs -all-root \
    -all-time "$epoch" -mkfs-time "$epoch" -no-progress -quiet
