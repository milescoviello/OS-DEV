#!/bin/sh
set -e
cd "$(dirname "$0")/.."

ARM=${ARM:?set ARM to the -append flag under test, e.g. ARM=nopathcache}
N=${N:-3}
CORES=${CORES:-8}
CAP=${CAP:-380}
BASE=${BASE:-"ffwl lxout nonetdemo"}
OUT=build/abtest-$ARM.txt
LOGS=build/ablogs
mkdir -p "$LOGS"

if [ "${NOBUILD:-0}" != 1 ]; then
    echo "==> building"
    make build/kernel32.elf >/dev/null
    make lxroot-ready >/dev/null
fi
PIN=$(md5sum build/kernel32.elf | cut -d' ' -f1)
echo "==> pinned to $PIN, $N boot(s) per arm, $CORES core(s), CAP=$CAP"
: > "$OUT"

row() {   # $1 = tag, $2 = log
    L=$2
    printf '%-18s page=%-3s samples=%-3s crashed=%s refused=%s badblk=%-8s itable=%-5s groups=%-4s page_ms=%-7s kstack=%s\n' \
      "$1" \
      "$(grep -ac 'VERDICT: the PAGE is on screen' "$L")" \
      "$(grep -ac '^\[page\] client ' "$L")" \
      "$(grep -aq 'CRASHED with signal' "$L" && echo YES || echo no)" \
      "$(grep -ac 'DEVICE failure, not an' "$L")" \
      "$(grep -ao 'bad block pointers rejected [0-9]*' "$L" | tail -1 | awk '{print $NF}')" \
      "$(grep -ao 'inode tables rejected [0-9]*' "$L" | tail -1 | awk '{print $NF}')" \
      "$(grep -ao 'out-of-range groups [0-9]*' "$L" | tail -1 | awk '{print $NF}')" \
      "$(grep -a 'PAGE ON SCREEN at' "$L" | head -1 | sed -E 's/.*at ([0-9]+) ms.*/\1/')" \
      "$(grep -a 'kstack' "$L" | tail -1 | sed -E 's/.*kstack *([0-9]+) byte.*/\1/')" | tee -a "$OUT"
}

for arm in baseline "$ARM"; do
    EXTRA=""
    [ "$arm" = "$ARM" ] && EXTRA=" $ARM"
    i=1
    while [ "$i" -le "$N" ]; do
        NOW=$(md5sum build/kernel32.elf | cut -d' ' -f1)
        if [ "$NOW" != "$PIN" ]; then
            echo "ABORT: build/kernel32.elf changed ($PIN -> $NOW). Runs either side of"
            echo "       that are different kernels, which is not a series." | tee -a "$OUT"
            exit 1
        fi
        WAIT=full NOBUILD=1 APPEND="$BASE$EXTRA" CORES=$CORES CAP=$CAP tools/pve-run.sh >/dev/null 2>&1
        L=$LOGS/$arm-c$CORES-r$i.log
        scp -q root@"${PVE_HOST:?set PVE_HOST to the Proxmox host}":/root/osdev/boot.log "$L"
        row "$arm r$i" "$L"
        i=$((i+1))
    done
done
echo "==> $OUT"
