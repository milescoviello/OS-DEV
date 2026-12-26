#!/bin/sh
set -e
. "$(dirname "$0")/guest.sh"
"$QEMU" -trace help 2>/dev/null | grep -q "^e1000e_core_write" || skip "this QEMU cannot log what a card is told"

TRACE=$(mktemp /tmp/osdev_trace.XXXXXX)
trap 'code=$?; stop; rm -f "$LOG" "$TRACE"; exit $code' EXIT
boot "nonetdemo nodisk netcon" 90 "launching the desktop" -trace pci_cfg_write -trace e1000e_core_write -D "$TRACE" \
    -netdev user,id=net -device e1000e,netdev=net

# The third bit of the command register at 4 lets the card use memory, and 0 in the register at 0x100 stops it.
awk '
    /^pci_cfg_write e1000e/ && $4 == "@0x4" && $6 ~ /[4-7c-f]$/ { print is_quiet ? "[trace] was stopped" : "[trace] was running" }
    /^e1000e_core_write/ && /register 0x100,/ { is_quiet = $NF == "0x0" }' "$TRACE" >> "$LOG"
expect "^\[trace\] was stopped" "the network card is stopped before it uses memory"
expect_no "^\[trace\] was running" "...every time"
finish "a card that the kernel before left running"
