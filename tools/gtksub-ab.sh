#!/bin/sh
set -e
cd "$(dirname "$0")/.."
H=${PVE_HOST:?set PVE_HOST to the Proxmox host}
VMID=${VMID:-122}
D=${PVE_DIR:-/root/osdev}
SSH="ssh -o BatchMode=yes root@$H"
S=${SCRATCH:-/tmp/claude-1000/-home-miles-OS-DEV/026bcdb5-8d88-4ad7-9f23-58649bf4f353/scratchpad}/gtksub
mkdir -p "$S"

arm() {                       # arm <name> <append-flag>
    echo "########## $1 (-append $2)"
    WAIT=full NOBUILD=1 APPEND="ffwl $2 nonetdemo" CORES=${CORES:-4} CAP=${CAP:-200} \
        tools/pve-run.sh >"$S/$1-run.txt" 2>&1 &
    RUN=$!
    T0=$(date -u +%s); i=0
    while [ $i -lt 180 ]; do
        if $SSH "[ \"\$(stat -c %Y $D/boot.log 2>/dev/null || echo 0)\" -ge $T0 ] && \
                 grep -aq 'LXGTK3: window shown' $D/boot.log 2>/dev/null"; then break; fi
        sleep 3; i=$((i+3))
    done
    [ $i -lt 180 ] || { echo "  FAIL: no lxgtk3 window in ${i}s"; wait $RUN; return 1; }
    sleep 6

    GEO=$($SSH "grep -a 'desktop window for client' $D/boot.log | grep -a OSDEV-GTK3 | tail -1")
    echo "  $GEO"
    CX=$(echo "$GEO" | sed -E 's/.*content origin ([0-9]+),([0-9]+).*/\1/')
    CY=$(echo "$GEO" | sed -E 's/.*content origin ([0-9]+),([0-9]+).*/\2/')
    WW=$(echo "$GEO" | sed -E 's/.*slot [0-9]+: ([0-9]+)x([0-9]+) .*/\1/')
    WH=$(echo "$GEO" | sed -E 's/.*slot [0-9]+: ([0-9]+)x([0-9]+) .*/\2/')
    case "$CX$CY$WW$WH" in *[!0-9]*|"") echo "  FAIL: could not parse geometry"; wait $RUN; return 1;; esac
    PX=$(( CX + WW / 2 )); PY=$(( CY + WH / 2 ))
    AX=$(( PX * 32767 / 1280 )); AY=$(( PY * 32767 / 960 ))
    echo "  clicking the button centre at screen $PX,$PY (tablet $AX,$AY)"

    { printf '{"execute":"qmp_capabilities"}\n'
      printf '{"execute":"input-send-event","arguments":{"events":[{"type":"abs","data":{"axis":"x","value":%s}},{"type":"abs","data":{"axis":"y","value":%s}}]}}\n' "$AX" "$AY"
      sleep 2
      printf '{"execute":"input-send-event","arguments":{"events":[{"type":"btn","data":{"down":true,"button":"left"}}]}}\n'
      sleep 1
      printf '{"execute":"input-send-event","arguments":{"events":[{"type":"btn","data":{"down":false,"button":"left"}}]}}\n'
      sleep 2; } | $SSH "socat - UNIX-CONNECT:/var/run/qemu-server/$VMID.qmp" >/dev/null 2>&1 || true
    sleep 8

    $SSH "grep -a 'LXGTK3' $D/boot.log | tail -8"
    if $SSH "grep -aq 'LXGTK3-CLICKED' $D/boot.log"; then echo "  => CLICK REACHED THE BUTTON"
    else echo "  => NO CLICK (the button never fired)"; fi
    $SSH "grep -ao 'ptr fwd: [^|]*' $D/boot.log | tail -1" | sed 's/^/  /'
    wait $RUN 2>/dev/null || true
    scp -q "root@$H:$D/boot.log" "$S/$1.log"
    echo
}

[ -n "${ARMS:-}" ] || ARMS="A-plain:lxgtk3 B-subsurf:gtksub"
for a in $ARMS; do arm "${a%%:*}" "${a##*:}"; done
echo "==> logs in $S"
