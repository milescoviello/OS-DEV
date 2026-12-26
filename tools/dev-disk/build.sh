#!/bin/sh
# Makes a disk image to develop this system on itself: build.sh IMAGE PUBLIC_KEY [SIZE]
# Needs Docker. Whoever has the private half of the key can log in as root, and nobody else.
set -e
[ $# -ge 2 ] || { sed -n '2,3s/^# //p' "$0"; exit 2; }
here=$(cd "$(dirname "$0")" && pwd)
image=$(realpath "$1") key=$(cat "$2") size=${3:-8G}
rust=$(sed -n 's/^channel = "\(.*\)"/\1/p' "$here/../../rust-toolchain.toml")
docker build -q --build-arg RUST="$rust" -t osdev-dev "$here" >/dev/null
container=$(docker create osdev-dev)
trap 'docker rm "$container" >/dev/null' EXIT
: > "$image"
docker export "$container" | docker run --rm -i -e KEY="$key" -e SIZE="$size" -v "$image:/disk.img" osdev-dev sh -ec '
    mkdir /root-of-disk && cd /root-of-disk && tar -xf - --exclude=.dockerenv --exclude="dev/*" --exclude="proc/*" --exclude="sys/*"
    echo osdev > etc/hostname
    printf "127.0.0.1\tlocalhost osdev\n" > etc/hosts
    printf "%s\n" "$KEY" > root/.ssh/authorized_keys && chmod 600 root/.ssh/authorized_keys
    dropbearkey -t ed25519 -f etc/dropbear/host_key 2>/dev/null | grep ^ssh-ed25519
    git clone -q https://github.com/milescoviello/OS-DEV src/OS-DEV
    mke2fs -F -q -b 4096 -O ^resize_inode,^dir_index,^ext_attr,^has_journal,^extent -d . /disk.img "$SIZE"'
du -h "$image"
