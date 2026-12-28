#!/bin/sh
set -e
. "$(dirname "$0")/guest.sh"
command -v mke2fs >/dev/null 2>&1 || skip "mke2fs not found"
[ -x build/lxroot/lxprobes ] || skip "build/lxroot/lxprobes is missing"
[ -r /dev/kvm ] && [ -w /dev/kvm ] || skip "it needs KVM"
grep -q '^flags.*\bvmx\b' /proc/cpuinfo && grep -q '[1Y]' /sys/module/kvm_intel/parameters/nested 2>/dev/null \
    || skip "guests cannot have guests of their own here"

FILES=$(mktemp -d /tmp/osdev_guests.XXXXXX)
trap 'code=$?; stop; rm -f "$LOG"; rm -rf "$FILES"; exit $code' EXIT
mkdir "$FILES/root"
tools/stage-linux-tool.sh "$FILES/root" lxprobes "$PWD/build/lxroot/lxprobes" >/dev/null
mke2fs -F -q -b 4096 -O ^resize_inode,^dir_index,^ext_attr,^has_journal,^extent -L work -d "$FILES/root" "$FILES/root.img" 64M

boot "nodisk nonetdemo lxout run=/usr/bin/lxprobes,lxkvm" 120 "LXKVM: (ALL PASSED|[0-9]+ FAILED|needs)" \
    -accel kvm -cpu host -smp 4 -m 1G -drive file="$FILES/root.img",format=raw,if=ide,index=1
grep -a "^LXKVM: " "$LOG" || true
expect "this CPU can run virtual machines" "the CPU has what guests need"
expect "^LXKVM: ALL PASSED" "a program runs virtual machines through /dev/kvm"
expect_no "LXKVM: FAIL|KERNEL PANIC" "nothing failed"
finish "virtual machines"
