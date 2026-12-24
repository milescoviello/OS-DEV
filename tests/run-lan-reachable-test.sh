#!/bin/sh
set -e
NODE=${PVE_HOST:?set PVE_HOST to the Proxmox host}
BR=${PVE_BRIDGE:-vmbr0}
GUEST_IP=${OSDEV_IP:?set OSDEV_IP to the address of the guest}
IDLE=${IDLE:-75}

ssh -o BatchMode=yes -o ConnectTimeout=5 "root@$NODE" true 2>/dev/null \
  || { echo "SKIP: LAN reachability test (no ssh to $NODE — needs the Proxmox node)"; exit 0; }
ssh -o BatchMode=yes "root@$NODE" "command -v python3 >/dev/null" 2>/dev/null \
  || { echo "SKIP: LAN reachability test (no python3 on $NODE to build the ARP request)"; exit 0; }
[ -f tools/arp-probe.py ] || { echo "SKIP: LAN reachability test (no tools/arp-probe.py)"; exit 0; }
[ -x tools/pve-run.sh ] || { echo "SKIP: LAN reachability test (no tools/pve-run.sh)"; exit 0; }

echo "booting OS-DEV on $NODE, bridged onto the real LAN, then leaving it idle..."
APPEND="nonetdemo" CORES=2 CAP="$IDLE" tools/pve-run.sh >/dev/null 2>&1 \
  || { echo "FAIL: lan-reachable: the guest did not reach its boot marker"; exit 1; }

echo "asking on the wire, with the host's own ARP cache flushed first..."
ssh -o BatchMode=yes "root@$NODE" "cat > /tmp/arp-probe.py" < tools/arp-probe.py
OUT=$(ssh -o BatchMode=yes "root@$NODE" \
      "ip neigh del $GUEST_IP dev $BR 2>/dev/null; python3 /tmp/arp-probe.py $BR $GUEST_IP 4 8 2>&1" || true)
printf '%s\n' "$OUT" | sed 's/^/    /'

REPLIES=$(printf '%s\n' "$OUT" | grep -c "^reply from $GUEST_IP" || true)
if [ "${REPLIES:-0}" -ge 1 ]; then
    echo "[ ok ] lan-reachable: an idle OS-DEV answered $REPLIES of 4 ARP requests for it"
    echo "lan-reachable: 1 checkpoint, 0 failures"
    exit 0
fi
echo "FAIL: lan-reachable: an idle OS-DEV answered NO ARP request for $GUEST_IP"
echo "  this is the M2126/M2127 defect: the machine drops off its own LAN once"
echo "  the router's neighbour entry expires, so nothing can reach it inbound."
exit 1
