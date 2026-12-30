#!/bin/sh
# Logins are by key only, because root has no password.
. /etc/profile.d/osdev.sh
mkdir -p /run /tmp /var/log
osboot --repair < /dev/null > /var/log/repair.log 2>&1 && exit
# A program that has the console gets a window, and each login would open one.
/usr/sbin/dropbear -E -s -W 1048576 -r /etc/dropbear/host_key -P /run/dropbear.pid < /dev/null > /var/log/dropbear.log 2>&1
osboot --watch < /dev/null > /var/log/osboot.log 2>&1 &
x11 --wait < /dev/null > /var/log/x11.log 2>&1 &
wifi --known < /dev/null > /var/log/wifi.log 2>&1 &
repair() {
    volume=$(blkid -L osdev-root) || return
    e2fsck -f -y "$volume" > /run/e2fsck.log 2>&1
    mkdir -p /mnt && mount "$volume" /mnt && cp /run/e2fsck.log /mnt/var/log/ && umount /mnt
    reboot
}
! grep -qw repair /proc/cmdline || repair < /dev/null > /dev/null 2>&1 &
[ -z "$1" ] || exec "$@"
