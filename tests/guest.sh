cd "$(dirname "$0")/.."
QEMU=${QEMU:-qemu-system-x86_64}
KERNEL=build/kernel32.elf
DISK=build/fat.img
EXT2=build/ext2.img
LOG=$(mktemp /tmp/osdev.XXXXXX.log)
ERRORS=$LOG.qemu
guest=""
failed=0
failures=0
boots=0

skip() { echo "SKIP: $1"; exit 0; }
stop() { [ -z "$guest" ] || { kill -9 "$guest"; wait "$guest"; } 2>/dev/null || true; guest=""; rm -f "$ERRORS"; }
judge() {
    [ $failed -eq 0 ] && return
    failures=$((failures + failed)) failed=0
    mkdir -p build/failed && cp "$LOG" "build/failed/$(basename "$0" .sh)-$boots.log"
}
trap 'code=$?; stop; rm -f "$LOG"; exit $code' EXIT
command -v "$QEMU" >/dev/null 2>&1 || skip "$QEMU not found"

wait_until_quiet() {
    size=-1
    until [ "$size" = "$(wc -c < "$LOG")" ]; do size=$(wc -c < "$LOG"); sleep 2; done
}

boot() {
    options=$1 seconds=$2 end=$3
    left=$((seconds * 5))
    shift 3
    stop
    judge
    boots=$((boots + 1))
    : > "$LOG"
    echo "booting with $options..."
    "$QEMU" -snapshot ${KEEPS_RESTARTING:--no-reboot} -no-shutdown -smp 4 -kernel "$KERNEL" -append "$options" \
        -drive file="$DISK",format=raw,if=ide -display none -serial file:"$LOG" "$@" >/dev/null 2>"$ERRORS" &
    guest=$!
    [ -n "$KEEPS_RESTARTING" ] || end="$end|KERNEL PANIC"
    until grep -aqE "$end" "$LOG"; do
        left=$((left - 1))
        kill -0 "$guest" 2>/dev/null || { echo "  FAIL: QEMU ended: $(tail -n 1 "$ERRORS")"; failed=1; break; }
        [ $left -gt 0 ] || { echo "  FAIL: no line with $end"; failed=1; break; }
        sleep 0.2
    done
    [ -z "$KEEPS_RESTARTING" ] || return 0
    ! grep -aq "KERNEL PANIC" "$LOG" || wait_until_quiet
    ! grep -aA2 "KERNEL PANIC" "$LOG" || failed=1
}

expect() {
    if grep -aqE -- "$1" "$LOG"; then echo "  ok: $2"; else echo "  FAIL: $2"; failed=1; fi
}

expect_no() {
    if grep -aE -m3 -- "$1" "$LOG"; then echo "  FAIL: $2"; failed=1; else echo "  ok: $2"; fi
}

expect_probes() {
    for name in "$@"; do
        if grep -aqE "^$name: ALL PASSED" "$LOG"; then
            echo "  ok: $name, $(grep -ac "^$name: ok " "$LOG") checks"
        else
            echo "  FAIL: $name"; grep -aE "^$name: (FAIL|[0-9])|panicked" "$LOG" | head -5; failed=1
        fi
    done
}

finish() {
    judge
    [ $failures -eq 0 ] && { echo "PASS: $1"; exit 0; }
    echo "FAIL: $1 (the logs are in build/failed)"
    exit 1
}
