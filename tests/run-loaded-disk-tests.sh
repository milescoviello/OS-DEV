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
trap 'code=$?; stop; rm -f "$LOG" "$LINUX" "$LINUX.packed"; exit $code' EXIT
mke2fs -F -q -b 4096 -O ^resize_inode,^dir_index,^ext_attr,^has_journal,^extent -d disk "$LINUX" 128M
boot "nodisk nonetdemo" 60 "launching the desktop" -m 1G -initrd "$DISK,$LINUX"
expect "ext2 volume mounted \(read-write\) as /disk2" "the second image is /disk2"
expect "1023 MiB RAM" "all of the memory is counted"

command -v python3 >/dev/null 2>&1 || { echo "SKIP: a packed image (python3 not found)"; finish "disks from the boot loader"; }
rm "$LINUX"
mke2fs -F -q -b 4096 -O ^resize_inode,^dir_index,^ext_attr,^has_journal,^extent -d disk "$LINUX" 4G
tools/pack-image.py "$LINUX" "$LINUX.packed"
boot "nodisk nonetdemo lxdesktop" 60 "launching the desktop" -m 1G -initrd "$DISK,$LINUX.packed"
expect "ext2 volume mounted \(read-write\) as /disk2" "an image of 4 GiB without its empty pages fits into 1 GiB"
expect "/etc/resolv.conf -> [0-9]+ bytes" "files can be written to it"
expect_no "could not (make|write)" "...all of them"
finish "disks from the boot loader"
