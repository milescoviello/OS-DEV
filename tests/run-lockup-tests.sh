#!/bin/sh
set -e
. "$(dirname "$0")/guest.sh"

boot "watchdog stucktest nonetdemo" 90 "LOCKUP" -machine q35 -action shutdown=poweroff
failed=0
expect "lockup watch: a restart after 15 s without a tick" "the watch runs"
expect "LOCKUP: no tick for 15 s" "a CPU that waits with interrupts off is noticed"
expect "lock_up" "...and the report says where it is"
left=300
while readlink "/proc/$guest/exe" >/dev/null && [ $left -gt 0 ]; do left=$((left - 1)); sleep 0.2; done
[ $left -gt 0 ] && echo "  ok: the machine restarts" || { echo "  FAIL: it did not restart"; failed=1; }

boot "watchdog nonetdemo netcon" 60 "launching the desktop" -machine q35
sleep 20
expect_no "LOCKUP|PANIC" "a machine that works goes on"
finish "a machine that stands still"
