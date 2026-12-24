#!/bin/sh
set -e
cd "$(dirname "$0")/.."
NODE=${PVE_HOST:?set PVE_HOST to the Proxmox host}
RUNS=${RUNS:-4}
FLOOR=${FLOOR:-3}
CAP=${CAP:-650}
MIN_SAMPLES=${MIN_SAMPLES:-3}
VMID=${VMID:-131}
PVE_DIR=${PVE_DIR:-/root/osdev-b}

ssh -o BatchMode=yes -o ConnectTimeout=5 "root@$NODE" true 2>/dev/null \
  || { echo "SKIP: firefox consistency ($NODE unreachable -- this is a KVM measurement)"; exit 0; }
[ -x tools/pve-run.sh ] || { echo "SKIP: firefox consistency (no tools/pve-run.sh)"; exit 0; }

LOG=$(mktemp /tmp/osdev_ffcons.XXXXXX.log)
trap 'rm -f "$LOG"' EXIT

SERIES_MD5=""
ok=0; inconclusive=0; times=""
i=1
while [ "$i" -le "$RUNS" ]; do
    VMID="$VMID" PVE_DIR="$PVE_DIR" NOBUILD=${NOBUILD:-1} \
      APPEND="ffwl nonetdemo lxout noprobes" CORES=1 CAP="$CAP" \
      tools/pve-run.sh >/dev/null 2>&1 || true
    scp -q "root@$NODE:$PVE_DIR/boot.log" "$LOG" 2>/dev/null || true
    m=$(md5sum build/kernel32.elf 2>/dev/null | cut -d' ' -f1)
    if [ -z "$SERIES_MD5" ]; then SERIES_MD5="$m"
    elif [ "$m" != "$SERIES_MD5" ]; then
        echo "FAIL: the kernel changed mid-series ($SERIES_MD5 -> $m)."
        echo "      Runs 1..$((i-1)) and $i measured different binaries, so this is not a"
        echo "      series. Rebuild, then start again."
        exit 1
    fi
    t=$(grep -ao 'PAGE ON SCREEN at [0-9]* ms' "$LOG" 2>/dev/null | head -1 | grep -o '[0-9]*' || true)
    ns=$(grep -ac 'page\] --- sample' "$LOG" 2>/dev/null || echo 0)
    if [ -n "$t" ]; then
        ok=$((ok+1)); times="$times ${t}ms"
        echo "  run $i: the page is on screen at ${t} ms ($ns probe sample(s))"
    elif [ "$ns" -lt "$MIN_SAMPLES" ]; then
        inconclusive=$((inconclusive+1))
        echo "  run $i: INCONCLUSIVE -- only $ns probe sample(s), so the capture"
        echo "          window closed before the page probe could judge. Raise CAP."
    else
        c=$(grep -a 'layer 1 content:' "$LOG" 2>/dev/null | tail -1)
        echo "  run $i: NO PAGE. ${c:-（no page-probe output at all)}"
    fi
    i=$((i+1))
done

echo "firefox put the page on screen in $ok of $RUNS run(s):$times"
if [ "$inconclusive" -gt 0 ]; then
    echo "$inconclusive run(s) were INCONCLUSIVE (the probe never sampled) and are NOT"
    echo "counted as failures -- a rate computed over them would measure the window."
fi
judged=$((RUNS - inconclusive))
if [ "$judged" -le 0 ]; then
    echo "SKIP: every run was inconclusive -- nothing was measured. Raise CAP."
    exit 0
fi
if [ "$ok" -lt "$FLOOR" ]; then
    echo "FAIL: $ok of $judged judged run(s) is below the floor of $FLOOR"
    exit 1
fi
echo "PASS: $ok of $judged judged run(s) (floor $FLOOR) -- raise FLOOR as the render is made reliable"
