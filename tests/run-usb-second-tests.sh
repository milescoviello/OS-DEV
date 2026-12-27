#!/bin/sh
set -e
. "$(dirname "$0")/guest.sh"
"$QEMU" -device help 2>/dev/null | grep -q "qemu-xhci" || skip "this QEMU has no qemu-xhci"

STICK=$(mktemp /tmp/osdev_stick.XXXXXX.img)
trap 'code=$?; stop; rm -f "$LOG" "$STICK"; exit $code' EXIT
printf 'THE SECOND DEVICE' > "$STICK"
truncate -s 16M "$STICK"

boot "nodisk nonetdemo" 60 "launching the desktop" -device qemu-xhci,id=usb,p2=4,p3=0 \
    -device usb-tablet,bus=usb.0,port=1 -device usb-kbd,bus=usb.0,port=2 \
    -drive id=stick,file="$STICK",format=raw,if=none -device usb-storage,bus=usb.0,port=4,drive=stick
expect "\[xhci\] port [0-9]*: idVendor=0627 .* is a keyboard" "the first devices are no disks"
expect "\[xhci\] port [0-9]*: idVendor=46f4 .* is the disk xhci" "the disk is behind them"
expect "\[xhci\] sector 0 .*\|THE SECOND DEVIC\|" "it can be read"
expect_no "\[xhci\] write round-trip" "nodisk writes nothing to it"
finish "a USB disk that is not the first device"
