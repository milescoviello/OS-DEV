#!/bin/sh
set -e
. "$(dirname "$0")/guest.sh"
command -v mke2fs >/dev/null 2>&1 && command -v e2fsck >/dev/null 2>&1 || skip "mke2fs or e2fsck not found"
"$QEMU" -cpu help | grep -qE "^(x86)? +max " || skip "this QEMU has no -cpu max"

FILES=$(mktemp -d /tmp/osdev_used.XXXXXX)
trap 'code=$?; stop; rm -f "$LOG"; rm -rf "$FILES"; exit $code' EXIT
mkdir "$FILES/root"
for tool in bash rm mv sync; do tools/stage-linux-tool.sh "$FILES/root" $tool /usr/bin/$tool >/dev/null; done
cat > "$FILES/root/use.sh" <<'SH'
for number in {1..20000}; do echo "line $number"; done > /large
exec 3<>/large 4>/moved
/usr/bin/rm /large && /usr/bin/mv /moved /kept && echo "to the kept file" >&4
count=0; while read -r line <&3; do count=$((count + 1)); done
echo "[use] $count lines of a deleted file"
read -r line < /kept; echo "[use] the kept file has: $line"
/usr/bin/sync
echo "[use] ready"
while :; do read -r -t 5 < /dev/tty; done
SH
mke2fs -F -q -b 4096 -O ^resize_inode,^dir_index,^ext_attr,^has_journal,^extent -L work -d "$FILES/root" "$FILES/disk.img" 64M

for start in 1 2; do
    boot "nodisk nonetdemo lxdesktop lxout root=work run=/usr/bin/bash,/use.sh" 60 "\[use\] ready" -cpu max -m 1G \
        -initrd "$DISK" -device qemu-xhci,id=usb \
        -drive id=stick,file="$FILES/disk.img",format=raw,if=none,snapshot=off -device usb-storage,bus=usb.0,drive=stick
    expect "\[use\] 20000 lines of a deleted file" "a deleted file can be read to its end while it is open"
    expect "\[use\] the kept file has: to the kept file" "a write goes to a file that was renamed"
    sleep 3
done
expect "disk2: 1 files without a name are deleted" "the next start gives back what was open when the machine stopped"
stop
e2fsck -fp "$FILES/disk.img" > "$FILES/check" 2>&1 || true
if grep -q "Clearing orphaned inode" "$FILES/check" && e2fsck -fn "$FILES/disk.img" >> "$FILES/check" 2>&1; then
    echo "  ok: e2fsck finds the open file in its list, and no damage"
else
    echo "  FAIL: the volume is damaged"; cat "$FILES/check"; failed=1
fi
finish "files that are deleted and renamed while they are open"
