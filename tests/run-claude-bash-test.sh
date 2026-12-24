#!/bin/sh
set -e
NODE=${PVE_HOST:?set PVE_HOST to the Proxmox host}
CAP=${CAP:-580}

ssh -o BatchMode=yes -o ConnectTimeout=5 "root@$NODE" true 2>/dev/null \
  || { echo "SKIP: claude bash-tool demo (no ssh to $NODE — needs the Proxmox node)"; exit 0; }
[ -x tools/pve-run.sh ] || { echo "SKIP: claude bash-tool demo (no tools/pve-run.sh)"; exit 0; }
[ -f build/lxroot/root/.claude/.credentials.json ] \
  || { echo "SKIP: claude bash-tool demo (no in-guest login staged — a human must complete the OAuth flow)"; exit 0; }

echo "booting OS-DEV on $NODE and asking Claude Code to run a command (this is slow: it is Claude Code)..."
NOBUILD=${NOBUILD:-1} APPEND="lxbash lxout" CORES=1 CAP="$CAP" tools/pve-run.sh >/dev/null 2>&1 || true

LOG=$(ssh -o BatchMode=yes "root@$NODE" "tr -d '\r' < /root/osdev/boot.log" 2>/dev/null || true)
[ -n "$LOG" ] || { echo "FAIL: claude bash-tool demo: no boot log came back"; exit 1; }

f=0
if printf '%s\n' "$LOG" | grep -q "Failed to authenticate"; then
    echo "SKIP: claude bash-tool demo (the staged OAuth session has expired — re-login in the guest)"
    exit 0
fi
if printf '%s\n' "$LOG" | grep -qiE "hit your (session|usage) limit|usage limit reached"; then
    echo "SKIP: claude bash-tool demo (the ACCOUNT hit its usage limit — the API answered, so this run measured the quota, not the kernel)"
    printf '%s\n' "$LOG" | grep -aoiE "hit your (session|usage) limit.*" | head -1 | sed 's/^/      /'
    exit 0
fi
if printf '%s\n' "$LOG" | grep -q "exec\] pid .* -> /bin/bash"; then
    echo "  ok: Claude Code spawned /bin/bash inside OS-DEV through the Linux ABI"
else
    echo "  FAIL: no /bin/bash was ever spawned -- the tool call did not happen:"
    printf '%s\n' "$LOG" | grep -a "task output swap refused\|proc/self/fd\|ENOSYS" | head -4 | sed 's/^/      /'
    f=1
fi
if printf '%s\n' "$LOG" | grep -v 'exec\] pid' | grep -q 'OSDEV-BASH-OK'; then
    echo "  ok: and it read the command's output back -- OSDEV-BASH-OK"
else
    echo "  FAIL: the command's output never came back:"
    printf '%s\n' "$LOG" | grep -a 'OSDEV-BASH-OK\|task output swap refused' | head -3 | sed 's/^/      /'
    f=1
fi
if printf '%s\n' "$LOG" | grep -q "claude -p -> 0"; then
    echo "  ok: and Claude Code exited 0 -- every step succeeded, not just the ones that printed"
else
    echo "  FAIL: Claude Code did not exit 0:"; printf '%s\n' "$LOG" | grep -a "claude -p ->" | head -1; f=1
fi

[ $f -eq 0 ] || { echo "FAIL: claude bash-tool demo"; exit 1; }
echo "PASS: Claude Code runs a shell command inside OS-DEV and reads the result"
