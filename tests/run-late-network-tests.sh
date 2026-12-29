#!/bin/sh
set -e
. "$(dirname "$0")/guest.sh"
command -v socat >/dev/null 2>&1 || skip "socat not found"

FILES=$(mktemp -d /tmp/osdev_late.XXXXXX)
trap 'code=$?; stop; rm -f "$LOG"; rm -rf "$FILES"; exit $code' EXIT
tell() { printf '%s\n' "$@" | socat - UNIX-CONNECT:"$FILES/monitor" >/dev/null 2>&1; }
(
    until tell "set_link card off" "cont"; do sleep 0.1; done
) &
boot "netcon nodisk" 60 "\[netcon\] debug console" -S -monitor unix:"$FILES/monitor",server,nowait \
    -netdev user,id=net -device e1000,netdev=net,id=card
expect "\[netcon\] debug console .*tcp 0\.0\.0\.0:.*no lease" "without a router, there is no address"
expect_no "\[net\] lease:" "...and none is made up"
tell "set_link card on"
left=150
until grep -aq "\[net\] lease:" "$LOG" || [ $left -eq 0 ]; do left=$((left - 1)); sleep 0.2; done
expect "\[net\] lease: ip [0-9.]+/" "a router that comes later gives one"
finish "an address that comes late"
