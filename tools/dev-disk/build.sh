#!/bin/sh
# Makes a disk image to develop this system on itself, or a small one with only a login and tools to repair the other.
# Whoever has the private half of the key can log in as root.
set -e
[ $# -ge 2 ] || { echo "usage: $0 IMAGE PUBLIC_KEY [full|small] [SIZE], with Docker" >&2; exit 2; }
tools=$(cd "$(dirname "$0")/.." && pwd)
image=$(realpath "$1") key=$(cat "$2") kind=${3:-full} size=${4:-8G}
case $kind in full) label=osdev-root ;; *) label=osdev-small ;; esac
rust=$(sed -n 's/^channel = "\(.*\)"/\1/p' "$tools/../rust-toolchain.toml")

context=$(mktemp -d)
container=""
trap 'rm -rf "$context"; [ -z "$container" ] || docker rm "$container" >/dev/null' EXIT
cp -r "$tools/dev-disk/." "$tools/xkb" "$context"
cp "$tools/lx/osdev-firefox-prefs.js" "$context/firefox-prefs.js"
docker build -q --build-arg RUST="$rust" --target "$kind" -t "osdev-$kind" "$context" >/dev/null
container=$(docker create "osdev-$kind")
: > "$image"
docker export "$container" | docker run --rm -i -e KEY="$key" -e SIZE="$size" -e LABEL="$label" -v "$image:/disk.img" \
    "osdev-$kind" sh -ec '
    mkdir /disk && cd /disk && tar -xf - --anchored --exclude=.dockerenv --exclude="dev/*" --exclude="proc/*" --exclude="sys/*"
    echo osdev > etc/hostname
    printf "127.0.0.1\tlocalhost osdev\n" > etc/hosts
    printf "%s\n" "$KEY" > root/.ssh/authorized_keys && chmod 600 root/.ssh/authorized_keys
    dropbearkey -t ed25519 -f etc/dropbear/host_key 2>/dev/null | grep ^ssh-ed25519
    [ "$LABEL" != osdev-root ] || git clone -q https://github.com/milescoviello/OS-DEV src/OS-DEV
    mke2fs -F -q -b 4096 -O ^resize_inode,^dir_index,^ext_attr,^has_journal,^extent -L "$LABEL" -d . /disk.img "$SIZE"'
du -h "$image"
