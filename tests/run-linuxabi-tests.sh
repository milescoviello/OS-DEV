#!/bin/sh
set -e
. "$(dirname "$0")/guest.sh"
[ -f "$EXT2" ] || skip "no $EXT2"
LINUX="-drive file=$EXT2,format=raw,if=ide"
NETWORK="-netdev user,id=net0 -device e1000,netdev=net0"

boot lxabitest 300 "guest exited with status 42" -m 256M $LINUX $NETWORK
expect "^HELLOFREE: ALL PASSED" "a program without a library runs on a processor without AVX"
expect "guest exited with status 42" "its exit code arrives"
expect "TLB shootdown IPI: [0-9]+ core\(s\) acked" "the other processors answer a shootdown"
expect_no "TLB shootdown timed out|WOULD NOT START" "nothing timed out, and every program started"

"$QEMU" -cpu help | grep -q '^  max' || { echo "SKIP: this QEMU has no -cpu max"; finish "Linux programs"; }

boot probes 900 "TLB shootdowns performed" -cpu max -m 1G $LINUX $NETWORK
expect_probes $(build/lxroot/lxprobes | sed -n 's/^  *//p' | grep -vxE 'lx(waiting|stress|mapcmp|blocked|fault|wlraw|wlcard|drm|nvdrm|sound|usb|i915|kvm|port|inet|gai|dns|busydisk|restart|disk|loop)' | tr a-z A-Z)
expect_probes LXSTATIC LXDYN LXNOPIE LXNOPIEDYN
expect "fpu: XSAVE enabled, XCR0=[0-9a-f]*[67ef]" "XSAVE keeps the AVX registers"
expect "lxblocked exit -> 0, [0-9]{1,4} KiB lost" "a program that ends while its threads wait gives its memory back"
expect "\[fault\].*ring-3 task" "a fault of a program is reported"
expect "boot network self-test finished" "...and the system goes on"

boot "lxtooltest nonetdemo" 400 "MAKEBUILT exit" -cpu max -m 2G $LINUX
expect "GNU assembler" "the GNU assembler of the host starts"
expect "\[lxtool\] as -> 0" "it assembles a file"
expect "\[lxtool\] ld -> 0" "ld links it"
expect "\[lxtool\] SELFBUILT exit -> 23" "the result runs"
expect "\[lxtool\] cc1 -> 0" "cc1 compiles a C file"
expect "\[lxtool\] CCSELF exit -> 29" "the result runs"
expect "\[lxtool\] make -> 0" "GNU make builds a program"
expect "\[lxtool\] MAKEBUILT exit -> 29" "the result runs"

boot "lxgcctest nonetdemo" 1500 "nm\(enemy.o\) ->" -cpu max -m 2G $LINUX
expect "\[lxtool\] as\(big.s\) -> 0" "the assembler takes a large file"
expect "\[lxtool\] gcc\(p_enemy.c\) -> 0" "gcc compiles a source file of DOOM"
expect "T A_BossDeath" "nm finds its functions"
finish "Linux programs"
