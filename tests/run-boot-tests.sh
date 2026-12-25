#!/bin/sh
set -e
cd "$(dirname "$0")/.."

QEMU=${QEMU:-qemu-system-x86_64}
KERNEL=build/kernel32.elf
DISK=build/fat.img
LOG=$(mktemp /tmp/osdev_boot.XXXXXX.log)
QPID=""
cleanup() { rc=$?; [ -n "$QPID" ] && { pkill -KILL -P "$QPID" 2>/dev/null || true; kill -9 "$QPID" 2>/dev/null || true; wait "$QPID" 2>/dev/null || true; }; rm -f "$LOG"; exit "$rc"; }
trap cleanup EXIT

if ! command -v "$QEMU" >/dev/null 2>&1; then
    echo "SKIP: boot test ($QEMU not found)"
    exit 0
fi

echo "booting kernel headless under QEMU (COM1 capture)..."
timeout -s KILL 300 "$QEMU" -snapshot -no-reboot -no-shutdown -m 256M -smp 2 -kernel "$KERNEL" \
    -append "selftest termtest" \
    -drive file="$DISK",format=raw,if=ide \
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
i=0
while [ $i -lt 580 ]; do
    grep -q "boot network self-test finished" "$LOG" 2>/dev/null && break
    kill -0 "$QPID" 2>/dev/null || break
    sleep 0.5; i=$((i+1))
done
i=0
while [ $i -lt 580 ]; do
    grep -q "window for 'Shell'" "$LOG" 2>/dev/null && break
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
softrequire() {
    if grep -qiF "$1" "$LOG"; then echo "  ok: $2"
    else echo "  (skip: $2 -- no marker '$1'; offline host? not fatal)"; fi
}
require_either() {
    if grep -qE "$1" "$LOG" 2>/dev/null; then echo "  ok: $3"
    else
        echo "  MISSING: $3 -- neither outcome was printed, so the call never returned (a HANG, not an offline host)"
        echo "           (expected one of: $2)"
        echo "           ----- guest serial, last network lines -----"
        grep -E "^\[net\]|^\[tls\]|^\[dns\]" "$LOG" 2>/dev/null | tail -8 | sed 's/^/           /'
        echo "           ----- very tail of the log -----"
        tail -4 "$LOG" 2>/dev/null | sed 's/^/           /'
        fail=1
    fi
}
require "full bring-up complete"             "core bring-up (PMM/VMM/IDT)"
require "TLB shootdown"                      "TLB shootdown self-test ran (M1963)"
if grep -aq "TLB shootdown timed out" "$LOG"; then
    echo "  FAIL: TLB shootdown IPI was not acknowledged -- other cores keep stale translations"
    grep -a "TLB shootdown" "$LOG" | head -2
    fail=1
fi
require "preemption works"                   "preemptive scheduler"
require "each process has its own address"   "per-process address-space isolation"
require "PCI devices on the bus"             "PCI enumeration"
require "AML method evaluation OK"           "ACPI AML method-evaluation VM (recursion/If + While, M1289)"
require "eBPF JIT OK"                         "eBPF JIT: bytecode compiled to native x86-64, == interpreter (M1290)"
require "sched: 64 sub-millisecond yields advanced vruntime"  "CFS charges sub-ms yields (M1912: a yield-spinner cannot starve a lock holder)"
require "concurrent CMOS reads from 2 tasks"  "RTC CMOS index/data pair is atomic under concurrent readers (M1913)"
require "still owe a flush after the timeout"  "a TLB shootdown that times out KEEPS the flush obligation (M2065)"
require "shootdown nobody answered reports failure"  "...and reports failure rather than success, so a caller does not free a frame another core still maps (M2065)"
require "TLBSELFTEST PASSED"                   "the TLB shootdown self-test (M2065)"
require "a second reaper is turned away"       "only ONE reaper may tear a process down (M2072)"
require "the slot is still allocated"          "...and a turned-away reaper changes nothing (M2072)"
require "REAPSELFTEST PASSED"                  "the one-reaper self-test (M2072)"
if grep -aq "^\[reaptest\] FAIL" "$LOG"; then
    echo "  FAIL: the one-reaper self-test reported a failing check"
    grep -a "^\[reaptest\] FAIL" "$LOG" | head -3 | sed 's/^/           /'
    fail=1
fi
if grep -aq "^\[tlbtest\] FAIL" "$LOG"; then
    echo "  FAIL: the TLB shootdown self-test reported a failing check"
    grep -a "^\[tlbtest\] FAIL" "$LOG" | head -3 | sed 's/^/           /'
    fail=1
fi
require "concurrent config reads of 2 devices"  "PCI 0xCF8/0xCFC address/data pair is indivisible under concurrent readers (M1914)"
cs_n=$(grep -c '^\[cs\]' "$LOG" 2>/dev/null || true)
cs_bad=$(grep '^\[cs\]' "$LOG" 2>/dev/null | grep -c 'A.*B\|B.*A' || true)
if [ "${cs_n:-0}" -gt 0 ] && [ "${cs_bad:-0}" -eq 0 ]; then
    echo "  ok: concurrent kprintf lines are never spliced ($cs_n lines from 2 tasks, 0 mixed)"
elif [ "${cs_n:-0}" -eq 0 ]; then
    echo "  MISSING: console log-splicing check (no '[cs]' lines -- did console_selftest run?)"
    fail=1
else
    echo "  MISSING: $cs_bad of $cs_n concurrent kprintf lines were SPLICED -- the console lock is not serialising whole lines"
    grep '^\[cs\]' "$LOG" | grep 'A.*B\|B.*A' | head -2 | cut -c1-100 | sed 's/^/           /'
    fail=1
fi
require "20 chars on the last row does not scroll"  "deferred right-margin wrap: a full-width row does not line-feed (M2057)"
require "SGR 41 sets a cell background"             "per-cell background colour exists at all (M2057)"
require "SGR 7 inverts, SGR 27 restores"            "inverse video, which is how a TUI draws a selected row (M2057)"
require "a 27-byte SGR leaves no literal text"      "a combined fg+bg truecolour SGR does not overflow into the grid (M2057)"
require "6n is answered with the cursor position"  "DSR: the terminal answers a cursor query instead of hanging the caller (M2057)"
require "leaving it restores the primary screen"    "the alternate screen (ESC[?1049h) saves and restores (M2057)"
require "a scroll inside a region leaves row 0 alone"  "DECSTBM scroll region: a pinned header does not scroll (M2057)"
require "TAB advances to the next 8-column stop"    "TAB is a tab, not a CP437 dither glyph one column wide (M2057)"
require "4;2m is not executed as an SGR"      "a private-mode introducer is not parsed as a parameter (M2057)"
require "TERMSELFTEST PASSED"                       "the whole terminal self-test: 34 cell-level checks (M2057)"
if grep -aq "^\[termtest\] FAIL" "$LOG"; then
    echo "  FAIL: terminal self-test reported a failing check"
    grep -a "^\[termtest\] FAIL" "$LOG" | head -5 | sed 's/^/           /'
    fail=1
fi
require "Networking works!"                  "e1000 + ARP + ICMP echo (SLIRP gateway)"
softrequire "200 OK"                         "TCP/HTTP GET to real example.com (needs internet)"
softrequire "certverify=ok"                  "TLS 1.3 HTTPS to example.com: chain validated + certverify (needs internet)"
require_either "boot network self-test finished" \
               "'[net] boot network self-test finished' (printed on EVERY path)" \
               "the boot network self-test RETURNED (it did not hang mid-handshake)"
require "mounted FAT32 volume"               "FAT32 mount"
    require "ATA read cache: fill+hit+write-invalidate coherent"  "ATA single-sector read cache (fill/hit/write-invalidate coherence, M1855)"
    require "I/O APIC at 0x"  "I/O APIC detected + mapped + routing primitives verified (M1856)"
    require "routed via the I/O APIC"          "ISA IRQs (PIT/keyboard/serial) moved onto the I/O APIC + LAPIC-EOI (live delivery, M1857/M1890)"
    require "polarity/trigger from the ACPI MADT"  "redirection entries honour the MADT override flags, not assumed edge/active-high (M1890)"
    require "I/O APIC, level/active-low"       "e1000 PCI IRQ routed via the I/O APIC as level-triggered/active-low (M1890)"
require "AC'97 audio: NAM="                  "AC'97 audio bring-up"
require "USB tablet active"                  "USB UHCI + tablet"
require "launching the desktop environment"  "reached desktop launch"
require "window for 'Shell'"                 "the SHELL GOT A WINDOW (M2076: the window queue no longer fills with dead processes)"
require "PENDQSELFTEST PASSED"               "...and the window queue reclaims exited entries rather than dropping a live app (3 checks)"
require "CONLOCKSELFTEST PASSED"             "a fault-report print refuses the console lock instead of spinning for it (M2080, 2 checks)"
require "[ ok ] modules:"                   "a Rust module loaded from the disk, ran and was unloaded"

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
    echo "PASS: in-guest boot (14 required bring-up markers present, no crash)"
    exit 0
else
    echo "FAIL: in-guest boot smoke test"
    echo "----- captured COM1 log -----"
    cat "$LOG"
    exit 1
fi
