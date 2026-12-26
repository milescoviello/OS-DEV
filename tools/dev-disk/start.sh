#!/bin/sh
# The first program of the disk. Logins are by key only, because the root account has no password.
. /etc/profile.d/osdev.sh
mkdir -p /run /tmp /var/log
/usr/sbin/dropbear -E -s -r /etc/dropbear/host_key -P /run/dropbear.pid 2>/var/log/dropbear.log
[ -z "$1" ] || exec "$@"
