#!/bin/bash
set -euo pipefail
cd "$(dirname "$0")"

lint() { cargo clippy --locked --quiet "$@" -- -D warnings; }

cargo fmt --all --check
lint -p kernel --target x86_64-unknown-none
lint -p ulib
programs=(programs program-c)
lint "${programs[@]/#/--package=}"
lint --workspace "${programs[@]/#/--exclude=}" --tests
cargo test --workspace "${programs[@]/#/--exclude=}" --locked --quiet

if git grep -nIP '\b(192\.168|172\.(1[6-9]|2\d|3[01]))\.\d{1,3}\.\d{1,3}\b|\b10\.(?!0\.2\.)\d{1,3}\.\d{1,3}\.\d{1,3}\b' -- ':!user/doom' ':!user/quake'; then
    echo "FAIL: private network addresses in tracked files"; exit 1
fi

if git grep -nIE 'sk-ant-[a-z]+[0-9]+-[A-Za-z0-9_-]{8}|"(accessToken|refreshToken)" *: *"[^"]{8}' || git ls-files | grep -E '(^|/)\.?credentials\.json$'; then
    echo "FAIL: a login in tracked files"; exit 1
fi

own_c=$(git ls-files '*.c' '*.h' '*.asm' | grep -vE '^user/(doom|quake)/|^tools/lx/(hello|lxwl|lxgl|lxgtk3)\.c$|^tools/lx/gen/' || true)
[ -z "$own_c" ] || { echo "FAIL: only third-party programs and clients of C libraries are in C, not: $own_c"; exit 1; }

for suite in tests/run-*; do
    grep -q "$suite" Makefile || { echo "FAIL: no make target runs $suite"; exit 1; }
done

[ "${1:-}" = --no-guest ] && exec make --no-print-directory -j"$(nproc)" -Otarget check-host
make --no-print-directory check CLAUDE_CREDS=
