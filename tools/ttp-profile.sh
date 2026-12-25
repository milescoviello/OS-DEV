#!/bin/bash
set -e
cd "$(dirname "$0")/.."
H=${PVE_HOST:?set PVE_HOST to the Proxmox host}; V=${VMID:-122}; D=/root/osdev
SSH="ssh -o BatchMode=yes -o ConnectTimeout=20 root@$H"

[ "${NOBOOT:-0}" = 1 ] || {
  : > ffurl.txt; printf '%s\n' "${URL:-https://example.com}" >> ffurl.txt
  echo "==> booting ${URL:-https://example.com}"
  T0=$(date -u +%s)
  WAIT=full APPEND="ffshow ffurl nonetdemo" CORES=8 MEM=8192 CAP=${CAP:-150} \
    tools/pve-run.sh > /tmp/ttp-run.txt 2>&1 || {
        echo "ttp-profile: pve-run.sh FAILED (exit $?):"; tail -5 /tmp/ttp-run.txt; exit 1; }
  LOGT=$($SSH "stat -c %Y $D/boot.log 2>/dev/null || echo 0")
  [ "$LOGT" -ge "$T0" ] || { echo "ttp-profile: boot.log is STALE (mtime $LOGT < start $T0) -- refusing"; exit 2; }
}

$SSH "grep -aE 'PAGE ON SCREEN|\[ff\] firefox pid|\[net\] t=|\[exec\] pid|desktop is taking over|\[resolver\]|\[sock\] connect' $D/boot.log | tr -d '\000'" > /tmp/ttp.txt 2>/dev/null || true
python3 - /tmp/ttp.txt <<'PY'
import re, sys
lines = open(sys.argv[1]).read().splitlines()
ev = []
for l in lines:
    m = re.search(r'\[net\] t=(\d+)ms connect -> ([0-9.]+):(\d+) = (\S+)', l)
    if m:
        ev.append((int(m.group(1)), f"connect {m.group(2)}:{m.group(3)} = {m.group(4)}")); continue
    m = re.search(r'PAGE ON SCREEN at (\d+) ms', l)
    if m: ev.append((int(m.group(1)), "*** PAGE ON SCREEN")); continue
ev.sort()
if not ev:
    print("no timeline events -- did the boot reach the page?"); raise SystemExit
print(f"{'t (ms)':>9}  {'gap':>8}  event")
prev = 0
big = []
for t, what in ev:
    gap = t - prev
    if gap >= 500: big.append((gap, prev, t, what))
    print(f"{t:>9}  {gap:>8}  {what}")
    prev = t
print()
print("GAPS OVER 500 ms, largest first -- this is where the wall clock went:")
for gap, a, b, what in sorted(big, reverse=True)[:10]:
    print(f"  {gap:>7} ms  {a} -> {b}  before: {what}")
PY
