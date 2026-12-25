#!/bin/sh
set -e
cd "$(dirname "$0")/.."

generate() {
    crate=$1; out=$2; shift 2
    words=$(find "$crate/src" -name '*.rs' ! -path '*/src/bindings*' -exec grep -hoE '\b[A-Za-z_][A-Za-z0-9_]+\b' {} + |
        sort -u | paste -sd '|')
    mkdir -p "$out/bindings"
    all=$(mktemp)
    bindgen --use-core --no-layout-tests --rust-edition 2024 --rust-target 1.88 --disable-header-comment --formatter none \
        --no-doc-comments --merge-extern-blocks --wrap-unsafe-ops --ctypes-prefix core::ffi --no-copy 'registers|browser|app|smp_thread' \
        --allowlist-function "$words" --allowlist-var "$words" --allowlist-type "$words" \
        "$crate/src/bindings.h" -- -ffreestanding -std=gnu11 "$@" > "$all"
    rustfmt --edition 2024 --config-path rustfmt.toml --config fn_params_layout=Compressed "$all"
    types=$out/bindings/types.rs
    awk '/^unsafe extern "C" \{/ { inside = 1 } !inside { print } /^}/ { inside = 0 }' "$all" > "$types"
    {
        [ ! -s "$types" ] || printf 'mod types;\npub use types::*;\n\n'
        awk '/^unsafe extern "C" \{/ { inside = 1 } inside { print } /^}/ { inside = 0 }' "$all"
    } > "$out/bindings.rs"
    rm "$all"
    [ -s "$types" ] || rm -r "$out/bindings"
}

case ${1:-write} in
write) dir= ;;
check) dir=$(mktemp -d) ;;
*) echo "usage: tools/bindings.sh [write|check]" >&2; exit 2 ;;
esac
status=0
for crate in kernel crates/capi crates/playback crates/ulib; do
    out=${dir:+$dir/$(basename "$crate")}
    generate "$crate" "${out:-$crate/src}" -Ikernel/include -Iuser
    [ -z "$dir" ] || for file in bindings.rs bindings/types.rs; do
        [ ! -e "$crate/src/$file" ] && [ ! -e "$out/$file" ] || diff -uN "$crate/src/$file" "$out/$file" || status=1
    done
done
[ -z "$dir" ] || rm -r "$dir"
[ $status = 0 ] || { echo "FAIL: the bindings do not match the C headers; run tools/bindings.sh"; exit 1; }
[ "$1" != check ] || echo "PASS: the bindings match the C headers"
