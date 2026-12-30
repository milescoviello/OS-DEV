#!/bin/sh
set -e
. "$(dirname "$0")/guest.sh"
for tool in mke2fs e2fsck sfdisk; do command -v $tool >/dev/null 2>&1 || skip "$tool not found"; done
[ -x build/lxroot/lxprobes ] || skip "build/lxroot/lxprobes is missing"
"$QEMU" -cpu help | grep -qE "^(x86)? +max " || skip "this QEMU has no -cpu max"

FILES=$(mktemp -d /tmp/osdev_root.XXXXXX)
trap 'code=$?; stop; rm -f "$LOG"; rm -rf "$FILES"; exit $code' EXIT
mkdir "$FILES/root"
tools/stage-linux-tool.sh "$FILES/root" bash >/dev/null
tools/stage-linux-tool.sh "$FILES/root" lxprobes "$PWD/build/lxroot/lxprobes" >/dev/null
tools/stage-linux-tool.sh "$FILES/root" sync >/dev/null
tools/stage-linux-tool.sh "$FILES/root" mke2fs >/dev/null
tools/stage-linux-tool.sh "$FILES/root" e2fsck >/dev/null
cat > "$FILES/root/mark.sh" <<'SH'
marks=0 wrong=0 count=0
while read -r mark; do marks=$((marks + 1)); done < /marks
while read -r number; do [ "$number" = $count ] || wrong=$((wrong + 1)); count=$((count + 1)); done < /numbers
echo "[mark] start $marks, $count numbers, $wrong wrong"
[ $count -gt 0 ] || while [ $count -lt 60000 ]; do echo $count; count=$((count + 1)); done > /numbers
echo started >> /marks
[ $marks -ge 3 ] || /usr/bin/lxprobes lxcold
SH
touch "$FILES/root/marks" "$FILES/root/numbers"
cp "$KERNEL" "$FILES/root/next.elf"
FEATURES=^resize_inode,^dir_index,^ext_attr,^has_journal,^extent
mke2fs -F -q -b 4096 -O $FEATURES -L work -d "$FILES/root" "$FILES/volume.img" 256M
mke2fs -F -q -b 4096 -O $FEATURES -L other "$FILES/other.img" 16M
truncate -s 512M "$FILES/stick.img"
printf 'label: dos\nstart=2048, size=32768, type=83\nstart=34816, type=83\n' | sfdisk -q "$FILES/stick.img"
dd if="$FILES/other.img" of="$FILES/stick.img" bs=1M seek=1 conv=notrunc status=none
dd if="$FILES/volume.img" of="$FILES/stick.img" bs=1M seek=17 conv=notrunc status=none

for bus in qemu-xhci usb-ehci qemu-xhci; do
    boot "nodisk nonetdemo lxdesktop lxout root=work run=/usr/bin/bash,/mark.sh" 60 "launching the desktop" \
        -cpu max -m 1G -initrd "$DISK" -device $bus,id=usb \
        -drive id=stick,file="$FILES/stick.img",format=raw,if=none,snapshot=off -device usb-storage,bus=usb.0,drive=stick
    expect "\[mount\] disk2 = the volume work" "$bus: the root is the volume with that name"
    expect "\[mount\] disk4 = blockdev . \(usb-.hci\) at LBA 2048" "$bus: the volume before it gets a later number"
    left=100
    until grep -aq "guest exited" "$LOG" || [ $left -eq 0 ]; do left=$((left - 1)); sleep 0.2; done
    expect_probes LXCOLD
    # What programs write goes to the disk within two seconds.
    sleep 3
    grep -a "^\[mark\]" "$LOG" | tr -d '\r' >> "$FILES/seen"
done
SLOW="$FILES/slow.img"
cp "$FILES/stick.img" "$SLOW"
boot "nodisk nonetdemo lxout root=work run=/usr/bin/lxprobes,lxbusydisk" 60 "^LXBUSYDISK: ([0-9]+ FAILED|ALL)" \
    -cpu max -m 1G -initrd "$DISK" -device qemu-xhci,id=usb -device usb-storage,bus=usb.0,drive=stick \
    -drive id=stick,file="$SLOW",format=raw,if=none,throttling.bps-write=15000000
expect_probes LXBUSYDISK
stop
rm "$SLOW"
truncate -s 64M "$FILES/blank.img"
boot "nodisk nonetdemo lxout root=work run=/usr/bin/lxprobes,lxdisk,/dev/vda" 60 "^LXDISK: ([0-9]+ FAILED|ALL)" \
    -cpu max -m 1G -initrd "$DISK" -device qemu-xhci,id=usb -device usb-storage,bus=usb.0,drive=stick \
    -drive id=stick,file="$FILES/stick.img",format=raw,if=none -drive file="$FILES/blank.img",format=raw,if=virtio
expect_probes LXDISK
boot "nodisk nonetdemo lxout root=work run=/usr/bin/lxprobes,lxrestart,/next.elf" 90 "LXRESTART: .*restarting after 3 starts" \
    -cpu max -m 1G -action shutdown=poweroff -initrd "$DISK" -device qemu-xhci,id=usb -device usb-storage,bus=usb.0,drive=stick \
    -drive id=stick,file="$FILES/stick.img",format=raw,if=none,snapshot=off
left=50
while readlink "/proc/$guest/exe" >/dev/null && [ $left -gt 0 ]; do left=$((left - 1)); sleep 0.2; done
[ $left -gt 0 ] || { echo "  FAIL: a program could not restart the machine"; failed=1; }
stop
for place in "NVMe:-device nvme,serial=root,drive=stick" "an SD card:-device sdhci-pci -device sd-card,drive=stick"; do
    # shellcheck disable=SC2086
    boot "nodisk nonetdemo lxdesktop lxout root=work run=/usr/bin/bash,/mark.sh" 60 "\[mark\] start" \
        -cpu max -m 1G -initrd "$DISK" -drive id=stick,file="$FILES/stick.img",format=raw,if=none ${place#*:}
    expect "\[mark\] start 3, 60000 numbers, 0 wrong" "${place%%:*}: the same root there"
done
if printf '[mark] start %s\n' "0, 0 numbers, 0 wrong" "1, 60000 numbers, 0 wrong" "2, 60000 numbers, 0 wrong" |
    cmp -s - "$FILES/seen"; then
    echo "  ok: files are there after a restart"
else
    echo "  FAIL: the files after a restart"; cat "$FILES/seen"; failed=1
fi
dd if="$FILES/stick.img" of="$FILES/volume.img" bs=1M skip=17 status=none
if e2fsck -fn "$FILES/volume.img" > "$FILES/check" 2>&1; then
    echo "  ok: the volume has no damage, also after restarts in the middle of changes"
else
    echo "  FAIL: the volume is damaged"; cat "$FILES/check"; failed=1
fi

boot "nodisk nonetdemo root=nowhere" 60 "launching the desktop" -m 1G -initrd "$DISK"
expect "\[mount\] no volume has the name nowhere" "a name that is not there is said"
finish "a root on a USB disk, NVMe and an SD card"
