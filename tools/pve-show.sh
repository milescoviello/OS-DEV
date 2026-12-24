#!/bin/sh
set -e
cd "$(dirname "$0")/.."
PVE_HOST=${PVE_HOST:?set PVE_HOST to the Proxmox host}
PVE_DIR=${PVE_DIR:-/root/osdev}
VMID=${VMID:-122}
CORES=${CORES:-8}
MEM=${MEM:-8192}
APPEND=${APPEND:-"ffshow nonetdemo"}
SSH="ssh -o BatchMode=yes root@$PVE_HOST"

if [ "${NOBUILD:-0}" != 1 ]; then
    echo "==> building..."
    make build/kernel32.elf >/dev/null
    make lxroot-ready >/dev/null
fi

echo "==> stopping VM $VMID so the images are not in use..."
$SSH "qm stop $VMID >/dev/null 2>&1 || true; sleep 1" >/dev/null 2>&1 || true

PVE_HOST=$PVE_HOST PVE_DIR=$PVE_DIR VMID=$VMID tools/pve-stage.sh || exit 1
L=$(md5sum build/kernel32.elf | cut -d' ' -f1)
R=$($SSH "md5sum $PVE_DIR/kernel32.elf 2>/dev/null | cut -d' ' -f1")
if [ "$L" != "$R" ]; then
    rsync -a --whole-file build/kernel32.elf "root@$PVE_HOST:$PVE_DIR/"
    R=$($SSH "md5sum $PVE_DIR/kernel32.elf 2>/dev/null | cut -d' ' -f1")
fi
[ "$L" = "$R" ] || { echo "FATAL: the node does not have this build." >&2; exit 1; }

echo "==> booting VM $VMID ($CORES core(s), ${MEM}M, -append \"$APPEND\") -- NOT stopping it"
$SSH "qm set $VMID --tablet 1" >/dev/null 2>&1 || true
$SSH "qm set $VMID --vga ${VGA:-std}" >/dev/null 2>&1 || true

GPU3D_ARGS=""
[ "${GPU3D:-0}" = 1 ] && GPU3D_ARGS="-display egl-headless,gl=core -device virtio-gpu-gl,id=gpu3d,bus=pci.0,addr=0x1c"
$SSH "qm set $VMID --memory $MEM --cores $CORES --args \
  '-snapshot -kernel $PVE_DIR/kernel32.elf -append \"$APPEND\" \
   -drive file=$PVE_DIR/fat.img,format=raw,if=ide,index=0 \
   -drive file=$PVE_DIR/ext2.img,format=raw,if=ide,index=1 $GPU3D_ARGS' >/dev/null"
$SSH "qm start $VMID"

$SSH "setsid nohup socat -u UNIX-CONNECT:/var/run/qemu-server/$VMID.serial0 \
        OPEN:$PVE_DIR/boot.log,creat,trunc >/dev/null 2>&1 < /dev/null &" \
     >/dev/null 2>&1 || true
echo
echo "It is up. Watch it here:"
echo "    https://$PVE_HOST:8006   ->  122 (osdev)  ->  Console"
echo
echo "First paint ~9 s, the page on screen ~24 s. Follow the log with"
echo "    ssh root@$PVE_HOST 'tail -f $PVE_DIR/boot.log'"
