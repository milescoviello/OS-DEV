#!/bin/sh
set -e
cd "$(dirname "$0")/.."
QEMU=${QEMU:-qemu-system-x86_64}
DIR=build/self
KERNEL=$DIR/kernel32.elf

for tool in "$QEMU" debugfs; do
    command -v "$tool" >/dev/null 2>&1 || { echo "SKIP: self-host test ($tool not found)"; exit 0; }
done
[ -w /dev/kvm ] || { echo "SKIP: self-host test (no KVM, and without it a compiler takes hours)"; exit 0; }

QPID=""
trap '[ -z "$QPID" ] || kill "$QPID" 2>/dev/null || true' EXIT

boot() {
    log=$1 seconds=$2 end_mark=$3; shift 3
    : > "$log"
    "$QEMU" -accel kvm -cpu host -smp 4 -no-reboot -display none -serial file:"$log" "$@" >/dev/null 2>&1 &
    QPID=$!
    while [ "$seconds" -gt 0 ] && kill -0 "$QPID" 2>/dev/null && ! grep -aqE "$end_mark|KERNEL PANIC" "$log"; do
        sleep 1; seconds=$((seconds - 1))
    done
    # The guest writes the last blocks a moment after it says that it is done.
    sleep 3
    kill "$QPID" 2>/dev/null || true
    wait "$QPID" 2>/dev/null || true
    QPID=""
    grep -aqE "$end_mark" "$log" || { echo "FAIL: $log has no \"$end_mark\""; tail -20 "$log"; exit 1; }
}

echo "the guest compiles its own kernel..."
boot $DIR/build.log 1800 'lxbuild\] the build -> ' -m 8G -kernel build/kernel32.elf \
    -append "lxbuildtest noprobes nonetdemo lxout" \
    -drive file=build/fat.img,format=raw,if=ide,snapshot=on \
    -drive file=$DIR/disk.img,format=raw,if=ide,cache=unsafe
grep -a "SELFBUILT" $DIR/build.log || { echo "FAIL: the build ended without a kernel"; grep -a "error" $DIR/build.log | head; exit 1; }
rm -f $KERNEL
debugfs -R "dump /src/build/kernel32.elf $KERNEL" $DIR/disk.img >/dev/null 2>&1

echo "the new kernel runs the feature tests..."
boot $DIR/boot.log 200 'every test in featuretest passed' -m 512M -kernel $KERNEL -append featuretest \
    -netdev user,id=net0 -device e1000,netdev=net0 -drive file=build/fat.img,format=raw,if=ide,snapshot=on
echo "PASS: the kernel that the system built from its own source boots and passes the feature tests"
