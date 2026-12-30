#!/bin/sh
set -e
. "$(dirname "$0")/guest.sh"
for tool in socat python3; do command -v $tool >/dev/null 2>&1 || skip "$tool not found"; done
PORT=12329

FILES=$(mktemp -d /tmp/osdev_laptop.XXXXXX)
trap 'code=$?; stop; rm -f "$LOG"; rm -rf "$FILES"; exit $code' EXIT

ask() {
    python3 - "$PORT" "$@" <<'PY'
import socket, sys
with socket.create_connection(('127.0.0.1', int(sys.argv[1])), timeout=10) as console:
    def until_ready():
        text = b''
        while not text.endswith(b'netcon> ') and (part := console.recv(4096)): text += part
        return text.removesuffix(b'netcon> ').decode(errors='replace')
    until_ready()
    for line in sys.argv[2:]:
        console.sendall(line.encode() + b'\n')
        print(line.rsplit('/', 1)[-1], until_ready().strip())
PY
}

check_answers() {
    if [ "$1" = "$2" ]; then echo "  ok: $3"; else echo "  FAIL: $3"; echo "$2"; failed=1; fi
}

boot "nonetdemo netcon" 60 "\[netcon\] debug console" -no-reboot -action shutdown=poweroff \
    -acpitable file=tests/acpi/laptop.aml -monitor unix:"$FILES/monitor",server,nowait \
    -netdev user,id=net0,hostfwd=tcp:127.0.0.1:$PORT-:2323 -device e1000,netdev=net0
left=50
until grep -aq "ACPI: charger" "$LOG" || [ $left -eq 0 ]; do left=$((left - 1)); sleep 0.2; done
expect "charger Some\(true\), lid open Some\(true\), 1 of 1 batteries, 1 temperatures, brightness Some\(\(3, 5\)\)" \
    "the firmware's methods tell about the laptop"

supply=/sys/class/power_supply
check_answers "status Discharging
capacity 75
power_now 8000000
model_name OS-DEV battery
serial_number 42
online 1" "$(ask "cat $supply/BAT0/status" "cat $supply/BAT0/capacity" "cat $supply/BAT0/power_now" "cat $supply/BAT0/model_name" \
    "cat $supply/BAT0/serial_number" "cat $supply/AC/online")" "a program reads the battery and the charger"
check_answers "temp 41000
max_brightness 5
brightness 3" "$(ask "cat /sys/class/thermal/thermal_zone0/temp" "cat /sys/class/backlight/acpi_video0/max_brightness" \
    "cat /sys/class/backlight/acpi_video0/brightness")" "...the temperature and the brightness"

# A press in the first 3 s could be the one that turned the machine on, so it would not count. The clock of the guest can
# be a tenth too slow until it was corrected for the first time.
sleep 4
echo system_powerdown | socat - UNIX-CONNECT:"$FILES/monitor" >/dev/null
left=50
while kill -0 "$guest" 2>/dev/null && [ $left -gt 0 ]; do left=$((left - 1)); sleep 0.2; done
[ $left -gt 0 ] && echo "  ok: the power button turns the machine off" || { echo "  FAIL: the power button"; grep -a "\[acpi\]" "$LOG"; tail -n 5 "$LOG"; failed=1; }
finish "a laptop"
