#!/bin/sh
set -e
. "$(dirname "$0")/guest.sh"
"$QEMU" -trace help 2>/dev/null | grep -q "^e1000e_core_write" || skip "this QEMU cannot log what a card is told"

TRACE=$(mktemp /tmp/osdev_trace.XXXXXX)
trap 'code=$?; stop; rm -f "$LOG" "$TRACE"; exit $code' EXIT
boot "nonetdemo nodisk netcon" 90 "launching the desktop" -trace pci_cfg_write -trace e1000e_core_write \
    -trace e1000e_core_ctrl_sw_reset -D "$TRACE" \
    -netdev user,id=net -device e1000e,netdev=net

# The third bit of the command register at 4 lets the card use memory, and 0 in the register at 0x100 stops it.
awk '
    /^pci_cfg_write e1000e/ && $4 == "@0x4" && $6 ~ /[4-7c-f]$/ { print is_quiet ? "[trace] was stopped" : "[trace] was running" }
    /^e1000e_core_write/ && /register 0x100,/ { is_quiet = $NF == "0x0" }
    /^e1000e_core_ctrl_sw_reset/ { is_reset = 1 }
    /^e1000e_core_write/ && /register 0x2800,/ { print is_reset ? "[trace] was reset" : "[trace] was not reset" }' "$TRACE" >> "$LOG"
expect "^\[trace\] was stopped" "the network card is stopped before it uses memory"
expect_no "^\[trace\] was running" "...every time"
expect "^\[trace\] was reset" "...and reset before it gets new rings"
expect_no "^\[trace\] was not reset" "...every time"
expect "e1000: interrupt-driven RX enabled \(message to vector" "a card that can send messages is asked for them"
expect "^\[e1000\] [1-9][0-9]* interrupts" "...and they arrive"
finish "a card that the kernel before left running"
