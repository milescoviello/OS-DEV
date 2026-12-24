#!/bin/sh
set -e
cd "$(dirname "$0")/.."
NODE=${PVE_HOST:?set PVE_HOST to the Proxmox host}
CAP=${CAP:-160}

[ -x tools/pve-run.sh ] || { echo "SKIP: udp port test (no tools/pve-run.sh)"; exit 0; }

echo "booting OS-DEV on $NODE with 8 cores and opening 480 datagram sockets at once..."
WAIT=full NOBUILD=${NOBUILD:-1} APPEND="lxport lxout nonetdemo" CORES=8 CAP="$CAP" \
    tools/pve-run.sh >/dev/null 2>&1 || true

LOG=$(ssh -o BatchMode=yes "root@$NODE" "tr -d '\r\000' < /root/osdev/boot.log" 2>/dev/null || true)
[ -n "$LOG" ] || { echo "FAIL: udp port test: no boot log came back"; exit 1; }

if ! printf '%s\n' "$LOG" | grep -q 'LXPORT:.*socket(s) open'; then
    echo "FAIL: the probe never reported -- it did not run to completion:"
    printf '%s\n' "$LOG" | grep -a 'LXPORT\|lxport exit' | head -5 | sed 's/^/      /'
    exit 1
fi

if printf '%s\n' "$LOG" | grep -q 'LXPORT-OK'; then
    printf '%s\n' "$LOG" | grep -a 'LXPORT-OK' | head -1 | sed 's/^/  ok: /'
    echo "PASS: no two live datagram sockets share a local port"
    exit 0
fi

echo "FAIL: the allocator handed one port to two live sockets:"
printf '%s\n' "$LOG" | grep -a 'LXPORT' | head -8 | sed 's/^/      /'
exit 1
