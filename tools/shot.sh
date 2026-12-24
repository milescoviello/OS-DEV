#!/bin/bash
set -e
H=${PVE_HOST:?set PVE_HOST to the Proxmox host}; V=${VMID:-122}; D=/root/osdev
OUT=${1:-/tmp/shot.png}
ssh -o BatchMode=yes -o ConnectTimeout=30 root@$H "
  for try in 1 2 3; do
    rm -f $D/shot.ppm
    echo 'screendump $D/shot.ppm' | qm monitor $V >/dev/null 2>&1
    n=0; while [ \$n -lt 120 ]; do
      a=\$(stat -c %s $D/shot.ppm 2>/dev/null||echo 0); sleep 0.5
      b=\$(stat -c %s $D/shot.ppm 2>/dev/null||echo 0)
      [ \"\$a\" = \"\$b\" ] && [ \"\$a\" != 0 ] && break
      n=\$((n+1))
    done
    [ -s $D/shot.ppm ] && exit 0
    echo \"(screendump attempt \$try produced nothing; retrying)\" >&2
  done
  echo 'FATAL: screendump produced nothing after 3 attempts'; exit 3"
scp -q "root@$H:$D/shot.ppm" "${OUT%.png}.ppm"
DIMS=$(head -2 "${OUT%.png}.ppm" | tail -1)
magick "${OUT%.png}.ppm" "$OUT"
echo "==> $OUT   (framebuffer $DIMS)"
