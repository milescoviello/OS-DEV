#!/bin/sh
# Logins are by key only, because root has no password.
. /etc/profile.d/osdev.sh
mkdir -p /run /tmp /var/log
/usr/sbin/dropbear -E -s -r /etc/dropbear/host_key -P /run/dropbear.pid 2>/var/log/dropbear.log
osboot --watch &
[ -z "$1" ] || exec "$@"
