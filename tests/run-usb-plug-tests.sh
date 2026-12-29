#!/bin/sh
set -e
. "$(dirname "$0")/guest.sh"
for tool in mke2fs e2fsck socat python3; do command -v $tool >/dev/null 2>&1 || skip "$tool not found"; done
"$QEMU" -cpu help | grep -qE "^(x86)? +max " || skip "this QEMU has no -cpu max"

FILES=$(mktemp -d /tmp/osdev_plug.XXXXXX)
trap 'code=$?; stop; rm -f "$LOG"; rm -rf "$FILES"; exit $code' EXIT
mkdir "$FILES/root"
tools/stage-linux-tool.sh "$FILES/root" bash >/dev/null
tools/stage-linux-tool.sh "$FILES/root" sync >/dev/null
cat > "$FILES/root/plug.sh" <<'SH'
echo "[plug] type"
read -r line
echo "[plug] typed $line"
echo "[plug] writes"
written=0 end=$((SECONDS + 6))
while [ $SECONDS -lt $end ]; do
    for _ in 0 1 2 3 4 5 6 7 8 9; do echo $written; written=$((written + 1)); done >> /numbers
    [ $((written % 1000)) != 0 ] || sync /numbers
done
count=0 wrong=0
while read -r number; do [ "$number" = $count ] || wrong=$((wrong + 1)); count=$((count + 1)); done < /numbers
echo "[plug] $((written - count)) numbers missing, $wrong wrong"
read -r line
echo "[plug] typed $line"
SH
mke2fs -F -q -b 4096 -O ^resize_inode,^dir_index,^ext_attr,^has_journal,^extent -L work -d "$FILES/root" "$FILES/stick.img" 64M

monitor() { printf '%s\n' "$@" | socat - UNIX-CONNECT:"$FILES/monitor" >/dev/null; sleep 0.3; }
type_word() { for key in "$@" ret; do monitor "sendkey $key"; done; }
wait_for() {
    left=150
    until grep -aqE "$1" "$LOG" || [ $left -eq 0 ]; do left=$((left - 1)); sleep 0.2; done
}

STICK="usb-storage,bus=usb.0,port=1,drive=stick,serial=ONE"
boot "nodisk nonetdemo lxdesktop lxout root=work run=/usr/bin/bash,/plug.sh" 60 "\[plug\] type" \
    -cpu max -m 1G -vga std -initrd "$DISK" -monitor unix:"$FILES/monitor",server,nowait -device qemu-xhci,id=usb,p2=8,p3=8 \
    -blockdev driver=file,node-name=stick,filename="$FILES/stick.img" -device "$STICK,id=root" \
    -device usb-hub,bus=usb.0,port=2,id=hub -device usb-kbd,bus=usb.0,port=2.3
expect "\[xhci\] port [0-9]*: .* is a hub with 8 ports" "a hub is there"
expect "\[xhci\] port [0-9]*\.3: .* is a keyboard" "...with a keyboard behind it"
sleep 1
monitor "sendkey alt-tab"
type_word o n e
wait_for "\[plug\] writes"
expect "\[plug\] typed one" "...that types"
monitor "device_del root"
wait_for "the disk xhci is gone"
sleep 2
monitor "device_add $STICK,id=again"
wait_for "\[plug\] .* numbers"
expect "the disk xhci is gone" "the disk with the root is pulled out while a program writes"
expect "\[plug\] 0 numbers missing, 0 wrong" "it goes on when the disk is back"

monitor "device_del hub"
monitor "device_add usb-kbd,bus=usb.0,port=3" "device_add usb-mouse,bus=usb.0,port=4"
wait_for "is a mouse"
expect "\[xhci\] port [0-9]*\.3: the device is gone" "what was behind the hub goes with it"
type_word t w o
wait_for "typed two"
expect "\[plug\] typed two" "a keyboard that comes later types"
monitor "screendump $FILES/before.ppm" "mouse_move 100 60"
monitor "screendump $FILES/after.ppm"
sleep 0.5
python3 - "$FILES/before.ppm" "$FILES/after.ppm" <<'PY' || failed=1
import sys

def read(path):
    kind, size, _, pixels = open(path, "rb").read().split(b"\n", 3)
    return tuple(map(int, size.split())), pixels

(width, height), before = read(sys.argv[1])
_, after = read(sys.argv[2])

def changed(x, y):
    rows = [((y + row) * width + x) * 3 for row in range(12)]
    return any(before[at:at + 24] != after[at:at + 24] for at in rows)

moved = changed(width // 2, height // 2) and changed(width // 2 + 100, height // 2 + 60)
print("  ok: a mouse that comes later moves the arrow" if moved else "  FAIL: the arrow does not move")
sys.exit(not moved)
PY
expect_no "are lost|KERNEL PANIC" "nothing is lost"
stop
if e2fsck -fn "$FILES/stick.img" > "$FILES/check" 2>&1; then
    echo "  ok: the volume has no damage"
else
    echo "  FAIL: the volume is damaged"; cat "$FILES/check"; failed=1
fi
finish "USB devices that come and go"
