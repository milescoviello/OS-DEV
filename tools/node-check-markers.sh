#!/bin/sh
set -e
cd "$(dirname "$0")/.."
PVE_HOST=${PVE_HOST:?set PVE_HOST to the Proxmox host}
PVE_DIR=${PVE_DIR:-/root/osdev}
LOG=/tmp/node-boot.log

SUITES="$*"
[ -n "$SUITES" ] || SUITES="tests/run-blockdev-tests.sh tests/run-ata-lba48-tests.sh tests/run-ide-dma-tests.sh tests/run-partition-tests.sh"

scp -q "root@$PVE_HOST:$PVE_DIR/boot.log" "$LOG" 2>/dev/null || {
    echo "SKIP: could not fetch $PVE_HOST:$PVE_DIR/boot.log"; exit 0; }

fail=0; n=0
for suite in $SUITES; do
    [ -f "$suite" ] || continue
    echo "== $suite"
    sed -n 's/^ *require *"\([^"]*\)".*/\1/p' "$suite" | while IFS= read -r m; do
        [ -n "$m" ] || continue
        if grep -aqF "$m" "$LOG"; then
            echo "   ok   $m"
        else
            echo "   MISS $m"
            echo miss >> "$LOG.miss"
        fi
    done
    n=$((n+1))
done
if [ -f "$LOG.miss" ]; then
    c=$(wc -l < "$LOG.miss"); rm -f "$LOG.miss"
    echo "FAIL: $c required marker(s) missing from the node's boot log"
    exit 1
fi
echo "PASS: every marker those suites require is present in the node's boot"
