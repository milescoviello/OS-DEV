#!/bin/sh
set -e
. "$(dirname "$0")/guest.sh"

boot "watchdog stucktest nonetdemo" 90 "LOCKUP" -machine q35 -action shutdown=poweroff
failed=0
expect "lockup watch: a restart after 15 s without a tick" "the watch runs"
expect "LOCKUP: no tick for 15 s" "a CPU that waits with interrupts off is noticed"
expect "lock_up" "...and the report says where it is"
expect_restart() {
	left=300
	while readlink "/proc/$guest/exe" >/dev/null && [ $left -gt 0 ]; do left=$((left - 1)); sleep 0.2; done
	[ $left -gt 0 ] && echo "  ok: $1" || { echo "  FAIL: it did not restart"; failed=1; }
}
expect_restart "the machine restarts"

boot "watchdog stucktest nonetdemo" 60 "a lockup stays" -machine q35,hpet=off -global ICH9-LPC.noreboot=false \
	-action shutdown=poweroff
expect "hardware watch: a restart after 30 s" "the timer of the chipset runs"
expect_restart "it restarts a machine that nothing else can"

KEEPS_RESTARTING="-action reboot=reset"
boot "watchdog stucktest nonetdemo" 90 "\[last\] +watchdog: rebooting" -machine q35
KEEPS_RESTARTING=""
expect "\[last\] the kernel before this one ended without a goodbye" "the next kernel notices that this one did not end by itself"
expect "\[last\] .*lock_up" "...and shows where it was"

KEEPS_RESTARTING="-action reboot=reset"
boot "nonetdemo lxdesktop trial=12" 90 "a restart with the power cut" -machine q35
KEEPS_RESTARTING=""
expect "\[trial\] nobody kept this kernel: a restart" "a kernel that nobody can use restarts the machine"
expect "\[last\] .*nobody kept this kernel" "...the next one still has its log"
expect "nobody could use the kernel before this one either" "...and after a second one, the power is cut for a moment"

boot "watchdog nonetdemo netcon" 60 "launching the desktop" -machine q35 -global ICH9-LPC.noreboot=false
sleep 40
expect_no "LOCKUP|PANIC" "a machine that works goes on"
finish "a machine that stands still"
