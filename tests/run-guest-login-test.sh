#!/bin/sh
set -e
cd "$(dirname "$0")/.."
IMG=build/ext2.img
LOGIN=/root/.claude/.credentials.json

command -v debugfs >/dev/null 2>&1 || { echo "SKIP: guest login test (debugfs not found)"; exit 0; }
[ -f "$IMG" ] || { echo "SKIP: guest login test (no $IMG)"; exit 0; }
[ -z "$CLAUDE_CREDS" ] || { echo "SKIP: guest login test (this build stages the login on purpose)"; exit 0; }

if ! debugfs -R "stat /usr/bin/gcc" "$IMG" 2>/dev/null | grep -q '^Inode'; then
    echo "FAIL: could not read $IMG"; exit 1
fi
if debugfs -R "stat $LOGIN" "$IMG" 2>/dev/null | grep -q '^Inode'; then
    echo "FAIL: $IMG holds a Claude Code login although CLAUDE_CREDS is empty"; exit 1
fi
echo "PASS: a guest image built with CLAUDE_CREDS= holds no login"
