#!/bin/sh
set -e

PVE_HOST=${PVE_HOST:?set PVE_HOST to the Proxmox host}
VMID=${VMID:-122}
PVE_DIR=${PVE_DIR:-/root/osdev}
APPEND=${APPEND:-"ffwl nonetdemo"}
CAP=${CAP:-180}
MEM=${MEM:-8192}
CORES=${CORES:-8}
SSH="ssh -o BatchMode=yes root@$PVE_HOST"

cd "$(dirname "$0")/.."

OSDEV_RUN_T0=$(date -u +%s)

if [ "${NOBUILD:-0}" != 1 ]; then
    echo "==> building kernel + staging lxroot (the node builds ext2.img)..."
    make build/kernel32.elf >/dev/null
    make lxroot-ready >/dev/null
fi

case "${APPEND:-}" in
  *lxask*|*lxbash*|*lxedit*|*lxclaude*)
    CRED=build/lxroot/root/.claude/.credentials.json
    if [ -f "$CRED" ]; then
        if ! python3 - "$CRED" <<'PYEOF'
import json, sys, datetime
d = json.load(open(sys.argv[1]))['claudeAiOauth']
left = d['expiresAt']/1000 - datetime.datetime.now(datetime.UTC).timestamp()
print("==> staged Claude credential: %d min left" % (left/60))
sys.exit(0 if left > 300 else 1)
PYEOF
        then
            echo "    -> expired (or under 5 min). Restaging and rebuilding the image,"
            echo "       because measuring a Claude demo against a dead token measures the clock."
            make lxroot-ready >/dev/null || exit 1
        fi
    fi
    ;;
esac

echo "==> stopping VM $VMID so the images are not in use..."
$SSH "qm stop $VMID >/dev/null 2>&1 || true; sleep 1" >/dev/null 2>&1 || true

PVE_HOST=$PVE_HOST PVE_DIR=$PVE_DIR VMID=$VMID tools/pve-stage.sh

echo "==> verifying the node has the kernel that was just built..."
LOCAL_MD5=$(md5sum build/kernel32.elf | cut -d' ' -f1)
REMOTE_MD5=$($SSH "md5sum $PVE_DIR/kernel32.elf 2>/dev/null | cut -d' ' -f1")
if [ "$LOCAL_MD5" != "$REMOTE_MD5" ]; then
    echo "    digests differ ($LOCAL_MD5 local, $REMOTE_MD5 remote) -- forcing a whole-file copy"
    rsync -a --whole-file build/kernel32.elf "root@$PVE_HOST:$PVE_DIR/"
    REMOTE_MD5=$($SSH "md5sum $PVE_DIR/kernel32.elf 2>/dev/null | cut -d' ' -f1")
fi
if [ "$LOCAL_MD5" != "$REMOTE_MD5" ]; then
    echo "FATAL: $PVE_HOST:$PVE_DIR/kernel32.elf is still not the local build." >&2
    echo "       Refusing to run: whatever this measured would not be this code." >&2
    exit 1
fi
echo "    ok: $LOCAL_MD5"

$SSH "printf '[harness] kernel md5 %s appended %s\n' '$LOCAL_MD5' '$APPEND' >> $PVE_DIR/harness.log" >/dev/null 2>&1 || true
export OSDEV_RUN_MD5="$LOCAL_MD5"

if [ "${VIRTIO:-0}" = 1 ]; then
    EXT2_DRIVE="-drive file=$PVE_DIR/ext2.img,format=raw,if=virtio"
else
    EXT2_DRIVE="-drive file=$PVE_DIR/ext2.img,format=raw,if=ide,index=1"
fi
echo "==> configuring VM $VMID ($CORES cores, ${MEM}M, -append \"$APPEND\")..."
$SSH "qm set $VMID --tablet 1" >/dev/null 2>&1 || true
$SSH "qm set $VMID --vga ${VGA:-std},memory=32" >/dev/null 2>&1 || true

GPU3D_ARGS=""
[ "${GPU3D:-0}" = 1 ] && GPU3D_ARGS="-display egl-headless,gl=core -device virtio-gpu-gl,id=gpu3d,bus=pci.0,addr=0x1c"
$SSH "qm set $VMID --memory $MEM --cores $CORES --args \
  \"-snapshot -kernel $PVE_DIR/kernel32.elf -append \\\"$APPEND\\\" \
    -drive file=$PVE_DIR/fat.img,format=raw,if=ide,index=0 \
    $EXT2_DRIVE $GPU3D_ARGS\"" >/dev/null

echo "==> booting; capture detaches and runs for up to ${CAP}s..."
$SSH "qm stop $VMID >/dev/null 2>&1; sleep 1; rm -f $PVE_DIR/boot.log; \
      qm start $VMID >/dev/null 2>&1; sleep 1; \
      setsid nohup timeout $CAP socat -u \
        UNIX-CONNECT:/var/run/qemu-server/$VMID.serial0 \
        OPEN:$PVE_DIR/boot.log,creat,trunc >/dev/null 2>&1 < /dev/null & \
      sleep 1; echo started" >/dev/null

if [ "${WAIT:-marker}" = full ]; then
    echo "==> waiting out the FULL ${CAP}s window (WAIT=full: equal windows across runs)"
    sleep "$CAP"
    i=$CAP
else
MARKERS=${MARKERS:-'PAGE ON SCREEN|OSDEV-BASH-OK|lxask] exit|lxask\] claude -p ->|FFSHOT-PNGEND|FFSHOT: no PNG|no Wayland client left|the process is GONE|CRASHED with signal|KERNEL PANIC|the watcher has finished its window|lxjava\] DONE'}
echo "==> waiting for a marker (not for a duration)..."
i=0
while [ $i -lt "$CAP" ]; do
    if $SSH "grep -aqE '$MARKERS' $PVE_DIR/boot.log 2>/dev/null"; then break; fi
    sleep 2; i=$((i+2))
done
fi
echo "==> waited ~${i}s"
sleep 20
$SSH "echo '----- markers -----'; \
      grep -aE 'it has PAINTED|desktop window for client|KERNEL PANIC|Invalid Opcode|process is GONE|ata\] DMA' $PVE_DIR/boot.log | head -8; \
      echo '----- budget -----'; \
      grep -a -A 16 '\[budget\]' $PVE_DIR/boot.log | head -18"
echo "==> done. Full log: $PVE_HOST:$PVE_DIR/boot.log"

case "${APPEND:-}" in
  *lxask*|*lxbash*|*lxedit*|*lxclaude*)
    LIMIT=$($SSH "grep -aoiE \"hit your (session|usage) limit[^\\\"]*|usage limit reached[^\\\"]*\" $PVE_DIR/boot.log 2>/dev/null | head -1")
    if [ -n "$LIMIT" ]; then
        echo "----- verdict -----"
        echo "[harness] NO VERDICT -- THE ACCOUNT'S QUOTA, NOT THIS KERNEL:"
        echo "[harness]   \"$LIMIT\""
        echo "[harness] The API was reached and answered. Any 'claude -p -> 1' in this"
        echo "[harness] log is that answer, and counting it as a failure would be"
        echo "[harness] counting someone else's rate limiter as our bug."
        $SSH "printf '[harness] NO VERDICT: account usage limit\n' >> $PVE_DIR/boot.log" >/dev/null 2>&1 || true
        exit 3
    fi
    ;;
esac

REMOTE_T=$($SSH "stat -c %Y $PVE_DIR/boot.log 2>/dev/null || echo 0")
if [ "${REMOTE_T:-0}" -lt "$OSDEV_RUN_T0" ]; then
    echo "FATAL: $PVE_DIR/boot.log was NOT written by this run (mtime $REMOTE_T < start $OSDEV_RUN_T0)." >&2
    echo "       Whatever is in it belongs to an earlier boot. Refusing to let it be read as a result." >&2
    exit 4
fi
