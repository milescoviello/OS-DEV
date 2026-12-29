#!/bin/sh
set -e
. "$(dirname "$0")/guest.sh"

boot nonetdemo 300 "launching the desktop" -m 256M \
    -device intel-hda -device hda-output,audiodev=out -audiodev none,id=out
expect "HDA audio: codec=0 pin=3 converter=2 is Line" "the way to the output is found"
expect "STATESTS=[0-9a-fA-F]+ codec=[0-9]+ vendor=" "it lists its codec"
expect "audio output: hda" "the system plays through it"
expect "DMA ADVANCING" "the card reads the sound"
expect "launching the desktop environment" "the system goes on"
expect_no "STALLED|PANIC|unhandled (interrupt|excep)" "nothing went wrong"

[ -f "$EXT2" ] && "$QEMU" -cpu help | grep -qE "^(x86)? +max " \
    || { echo "SKIP: sound of Linux programs (no $EXT2, or no -cpu max)"; finish "sound"; }

# The guest's clock follows what it executes, or a busy host would leave gaps in the recording. That needs QEMU without KVM.
QEMU=qemu-system-x86_64
CLOCK="-icount shift=3,sleep=off"
RECORDING=$(mktemp /tmp/osdev_sound.XXXXXX.wav)
trap 'code=$?; stop; rm -f "$LOG" "$RECORDING"; exit $code' EXIT
for card in "intel-hda -device hda-output,audiodev=out" AC97,audiodev=out; do
    boot "run=/lxprobes,lxsound lxout nonetdemo" 60 "^LXSOUND: (ALL PASSED|[0-9]+ FAILED)" $CLOCK -cpu max -m 1G -device $card \
        -audiodev wav,id=out,path="$RECORDING",out.frequency=48000 -drive file="$EXT2",format=raw,if=ide
    expect_probes LXSOUND
    # QEMU completes the recording when it ends by itself.
    kill "$guest" && wait "$guest" || true
    guest=""
    python3 tests/check_tone.py "$RECORDING" || failed=1
done
boot "run=/lxprobes,lxsound lxout nonetdemo" 60 "^LXSOUND: (ALL PASSED|[0-9]+ FAILED)" $CLOCK -cpu max -m 1G \
    -device intel-hda -device hda-duplex,audiodev=both -audiodev none,id=both -drive file="$EXT2",format=raw,if=ide
expect_probes LXSOUND
expect "LXSOUND: ok   half a second of recording" "a card with an input records while it plays"
finish "sound"
