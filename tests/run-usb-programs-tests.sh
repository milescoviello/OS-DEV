#!/bin/sh
set -e
. "$(dirname "$0")/guest.sh"
for tool in mke2fs python3; do command -v $tool >/dev/null 2>&1 || skip "$tool not found"; done
"$QEMU" -cpu help | grep -qE "^(x86)? +max " || skip "this QEMU has no -cpu max"
[ -x build/lxroot/lxprobes ] || skip "build/lxroot/lxprobes is missing"

FILES=$(mktemp -d /tmp/osdev_usb.XXXXXX)
trap 'code=$?; stop; [ -z "$echo" ] || kill "$echo" 2>/dev/null || true; rm -f "$LOG"; rm -rf "$FILES"; exit $code' EXIT
mkdir "$FILES/root"
tools/stage-linux-tool.sh "$FILES/root" lxprobes "$PWD/build/lxroot/lxprobes" >/dev/null
mke2fs -F -q -b 4096 -O ^resize_inode,^dir_index,^ext_attr,^has_journal,^extent -L work -d "$FILES/root" "$FILES/root.img" 64M
# Letters go back, and the rest is kept: the adapter takes too long to give back all of it.
python3 - "$FILES/line" "$FILES/kept" <<'PY' &
import socket, sys
server = socket.socket(socket.AF_UNIX)
server.bind(sys.argv[1])
server.listen(1)
line, _ = server.accept()
with open(sys.argv[2], "wb", 0) as kept:
    while data := line.recv(4096):
        line.sendall(bytes(byte for byte in data if byte < 0x80))
        kept.write(bytes(byte for byte in data if byte >= 0x80))
PY
echo=$!
for _ in 1 2 3 4 5 6 7 8 9 10; do [ -S "$FILES/line" ] || sleep 0.2; done

boot "nodisk nonetdemo lxout run=/usr/bin/lxprobes,lxusb" 60 "LXUSB: (ALL PASSED|[0-9]+ FAILED|needs)" \
    -cpu max -m 1G -device qemu-xhci,id=usb \
    -drive file="$FILES/root.img",format=raw,if=ide,index=1 \
    -chardev socket,id=line,path="$FILES/line" -device usb-serial,bus=usb.0,chardev=line
grep -a "^LXUSB: " "$LOG" || true
expect "is no disk, keyboard, mouse or hub" "the serial adapter is there"
expect "^LXUSB: ALL PASSED" "a program uses it through /dev/bus/usb"
if python3 -c 'import sys; sys.exit(open(sys.argv[1], "rb").read() != bytes(at % 123 | 0x80 for at in range(40000)))' "$FILES/kept"; then
    echo "  ok: a long transfer arrives whole and in order"
else
    echo "  FAIL: a long transfer is damaged"; failed=1
fi
expect_no "LXUSB: FAIL|KERNEL PANIC" "nothing failed"
finish "USB devices for programs"
