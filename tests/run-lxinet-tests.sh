#!/bin/sh
set -e
. "$(dirname "$0")/guest.sh"
[ -f "$EXT2" ] || skip "no $EXT2"
getent hosts example.com >/dev/null || skip "the host finds no names"

boot "lxinettest nonetdemo" 200 "lxgai exit ->" -cpu max -m 512M -drive file="$EXT2",format=raw,if=ide \
    -netdev user,id=net0 -device e1000,netdev=net0
expect_probes LXINET LXGAI
finish "a Linux program finds names and loads a page"
