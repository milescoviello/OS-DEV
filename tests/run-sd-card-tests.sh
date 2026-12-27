#!/bin/sh
set -e
. "$(dirname "$0")/guest.sh"
command -v socat >/dev/null 2>&1 || skip "socat not found"
"$QEMU" -device help 2>/dev/null | grep -q '"sdhci-pci"' || skip "this QEMU has no sdhci-pci"

FILES=$(mktemp -d /tmp/osdev_card.XXXXXX)
trap 'code=$?; stop; rm -f "$LOG"; rm -rf "$FILES"; exit $code' EXIT
for card in one:64M two:8G; do
    printf 'THE CARD %s' "${card%:*}" > "$FILES/${card%:*}.img"
    truncate -s "${card#*:}" "$FILES/${card%:*}.img"
done

monitor() { printf '%s\n' "$@" | socat - UNIX-CONNECT:"$FILES/monitor" >/dev/null; }
wait_for() {
    left=100
    until [ "$(grep -acE "$1" "$LOG")" -ge "$2" ] || [ $left -eq 0 ]; do left=$((left - 1)); sleep 0.2; done
}

boot nonetdemo 60 "launching the desktop" -monitor unix:"$FILES/monitor",server,nowait -device sdhci-pci \
    -drive id=card,file="$FILES/one.img",format=raw,if=none -device sd-card,drive=card
expect "sd-card: 'QEMU!', 64 MiB" "a small card says its size"
expect "durability on sd-card lba 131071: OK" "its last sector is written and read again"
monitor "eject -f card"
wait_for "sd-card: the card is gone" 1
expect "sd-card: the card is gone" "it is pulled out"
monitor "change card $FILES/one.img raw"
wait_for "sd-card: 'QEMU!', 64 MiB" 2
if [ "$(grep -ac "sd-card: 'QEMU!', 64 MiB" "$LOG")" = 2 ]; then
    echo "  ok: it gets its place again when it comes back"
else
    echo "  FAIL: the card that comes back"; failed=1
fi

boot nonetdemo 60 "launching the desktop" -device sdhci-pci \
    -drive id=card,file="$FILES/two.img",format=raw,if=none -device sd-card,drive=card
expect "sd-card: 'QEMU!', 8192 MiB" "a large card says its size in another way"
expect "durability on sd-card lba 16777215: OK" "its last sector is written and read again"
finish "memory cards"
