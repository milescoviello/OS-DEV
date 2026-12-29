#!/bin/sh
set -e
. "$(dirname "$0")/guest.sh"
command -v mke2fs >/dev/null 2>&1 || skip "mke2fs not found"
"$QEMU" -cpu help | grep -qE "^(x86)? +max " || skip "this QEMU has no -cpu max"
PORT=12327

FILES=$(mktemp -d /tmp/osdev_next.XXXXXX)
trap 'code=$?; stop; rm -f "$LOG"; rm -rf "$FILES"; exit $code' EXIT
mkdir "$FILES/root"
cp "$KERNEL" "$FILES/root/next.elf"
# The same kernel with 8 MiB more memory, so that it reaches into the first image.
python3 - "$KERNEL" "$FILES/root/longer.elf" <<'PY'
import struct, sys

file = bytearray(open(sys.argv[1], "rb").read())
headers, = struct.unpack_from("<I", file, 28)
size, count = struct.unpack_from("<HH", file, 42)
for at in range(headers, headers + size * count, size):
    kind, _, _, _, _, memory, _, _ = struct.unpack_from("<8I", file, at)
    if kind == 1:
        struct.pack_into("<I", file, at + 20, memory + (8 << 20))
open(sys.argv[2], "wb").write(file)
PY
head -c 100000 "$KERNEL" > "$FILES/root/half.elf"
tools/stage-linux-tool.sh "$FILES/root" bash >/dev/null
cat > "$FILES/root/mark.sh" <<'SH'
wrong=0 count=0
if [ -f /numbers ]; then
    while read -r number; do [ "$number" = $count ] || wrong=$((wrong + 1)); count=$((count + 1)); done < /numbers
fi
echo "[mark] $count numbers, $wrong wrong"
[ $count -gt 0 ] || while [ $count -lt 60000 ]; do echo $count; count=$((count + 1)); done > /numbers
echo started >> /marks
echo "[mark] done"
SH
cat > "$FILES/root/limit.sh" <<'SH'
read -r line < /proc/cmdline; echo "[limit] line $line"
echo nonsense > /proc/trial 2>/dev/null || echo "[limit] a word is refused"
for turn in 1 2 3 4; do echo 3 > /proc/trial; end=$((SECONDS + 2)); while [ $SECONDS -lt $end ]; do :; done; echo "[limit] turn $turn"; done
SH
mke2fs -F -q -b 4096 -O ^resize_inode,^dir_index,^ext_attr,^has_journal,^extent -d "$FILES/root" "$FILES/linux.img" 2G
tools/pack-image.py "$FILES/linux.img" "$FILES/linux.packed"

ask() {
    python3 - "$PORT" "$1" "${KEY:-letmein}" <<'PY'
import socket, sys
with socket.create_connection(('127.0.0.1', int(sys.argv[1])), timeout=10) as console:
    answer = b''
    for line in (None, sys.argv[3], sys.argv[2]):
        if line: console.sendall(line.encode() + b'\n')
        seen = len(answer)
        try:
            while b'netcon> ' not in answer[seen:] and (part := console.recv(4096)): answer += part
        except (TimeoutError, ConnectionError): break
print(answer.decode(errors='replace'))
PY
}

until_lines() {
    left=300
    while [ "$(grep -acE "$1" "$LOG")" -lt "$2" ] && [ $left -gt 0 ]; do left=$((left - 1)); sleep 0.2; done
}

boot "nodisk netcon netkey=letmein nonetdemo lxdesktop lxout run=/usr/bin/bash,/mark.sh" 60 "launching the desktop" -cpu max -m 1G -smp 6,sockets=2,cores=3 -action shutdown=poweroff \
    -initrd "$DISK,$FILES/linux.packed" \
    -netdev user,id=net,hostfwd=tcp:127.0.0.1:$PORT-:2323 -device e1000,netdev=net
case $(ask "boot /disk2/half.elf") in *"refused (NotAKernel)"*) echo "  ok: half a kernel is refused";; *) echo "  FAIL: half a kernel"; failed=1;; esac
case $(KEY=wrong ask uptime) in *"wrong key"*) echo "  ok: the console wants its key first";; *) echo "  FAIL: the key"; failed=1;; esac
case $(ask "boot /disk2/none.elf") in *"refused (File)"*) echo "  ok: a missing file is refused";; *) echo "  FAIL: a missing file"; failed=1;; esac

until_lines "\[mark\] done" 1
for start in 2 3; do
    case $start in 2) next=longer;; *) next=next;; esac
    ask "boot /disk2/$next.elf trial=100" >/dev/null || true
    until_lines "launching the desktop" $start
    until_lines "\[netcon\] debug console" $start
    until_lines "\[mark\] done" $start
done
expect "\[next\] /disk2/next.elf is ready" "the console starts another kernel"
[ "$(grep -ac "\[mount\] disk1 = an image from the boot loader, fstype fat" "$LOG")" -eq 3 ] && echo "  ok: a longer kernel finds the image that was in its way" \
    || { echo "  FAIL: the first image"; failed=1; }
[ "$(grep -acE '6 of 6 CPUs online' "$LOG")" -eq 3 ] && echo "  ok: every CPU starts again, each time" || { echo "  FAIL: the CPUs"; failed=1; }
[ "$(grep -acF '[mark] 60000 numbers, 0 wrong' "$LOG")" -eq 2 ] && echo "  ok: what was written to the disk in memory is there" \
    || { echo "  FAIL: the disk in memory"; grep -aF '[mark]' "$LOG"; failed=1; }
case $(ask "cat /disk2/marks") in *started*started*started*) echo "  ok: ...and each kernel added to it";; *) echo "  FAIL: the marks"; failed=1;; esac
[ "$(grep -acE '\[trial\] restarting in 100 s' "$LOG")" -eq 2 ] && echo "  ok: the options go along, with one trial" || { echo "  FAIL: the options"; failed=1; }
case $(ask keep) in *kept*) echo "  ok: a kernel can be kept";; *) echo "  FAIL: keep"; failed=1;; esac
expect_no "PANIC|unhandled (interrupt|excep)|timed out" "nothing went wrong"

ask "boot /disk2/next.elf trial=6" >/dev/null || true
left=150
while readlink "/proc/$guest/exe" >/dev/null && [ $left -gt 0 ]; do left=$((left - 1)); sleep 0.2; done
[ $left -gt 0 ] && echo "  ok: without that, the machine restarts" || { echo "  FAIL: it did not restart"; failed=1; }

boot "nodisk nonetdemo lxdesktop lxout run=/usr/bin/bash,/limit.sh" 60 "\[limit\] turn 4" -cpu max -m 5G \
    -action shutdown=poweroff -initrd "$DISK,$FILES/linux.packed"
expect "\[limit\] line .*nodisk nonetdemo lxdesktop lxout run=" "with much memory, the command line is not written over"
expect "\[limit\] a word is refused" "a program can set a limit, but only in seconds"
left=50
while readlink "/proc/$guest/exe" >/dev/null && [ $left -gt 0 ]; do left=$((left - 1)); sleep 0.2; done
[ $left -gt 0 ] && echo "  ok: the machine restarts once nobody moves the limit" || { echo "  FAIL: the limit"; failed=1; }
finish "another kernel without the firmware"
