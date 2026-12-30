#!/bin/sh
set -e
. "$(dirname "$0")/guest.sh"
TOOLS="losetup mount umount mke2fs e2fsck debugfs"
for tool in $TOOLS; do command -v $tool >/dev/null 2>&1 || skip "$tool not found"; done
[ -x build/lxroot/lxprobes ] || skip "build/lxroot/lxprobes is missing"
"$QEMU" -cpu help | grep -qE "^(x86)? +max " || skip "this QEMU has no -cpu max"

FILES=$(mktemp -d /tmp/osdev_loop.XXXXXX)
trap 'code=$?; stop; rm -f "$LOG"; rm -rf "$FILES"; exit $code' EXIT
mkdir "$FILES/root"
for tool in bash cat cp cmp dd ls mkdir reboot rm sleep sync tr true truncate $TOOLS; do
    tools/stage-linux-tool.sh "$FILES/root" "$tool" "$(command -v $tool)" >/dev/null
done
cat > "$FILES/root/loop.sh" <<'SH'
export PATH=/usr/bin:/usr/sbin
say() { echo "[loop] $*"; }
mkdir -p /mnt /other /images
truncate -s 16M /images/one && mke2fs -q -F /images/one
read -t 2 < /dev/tty; say "attached to $(losetup -f --show /images/one)"
say "listed as $(losetup -n -O NAME,BACK-FILE,RO -l | tr -s ' ')"
losetup /dev/loop0 /images/one 2>/dev/null || say "it is taken"
mount /dev/loop0 /mnt && mkdir /mnt/folder && cp /usr/bin/bash /mnt/folder/copy
cmp /usr/bin/bash /mnt/folder/copy && say "a file is in the image"
losetup -d /dev/loop0; say "a detached one stays while it is mounted: $(ls /mnt)"
umount /mnt; say "attached after that: '$(losetup -a)'"
e2fsck -fn /images/one >/dev/null 2>&1 && say "the image has no damage"

mount -o loop,ro /images/one /mnt && cmp /usr/bin/bash /mnt/folder/copy && say "mounted by its name"
: 2>/dev/null > /mnt/new || say "only to read"
umount /mnt; say "attached after that: '$(losetup -a)'"

truncate -s 24M /images/parts
printf '\x00\x00\x02\x00\x83\x00\x00\x00\x00\x08\x00\x00\x00\x40\x00\x00' |
    dd of=/images/parts bs=1 seek=446 conv=notrunc 2>/dev/null
printf '\x55\xaa' | dd of=/images/parts bs=1 seek=510 conv=notrunc 2>/dev/null
losetup -P /dev/loop3 /images/parts && mke2fs -q -F /dev/loop3p1 && mount /dev/loop3p1 /mnt
echo "in a partition" > /mnt/file; umount /mnt; losetup -d /dev/loop3
mount -o loop,offset=1048576,sizelimit=8388608 /images/parts /mnt; say "found $(cat /mnt/file)"; umount /mnt

lxprobes lxloop
truncate -s 16M /dev/shm/image && mke2fs -q -F /dev/shm/image
mount -o loop /dev/shm/image /mnt && mount -o loop /images/one /other
for writer in 1 2 3 4; do
    for place in /mnt /other /images; do
        for number in {1..30}; do cp /usr/bin/true $place/$writer-$number && rm $place/$writer-$number; done &
    done
done
wait; say "all writers are done: $(ls /mnt /other/folder | tr -s '\n' ' ')"
umount /mnt; e2fsck -fn /dev/shm/image >/dev/null 2>&1 && say "the one in memory has no damage"
truncate -s 4M /other/inner && losetup /dev/loop5 /other/inner 2>/dev/null || say "an image in an image is refused"
while :; do echo more >> /other/growing; done &
sleep 1; say "restarting"; reboot -f
SH
tools/stage-linux-tool.sh "$FILES/root" lxprobes "$PWD/build/lxroot/lxprobes" >/dev/null
mke2fs -F -q -b 4096 -L work -O ^resize_inode,^dir_index,^ext_attr,^has_journal,^extent -d "$FILES/root" "$FILES/disk.img" 512M
boot "nodisk nonetdemo lxout root=work run=/usr/bin/bash,/loop.sh" 90 "\[loop\] restarting" -cpu max -m 1G -action shutdown=poweroff \
    -initrd "$DISK" -device qemu-xhci,id=usb -device usb-storage,bus=usb.0,drive=stick \
    -drive id=stick,file="$FILES/disk.img",format=raw,if=none,snapshot=off
expect "\[loop\] attached to /dev/loop0" "a file becomes a disk"
expect "\[loop\] listed as /dev/loop0 /images/one 0" "...in the list, with its file"
expect "\[loop\] it is taken" "...once"
expect "\[loop\] a file is in the image" "its volume keeps files"
expect "\[loop\] a detached one stays while it is mounted: .*folder" "a mounted one is detached later"
expect "\[loop\] attached after that: ''" "...when it is not mounted any more"
expect "\[loop\] the image has no damage" "e2fsck finds no damage in the file"
expect "\[loop\] mounted by its name" "mount attaches a file by itself"
expect "\[loop\] only to read" "...and only to read it when asked to"
expect "\[loop\] found in a partition" "an image can have partitions, and be a part of a file"
expect_probes LXLOOP
expect "\[loop\] all writers are done: /mnt: lost.found /other/folder: copy" "twelve programs change three volumes at once, two of them in images"
expect "\[loop\] the one in memory has no damage" "...one of which is in memory"
expect "\[loop\] an image in an image is refused" "an image in an image is refused"
left=100
while readlink "/proc/$guest/exe" >/dev/null && [ $left -gt 0 ]; do left=$((left - 1)); sleep 0.2; done
[ $left -gt 0 ] || { echo "  FAIL: the machine does not restart"; failed=1; }
stop
debugfs -R "dump /images/one $FILES/one" "$FILES/disk.img" 2>/dev/null
for volume in disk.img one; do
    if e2fsck -fn "$FILES/$volume" > "$FILES/check" 2>&1; then
        echo "  ok: a restart in the middle of changes leaves no damage in $volume"
    else
        echo "  FAIL: $volume is damaged"; cat "$FILES/check"; failed=1
    fi
done
finish "disks in files"
