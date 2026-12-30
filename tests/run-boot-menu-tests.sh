#!/bin/sh
set -e
. "$(dirname "$0")/guest.sh"
for tool in grub-mkstandalone mkfs.fat mcopy mke2fs debugfs sfdisk python3; do command -v $tool >/dev/null 2>&1 || skip "$tool not found"; done
"$QEMU" -cpu help | grep -qE "^(x86)? +max " || skip "this QEMU has no -cpu max"
FIRMWARE=
for place in /usr/share/edk2-ovmf /usr/share/OVMF; do
    for size in "" _4M; do [ ! -f "$place/OVMF_CODE$size.fd" ] || FIRMWARE="$place/OVMF_CODE$size.fd $place/OVMF_VARS$size.fd"; done
done
[ -n "$FIRMWARE" ] || skip "OVMF firmware not found"

FILES=$(mktemp -d /tmp/osdev_menu.XXXXXX)
trap 'code=$?; stop; rm -f "$LOG"; rm -rf "$FILES"; exit $code' EXIT
OPTIONS="nodisk nonetdemo lxout run=/usr/bin/bash,/say.sh"
FEATURES=^resize_inode,^dir_index,^ext_attr,^has_journal,^extent
mkdir "$FILES/root"
for tool in bash e2fsck blkid; do tools/stage-linux-tool.sh "$FILES/root" $tool >/dev/null; done
cat > "$FILES/root/say.sh" <<'SH'
read -r name < /name
read -r line < /proc/cmdline
[ ! -s /proc/needs_check ] || echo "[menu] the volume was not left properly"
case " $line " in *" repair "*)
    name="$name to repair"
    e2fsck -f -y "$(blkid -L osdev-root)"
    echo "[menu] e2fsck ends with $?";;
esac
echo "[menu] this is $name"
SH
image() {
    echo "$1" > "$FILES/root/name"
    mke2fs -F -q -b 4096 -O $FEATURES ${3:+-L $3} -d "$FILES/root" "$FILES/$1.img" "$2"
}
image memory 64M
image rescue 64M
tools/pack-image.py "$FILES/rescue.img" "$FILES/rescue.packed" >/dev/null
make -s CLAUDE_CREDS= usb LINUX_IMG="$FILES/memory.img" USB="$FILES/usb" USB_OPTIONS="$OPTIONS" >/dev/null

mkdir "$FILES/root/boot"
cp "$KERNEL" "$FILES/root/boot/kernel32.elf"
cp "$KERNEL" "$FILES/root/boot/rescue.elf"
mv "$FILES/rescue.packed" "$FILES/root/boot/rescue.img"
cp tools/dev-disk/boot.cfg "$FILES/root/boot/boot.cfg"
echo "set options=\"$OPTIONS\"" > "$FILES/root/boot/options.cfg"
(cd "$FILES/root/boot" && sha256sum kernel32.elf > kernel32.sums && sha256sum rescue.elf rescue.img > rescue.sums)
environment() { python3 -c "import sys; sys.stdout.buffer.write(b'# GRUB Environment Block\ntries=$1\nrescue=$2\nrepair=$3\n'.ljust(1024, b'#'))"; }
environment 2 0 0 > "$FILES/root/boot/grubenv"
image stick 256M osdev-root

STICK="$FILES/disk.img"
START=294912
truncate -s 448M "$STICK"
printf 'label: gpt\nstart=2048, size=292864, type=U\nstart=%s, type=L\n' $START | sfdisk -q "$STICK"
mkfs.fat -F 16 -n OSDEV --offset 2048 "$STICK" 146432 >/dev/null
mcopy -s -i "$STICK@@1M" "$FILES/usb/EFI" "$FILES/usb/osdev" ::/
dd if="$FILES/stick.img" of="$STICK" bs=1M seek=$((START / 2048)) conv=notrunc status=none

on_stick() {
    dd if="$STICK" of="$FILES/stick.img" bs=1M skip=$((START / 2048)) count=256 status=none
    printf '%s\n' "$@" | debugfs -w "$FILES/stick.img" >/dev/null 2>&1
    dd if="$FILES/stick.img" of="$STICK" bs=1M seek=$((START / 2048)) conv=notrunc status=none
}
ask_for() {
    environment "$@" > "$FILES/asked"
    on_stick "rm /boot/grubenv" "write $FILES/asked /boot/grubenv"
}
damage() {
    head -c 5000000 /dev/zero | tr '\0' x > "$FILES/other"
    on_stick "rm /boot/$1" "write $FILES/other /boot/$1"
}

starts() {
    # shellcheck disable=SC2086
    set -- "$1" "$2" $FIRMWARE
    cp "$4" "$FILES/vars.fd"
    stop
    judge
    boots=$((boots + 1))
    : > "$LOG"
    "$QEMU" -accel kvm -accel tcg -cpu max -machine q35 -smp 2 -m 2G -no-reboot -display none -serial file:"$LOG" \
        -drive if=pflash,format=raw,readonly=on,file="$3" -drive if=pflash,format=raw,file="$FILES/vars.fd" \
        -device qemu-xhci -drive if=none,id=stick,format=raw,file="$STICK" -device usb-storage,drive=stick,bootindex=1 \
        >/dev/null 2>"$ERRORS" &
    guest=$!
    left=450
    until grep -aqE "^\[menu\] this is|KERNEL PANIC" "$LOG" || [ $left -eq 0 ]; do
        kill -0 "$guest" 2>/dev/null || { echo "  FAIL: QEMU ended: $(tail -n 1 "$ERRORS")"; failed=1; break; }
        left=$((left - 1)); sleep 0.2
    done
    sleep 0.3
    expect "^\[menu\] this is $1.?\$" "$2"
}

starts stick "the first start is the system on the stick"
expect_no "not left properly" "...with its volume in order"
starts stick "...and the second, when nobody was content with the first"
expect "not left properly" "...which knows that the machine was cut off"
starts rescue "the third is the small system for repairs"
starts memory "the fourth is the one from the boot volume"
starts stick "...and then all of it begins again"
ask_for 2 1 0
starts rescue "the small system can be asked for"
starts stick "...once"
ask_for 2 0 1
starts "rescue to repair" "...and so can a repair of the volume"
expect "^\[menu\] e2fsck ends with [01]" "...by e2fsck"
starts stick "...once"
expect_no "not left properly" "...and the volume is in order again"
damage kernel32.elf
starts rescue "a damaged kernel is not started"
damage rescue.img
ask_for 0 0 0
starts memory "...and neither is a damaged rescue system"
finish "the boot menu goes on to the next system"
