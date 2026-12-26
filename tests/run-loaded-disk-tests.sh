#!/bin/sh
set -e
. "$(dirname "$0")/guest.sh"

boot "nodisk nonetdemo" 60 "launching the desktop" -m 512M -initrd "$DISK"
expect "mounted FAT32 volume \(an image from the boot loader\)" "the boot volume is the image, not the drive"
expect "FAT32 disk read by our own driver" "its files are there"
expect_no "PANIC|unhandled (interrupt|excep)" "nothing went wrong"

boot "nodisk nonetdemo" 60 "launching the desktop" -m 512M
expect "no FAT32 disk found" "without an image, nodisk leaves the drive alone"

command -v mke2fs >/dev/null 2>&1 || { echo "SKIP: a Linux image (mke2fs not found)"; finish "disks from the boot loader"; }
LINUX=$(mktemp /tmp/osdev_linux.XXXXXX.img)
trap 'code=$?; stop; rm -f "$LOG" "$LINUX"; exit $code' EXIT
mke2fs -F -q -b 4096 -O ^resize_inode,^dir_index,^ext_attr,^has_journal,^extent -d disk "$LINUX" 128M
boot "nodisk nonetdemo" 60 "launching the desktop" -m 1G -initrd "$DISK,$LINUX"
expect "ext2 volume mounted \(read-write\) as /disk2" "the second image is /disk2"
expect "1023 MiB RAM" "all of the memory is counted"
finish "disks from the boot loader"
