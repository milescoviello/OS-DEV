#!/bin/sh
set -e
cd "$(dirname "$0")/.."

generate() {
    crate=$1; out=$2; shift 2
    words=$(find "$crate/src" -name '*.rs' ! -name bindings.rs -exec grep -hoE '\b[A-Za-z_][A-Za-z0-9_]+\b' {} + | sort -u | paste -sd '|')
    bindgen --use-core --no-layout-tests --rust-edition 2024 --rust-target 1.88 --disable-header-comment --formatter none \
        --no-doc-comments --merge-extern-blocks --wrap-unsafe-ops --ctypes-prefix core::ffi --no-copy 'registers|browser|app|smp_thread' --allowlist-function "$words" --allowlist-var "$words" --allowlist-type "$words" \
        "$crate/src/bindings.h" -- -ffreestanding -std=gnu11 "$@" > "$out"
    rustfmt --edition 2024 --config-path rustfmt.toml "$out"
}

case ${1:-write} in
write) dir= ;;
check) dir=$(mktemp -d) ;;
*) echo "usage: tools/bindings.sh [write|check]" >&2; exit 2 ;;
esac
status=0
for crate in kernel crates/capi crates/ulib; do
    committed=$crate/src/bindings.rs
    out=${dir:+$dir/$(basename "$crate").rs}
    generate "$crate" "${out:-$committed}" -Ikernel/include -Iuser
    [ -z "$dir" ] || diff -u "$committed" "$out" || status=1
done
[ -z "$dir" ] || rm -r "$dir"
[ $status = 0 ] || { echo "FAIL: the bindings do not match the C headers; run tools/bindings.sh"; exit 1; }
[ "$1" != check ] || echo "PASS: the bindings match the C headers"
