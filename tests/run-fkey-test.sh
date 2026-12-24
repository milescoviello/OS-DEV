#!/bin/sh
set -e
cd "$(dirname "$0")/.."
H=${PVE_HOST:?set PVE_HOST to the Proxmox host}
VMID=${VMID:-122}
D=${PVE_DIR:-/root/osdev}
SSH="ssh -o BatchMode=yes root@$H"

WAIT=none NOBUILD=${NOBUILD:-0} APPEND="ffwl lxgtk3 nonetdemo" CORES=${CORES:-4} \
    CAP=${CAP:-200} tools/pve-run.sh >/dev/null 2>&1 &
RUN=$!

T0=$(date -u +%s)
i=0
while [ $i -lt 180 ]; do
    if $SSH "[ \"\$(stat -c %Y $D/boot.log 2>/dev/null || echo 0)\" -ge $T0 ] && \
             grep -aq 'LXGTK3: window shown' $D/boot.log 2>/dev/null"; then break; fi
    sleep 3; i=$((i+3))
done
if [ $i -ge 180 ]; then echo "FKEY: FAIL -- lxgtk3 never showed a window"; wait $RUN; exit 1; fi
echo "    lxgtk3 window at ~${i}s"
sleep 4

for k in f11 pgdn f5 home; do
    $SSH "echo 'sendkey $k' | qm monitor $VMID >/dev/null 2>&1"
    sleep 2
done
sleep 6
$SSH "grep -a 'LXGTK3-KEY' $D/boot.log | tail -12" > /tmp/fkey.$$ || true
KV=$(cat /tmp/fkey.$$ | sed -E 's/.*keyval ([0-9]+).*/\1/' | tr '\n' ' ')
rm -f /tmp/fkey.$$
echo "    keyvals seen: $KV"

RC=0
for want in 65480:F11 65366:Page_Down 65474:F5 65360:Home; do
    v=${want%%:*}; n=${want##*:}
    case " $KV " in
        *" $v "*) echo "    ok: $n reached the client" ;;
        *)        echo "    FAIL: $n did NOT reach the client (keyval $v absent)"; RC=1 ;;
    esac
done
wait $RUN 2>/dev/null || true
[ $RC = 0 ] && echo "FKEY: ok -- function and navigation keys reach a GTK3 client" \
            || echo "FKEY: FAIL"
exit $RC
