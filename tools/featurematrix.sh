#!/bin/sh
set -e
cd "$(dirname "$0")/.."

CORES=${CORES:-8}
CAP=${CAP:-900}
row_cap() {
    case $1 in
        claude-edit) echo $((CAP < 700 ? 700 : CAP)) ;;
        *)           echo "$CAP" ;;
    esac
}
ROWS=${ROWS:-"gtk-input ff-local ff-net claude-ask claude-bash claude-edit"}
OUT=build/featurematrix.txt
LOGS=build/ablogs
mkdir -p "$LOGS"

if [ "${NOBUILD:-0}" != 1 ]; then
    make build/kernel32.elf >/dev/null
    make lxroot-ready    >/dev/null
fi

CRED=build/lxroot/root/.claude/.credentials.json
if [ -f "$CRED" ]; then
    if ! python3 - "$CRED" <<'PYEOF'
import json, sys, datetime
d = json.load(open(sys.argv[1]))['claudeAiOauth']
left = d['expiresAt']/1000 - datetime.datetime.now(datetime.UTC).timestamp()
print("    staged credential: %d min left" % (left/60))
sys.exit(0 if left > 300 else 1)
PYEOF
    then
        echo "    -> expired (or under 5 min). Restaging from the host and rebuilding the image."
        make lxroot-ready >/dev/null || exit 1
    fi
fi
PIN=$(md5sum build/kernel32.elf | cut -d' ' -f1)
echo "==> pinned $PIN, $CORES core(s), CAP=$CAP"
: > "$OUT"

row_append() {
    case $1 in
        gtk-input)   echo "ffwl lxgtk nonetdemo" ;;
        ff-local)    echo "ffwl lxout nonetdemo" ;;
        ff-net)      echo "ffnet lxout" ;;
        claude-ask)  echo "lxask lxout nonetdemo" ;;
        claude-bash) echo "lxbash lxout nonetdemo" ;;
        claude-edit) echo "lxedit lxout nonetdemo" ;;
    esac
}
row_marker() {
    case $1 in
        gtk-input)   echo "desktop window for client slot 1: .*Information" ;;
        ff-local)    echo "VERDICT: the PAGE is on screen" ;;
        ff-net)      echo "desktop window for client slot 1: .*Mozilla Firefox" ;;
        claude-ask)  echo "claude -p -> 0" ;;
        claude-bash) echo "OSDEV-BASH-OK" ;;
        claude-edit) echo "claude -p -> 0" ;;
    esac
}

for r in $ROWS; do
    NOW=$(md5sum build/kernel32.elf | cut -d' ' -f1)
    [ "$NOW" = "$PIN" ] || { echo "ABORT: kernel changed" | tee -a "$OUT"; exit 1; }
    A=$(row_append "$r"); M=$(row_marker "$r")
    RC=$(row_cap "$r")
    WAIT=full NOBUILD=1 APPEND="$A" CORES=$CORES CAP=$RC tools/pve-run.sh >/dev/null 2>&1
    L=$LOGS/feat-$r-c$CORES.log
    scp -q root@"${PVE_HOST:?set PVE_HOST to the Proxmox host}":/root/osdev/boot.log "$L"
    if grep -aqE "$M" "$L"; then V=PASS; else V=fail; fi
    printf '%-12s %-5s  crashed=%-3s  marker: %s\n' "$r" "$V" \
        "$(grep -aq 'CRASHED with signal' "$L" && echo YES || echo no)" "$M" | tee -a "$OUT"
done
echo "==> $OUT"
