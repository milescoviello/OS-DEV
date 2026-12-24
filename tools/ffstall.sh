#!/bin/bash
set -e
cd "$(dirname "$0")/.."
H=${PVE_HOST:?set PVE_HOST to the Proxmox host}; V=${VMID:-122}; D=/root/osdev
SSH="ssh -o BatchMode=yes root@$H"
Q="socat - UNIX-CONNECT:/var/run/qemu-server/$V.qmp"

SITES=${SITES:-"https://example.com https://example.org https://www.iana.org https://www.rfc-editor.org https://www.w3.org https://www.kernel.org"}
: > ffurl.txt; for u in $SITES; do printf '%s\n' "$u" >> ffurl.txt; done
echo "==> $(grep -c . ffurl.txt) tabs"

APPEND="ffshow ffurl nonetdemo" CORES=8 MEM=8192 PVE_HOST="$H" VMID="$V" \
  NOBUILD="${NOBUILD:-0}" tools/pve-show.sh >/dev/null

STATE=$($SSH '
  n=0; while [ $n -lt 150 ]; do
    grep -aq "desktop window for client.*Firefox" '"$D"'/boot.log 2>/dev/null && { echo WINDOW; exit 0; }
    grep -aq "CRASHED with signal\|KERNEL PANIC" '"$D"'/boot.log 2>/dev/null && { echo DIED; exit 0; }
    n=$((n+1)); sleep 2; done; echo TIMEOUT' 2>/dev/null | tail -1)
echo "==> window: $STATE"
[ "$STATE" = DIED ] && exit 1
echo "==> letting six tabs finish loading (${LOAD:-90}s)"
sleep "${LOAD:-90}"

abs() { printf '{"execute":"qmp_capabilities"}\n{"execute":"input-send-event","arguments":{"events":[{"type":"abs","data":{"axis":"x","value":%s}},{"type":"abs","data":{"axis":"y","value":%s}}]}}\n' "$1" "$2" | $SSH "$Q" >/dev/null 2>&1; }
click() { abs "$1" "$2"; sleep 0.4
  printf '{"execute":"qmp_capabilities"}\n{"execute":"input-send-event","arguments":{"events":[{"type":"btn","data":{"down":true,"button":"left"}}]}}\n' | $SSH "$Q" >/dev/null 2>&1; sleep 0.3
  printf '{"execute":"qmp_capabilities"}\n{"execute":"input-send-event","arguments":{"events":[{"type":"btn","data":{"down":false,"button":"left"}}]}}\n' | $SSH "$Q" >/dev/null 2>&1; }
wheel() { printf '{"execute":"qmp_capabilities"}\n{"execute":"input-send-event","arguments":{"events":[{"type":"btn","data":{"down":true,"button":"%s"}}]}}\n{"execute":"input-send-event","arguments":{"events":[{"type":"btn","data":{"down":false,"button":"%s"}}]}}\n' "$1" "$1" | $SSH "$Q" >/dev/null 2>&1; }

MARK_N=$($SSH "grep -ac '\[inputlat\]' $D/boot.log 2>/dev/null; true" | head -1)
case "$MARK_N" in ''|*[!0-9]*) MARK_N=0 ;; esac

echo
echo "=== tab-switch input -> repaint, six live tabs, eight cores ==="
echo "    (clicks only: nothing here can legitimately fail to repaint)"
for t in 1 2 3 4 5 0; do
    px=$(( 90 + t * 150 )); py=56
    click $(( px * 32768 / 1280 )) $(( py * 32768 / 960 ))
    sleep 2
done
sleep 3
$SSH "grep -a '\[inputlat\]' $D/boot.log | tr -d '\000'" 2>/dev/null | tail -n +"$((MARK_N+1))" | tail -4
echo
echo "    6 clicks sent. A sample count below 6 means a click did not repaint."
$SSH "grep -a 'ptr fwd:' $D/boot.log | tr -d '\000' | tail -1" 2>/dev/null
[ "${KEEP:-0}" = 1 ] || $SSH "qm stop $V" >/dev/null 2>&1 || true
