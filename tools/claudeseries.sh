#!/bin/sh
set -e
cd "$(dirname "$0")/.."

MODE=${MODE:-lxask}
N=${N:-3}
CORES=${CORES:-8}
CAP=${CAP:-900}          # a 214 MB Bun binary starting up, then a network round trip
OUT=build/claude-$MODE.txt
LOGS=build/ablogs
mkdir -p "$LOGS"

if [ "${NOBUILD:-0}" != 1 ]; then
    make build/kernel32.elf >/dev/null
    make lxroot-ready   >/dev/null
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
echo "==> pinned $PIN, mode $MODE, $N boot(s), $CORES core(s), CAP=$CAP"
: > "$OUT"

i=1
while [ "$i" -le "$N" ]; do
    NOW=$(md5sum build/kernel32.elf | cut -d' ' -f1)
    [ "$NOW" = "$PIN" ] || { echo "ABORT: kernel changed" | tee -a "$OUT"; exit 1; }
    WAIT=full NOBUILD=1 APPEND="$MODE lxout nonetdemo" CORES=$CORES CAP=$CAP \
        tools/pve-run.sh >/dev/null 2>&1
    L=$LOGS/claude-$MODE-c$CORES-r$i.log
    scp -q root@"${PVE_HOST:?set PVE_HOST to the Proxmox host}":/root/osdev/boot.log "$L"
    printf '%s r%s: exit=%-4s t=%-5s bashok=%s crashed=%s | %s\n' "$MODE" "$i" \
      "$(grep -aqiE "hit your (session|usage) limit|usage limit reached" "$L" && echo LIMIT \
         || grep -ao 'claude -p -> -\?[0-9]*' "$L" | tail -1 | awk '{print $NF}')" \
      "$(tr -d '\0' < "$L" | awk '/claude -p ->/{print (last==""?"<60s":last); exit} /runsync\] t=/{match($0,/t=[0-9]+s/); last=substr($0,RSTART+2,RLENGTH-2)}')" \
      "$(grep -aq 'OSDEV-BASH-OK' "$L" && echo YES || echo no)" \
      "$(grep -aq 'CRASHED with signal' "$L" && echo YES || echo no)" \
      "$(grep -a '^\[fs\] superblock' "$L" | tail -1 | sed -E 's/^\[fs\] //; s/\| refused.*//' \
         | grep . || echo 'NO [fs] LINE -- that health line is printed by the ffshow watcher, which these modes do not start')" \
      | tee -a "$OUT"
    grep -a 'ext2 GDT self-test' "$L" | tail -1 | sed 's/^/  /' | tee -a "$OUT"
    grep -aE '^\[lxask\]|^\[lxclaude\]' "$L" | tail -4 | sed 's/^/  /' | tee -a "$OUT"
    i=$((i+1))
done
echo "==> $OUT"
