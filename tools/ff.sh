#!/bin/sh
set -e
cd "$(dirname "$0")/.."

PVE_HOST=${PVE_HOST:?set PVE_HOST to the Proxmox host}
VMID=${VMID:-122}
NODE=${NODE:-pve13thi7}
CORES=${CORES:-8}
MEM=${MEM:-8192}

APPEND_MODE="ffshow"
case "${1:-}" in
  "")            [ -s ffurl.txt ] && APPEND_MODE="ffshow ffurl" ;;
  blank|about:blank) : ;;                       # plain ffshow = the built-in page
  -h|--help)     sed -n '2,16p' "$0" | sed 's/^# \{0,1\}//'; exit 0 ;;
  *)             # EVERY ARGUMENT IS A TAB (M2333). ffurl.txt is one URL per
                 : > ffurl.txt
                 for u in "$@"; do printf '%s\n' "$u" >> ffurl.txt; done
                 APPEND_MODE="ffshow ffurl" ;;
esac
[ -s ffurl.txt ] && echo "==> $(grep -c . ffurl.txt) tab(s):" && sed 's/^/      /' ffurl.txt

APPEND="$APPEND_MODE nonetdemo" CORES="$CORES" MEM="$MEM" \
  PVE_HOST="$PVE_HOST" VMID="$VMID" NOBUILD="${NOBUILD:-0}" tools/pve-show.sh

CONSOLE="https://$PVE_HOST:8006/?console=kvm&novnc=1&vmid=$VMID&node=$NODE&resize=off"
echo "==> waiting for the page to reach the screen..."

STATE=$(ssh -o BatchMode=yes "root@$PVE_HOST" '
  n=0
  while [ $n -lt 150 ]; do
    if grep -aq "PAGE ON SCREEN" /root/osdev/boot.log 2>/dev/null; then echo READY; exit 0; fi
    if grep -aq "desktop window for client.*Mozilla Firefox" /root/osdev/boot.log 2>/dev/null; then echo WINDOW; exit 0; fi
    if grep -aq "CRASHED with signal\|KERNEL PANIC\|the process is GONE" /root/osdev/boot.log 2>/dev/null; then echo DIED; exit 0; fi
    n=$((n+1)); sleep 2
  done
  echo TIMEOUT' 2>/dev/null | tail -1)

case "$STATE" in
  WINDOW)  echo "==> Firefox's window is on the desktop (a real site keeps loading after this)."
           ssh -o BatchMode=yes "root@$PVE_HOST" \
             'grep -a "desktop window for client" /root/osdev/boot.log | tr -d "\000" | tail -1' ;;
  READY)   echo "==> ON SCREEN."
           ssh -o BatchMode=yes "root@$PVE_HOST" \
             'grep -a "PAGE ON SCREEN\|desktop window for client" /root/osdev/boot.log | tr -d "\000" | tail -2' ;;
  DIED)    echo "==> IT DIED. The last thing it said:"
           ssh -o BatchMode=yes "root@$PVE_HOST" \
             'grep -aE "CRASHED with signal|KERNEL PANIC|process is GONE" /root/osdev/boot.log | tr -d "\000" | tail -3' ;;
  *)       echo "==> no page marker within 5 minutes. Look anyway -- and see the log:"
           echo "    ssh root@$PVE_HOST 'tail -40 /root/osdev/boot.log'" ;;
esac

echo
echo "    $CONSOLE"
if [ "${NOOPEN:-0}" != 1 ] && command -v xdg-open >/dev/null 2>&1; then
    xdg-open "$CONSOLE" >/dev/null 2>&1 &
    echo "    (opened in your browser)"
fi
echo
echo "    log:  ssh root@$PVE_HOST 'tail -f /root/osdev/boot.log'"
echo "    stop: ssh root@$PVE_HOST 'qm stop $VMID'"
