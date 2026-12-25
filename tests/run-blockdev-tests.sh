#!/bin/sh
set -e
cd "$(dirname "$0")/.."

QEMU=${QEMU:-qemu-system-x86_64}
KERNEL=build/kernel32.elf
DISK=build/fat.img
IMG=build/blockdev_test.img
BLANK=build/blockdev_blank.img
LOG=$(mktemp /tmp/osdev_blockdev.XXXXXX.log)
EXP=$(mktemp /tmp/osdev_blockdev_exp.XXXXXX)
QPID=""
cleanup() { rc=$?; [ -n "$QPID" ] && { pkill -KILL -P "$QPID" 2>/dev/null || true; kill -9 "$QPID" 2>/dev/null || true; wait "$QPID" 2>/dev/null || true; }; rm -f "$LOG" "$EXP"; exit "$rc"; }
trap cleanup EXIT

if ! command -v "$QEMU" >/dev/null 2>&1; then
    echo "SKIP: blockdev test ($QEMU not found)"
    exit 0
fi
if ! command -v python3 >/dev/null 2>&1; then
    echo "SKIP: blockdev test (python3 not found)"
    exit 0
fi

python3 - "$IMG" "$EXP" <<'PY'
import sys, struct

SEC = 512

def build_fat32(total_sectors, files, subdirs):
    """A minimal but valid FAT32 filesystem of `total_sectors` sectors.
    `files`   = list of (NAME83(11 bytes), content bytes).
    `subdirs` = list of NAME83(11 bytes) (empty dirs, just "." / "..").
    Clusters are laid out: 2 = root dir, then one cluster per file/subdir in order.
    Mirrors crates/mkfatfs and the kernel reader's expectations (spc=1)."""
    reserved = 32
    num_fats = 2
    spc = 1
    fatsz = 1
    while True:
        data = total_sectors - reserved - num_fats * fatsz
        clusters = data // spc
        need = ((clusters + 2) * 4 + SEC - 1) // SEC
        if need <= fatsz:
            break
        fatsz = need
    fat_start = reserved
    data_start = reserved + num_fats * fatsz
    img = bytearray(total_sectors * SEC)

    b = img
    b[0:3] = bytes([0xEB, 0x58, 0x90])
    b[3:11] = b"OSDEV1.0"
    struct.pack_into("<H", b, 11, SEC)
    b[13] = spc
    struct.pack_into("<H", b, 14, reserved)
    b[16] = num_fats
    struct.pack_into("<H", b, 17, 0)
    struct.pack_into("<H", b, 19, 0)
    b[21] = 0xF8
    struct.pack_into("<H", b, 22, 0)
    struct.pack_into("<H", b, 24, 32)
    struct.pack_into("<H", b, 26, 2)
    struct.pack_into("<I", b, 28, 0)
    struct.pack_into("<I", b, 32, total_sectors)
    struct.pack_into("<I", b, 36, fatsz)
    struct.pack_into("<H", b, 40, 0)
    struct.pack_into("<H", b, 42, 0)
    struct.pack_into("<I", b, 44, 2)
    struct.pack_into("<H", b, 48, 1)
    struct.pack_into("<H", b, 50, 6)
    b[64] = 0x80
    b[66] = 0x29
    struct.pack_into("<I", b, 67, 0x1A2B3C4D)
    b[71:82] = b"BLOCKVOL   "[:11]
    b[82:90] = b"FAT32   "
    struct.pack_into("<H", b, 510, 0xAA55)

    entries = []
    next_cl = 3
    file_clusters = []
    for name83, content in files:
        entries.append((name83, 0x20, next_cl, len(content)))
        file_clusters.append((next_cl, content))
        next_cl += 1
    subdir_clusters = []
    for name83 in subdirs:
        entries.append((name83, 0x10, next_cl, 0))
        subdir_clusters.append(next_cl)
        next_cl += 1
    max_cl = next_cl

    fat = bytearray((clusters + 2) * 4)
    struct.pack_into("<I", fat, 0, 0x0FFFFFF8)
    struct.pack_into("<I", fat, 4, 0x0FFFFFFF)
    for cl in range(2, max_cl):
        struct.pack_into("<I", fat, cl * 4, 0x0FFFFFFF)
    for f in range(num_fats):
        off = (fat_start + f * fatsz) * SEC
        img[off:off + len(fat)] = fat

    root_off = data_start * SEC
    o = 0
    for name83, attr, first, size in entries:
        de = bytearray(32)
        de[0:11] = name83
        de[11] = attr
        struct.pack_into("<H", de, 20, (first >> 16) & 0xFFFF)
        struct.pack_into("<H", de, 26, first & 0xFFFF)
        struct.pack_into("<I", de, 28, size)
        img[root_off + o:root_off + o + 32] = de
        o += 32

    for cl, content in file_clusters:
        foff = (data_start + (cl - 2) * spc) * SEC
        img[foff:foff + len(content)] = content

    for cl in subdir_clusters:
        soff = (data_start + (cl - 2) * spc) * SEC
        d = bytearray(64)
        for i in range(11):
            d[i] = 0x20; d[32 + i] = 0x20
        d[0] = ord('.'); d[11] = 0x10
        struct.pack_into("<H", d, 20, (cl >> 16) & 0xFFFF)
        struct.pack_into("<H", d, 26, cl & 0xFFFF)
        d[32] = ord('.'); d[33] = ord('.'); d[43] = 0x10
        img[soff:soff + 64] = d

    return bytes(img)

greet = b"Hello from a bare FAT32 volume browsed over virtio-blk by blockdev.c!\n"
nums  = bytes(range(200))
files = [
    (b"GREET   TXT", greet),
    (b"NUMBERS DAT", nums),
]
subdirs = [ b"SUBDIR     " ]

total_sectors = 4096
img = build_fat32(total_sectors, files, subdirs)
with open(sys.argv[1], "wb") as f:
    f.write(img)

with open(sys.argv[2], "w") as f:
    f.write("virtio-blk\n")
    f.write("FAT32 volume mounted (read-only) at start-LBA 0\n")
    f.write("GREET.TXT  (%d bytes)\n" % len(greet))
    f.write("NUMBERS.DAT  (%d bytes)\n" % len(nums))
    f.write("SUBDIR/  (dir)\n")
PY

truncate -s 1M "$BLANK"

echo "booting with a blank IDE disk and a virtio-blk disk with a FAT32 volume..."
timeout -s KILL 300 "$QEMU" -snapshot -no-reboot -no-shutdown -m 256M -kernel "$KERNEL" \
    -drive file="$DISK",format=raw,if=ide \
    -drive file="$BLANK",format=raw,if=ide \
    -drive id=vd1,file="$IMG",format=raw,if=none \
    -device virtio-blk-pci,drive=vd1,disable-modern=on,disable-legacy=off \
    -netdev user,id=net0 -device e1000,netdev=net0 \
    -device piix3-usb-uhci,id=uhci -device usb-tablet,bus=uhci.0 \
    -device AC97,audiodev=snd0 -audiodev none,id=snd0 \
    -display none -serial file:"$LOG" >/dev/null 2>&1 &
QPID=$!
i=0
while [ $i -lt 580 ]; do
    grep -q "launching the desktop" "$LOG" 2>/dev/null && break
    kill -0 "$QPID" 2>/dev/null || break
    sleep 0.5; i=$((i+1))
done
sleep 0.3
pkill -KILL -P "$QPID" 2>/dev/null || true; kill -9 "$QPID" 2>/dev/null || true; wait "$QPID" 2>/dev/null || true; QPID=""

fail=0
require() {
    if grep -qiF "$1" "$LOG"; then
        echo "  ok: $2"
    else
        echo "  MISSING: $2  (expected substring: '$1')"
        fail=1
    fi
}

require "block devices:"                       "block-device registry enumerated"
require "blockdev browse:"                      "blockdev browse summary printed"

while read -r line; do
    require "$line"                            "blockdev listing matches host ($line)"
done < "$EXP"

require "[mount] blockdev 1 (ata1) has no volume at LBA 0" "the blank disk is not mounted"
require "[mount] disk2 = blockdev 2 (virtio-blk) at LBA 0, fstype fat" "the volume after it gets the next number"

require "mounted FAT32 volume"                 "bare FAT32 still mounted on the boot disk (boot path intact)"
require "launching the desktop environment"    "reached desktop launch (no fault on the blockdev path)"

forbid() {
    if grep -qiE "$1" "$LOG"; then
        echo "  CRASH MARKER: $2"
        grep -inE "$1" "$LOG" | head -3 | sed 's/^/      /'
        fail=1
    fi
}
forbid "panic"                       "kernel panic"
forbid "unhandled (interrupt|excep)" "unhandled exception"
forbid "page fault"                  "page fault"
forbid "general protection"          "#GP fault"

if [ "$fail" -eq 0 ]; then
    echo "PASS: in-guest blockdev (virtio-blk registered, bare FAT32 mounted + root listed, no crash)"
    exit 0
else
    echo "FAIL: in-guest blockdev test"
    echo "----- captured COM1 log -----"
    cat "$LOG"
    exit 1
fi
