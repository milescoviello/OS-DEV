#!/bin/sh
set -e
cd "$(dirname "$0")/.."
TAG=${REFERENCE:-last-c}
[ $# -gt 0 ] || { echo "usage: tests/record.sh PART..." >&2; exit 2; }
git rev-parse -q --verify "$TAG^{commit}" >/dev/null || { echo "no $TAG tag here; fetch it first" >&2; exit 1; }

dir=$(mktemp -d)
trap 'rm -r "$dir"' EXIT
mkdir -p tests/recorded
for part in "$@"; do
    git archive "$TAG" kernel user | tar -x -C "$dir"
    sed -n 's|^// newer: ||p' "tests/record/$part.c" | while read -r commit file; do
        git show "$commit:kernel/$file" > "$dir/kernel/$file"
    done
    sed -n 's|^// fixed: ||p' "tests/record/$part.c" | while read -r file change; do
        cp "$dir/kernel/$file" "$dir/before"
        sed -i "$change" "$dir/kernel/$file"
        ! cmp -s "$dir/before" "$dir/kernel/$file" || { echo "no such line in $file: $change" >&2; exit 1; }
    done
    flags="-w -std=gnu11 -O1 -fwrapv -fsanitize=address,undefined -fno-sanitize-recover=all"
    objects=
    own_flags=$(sed -n 's|^// flags: ||p' "tests/record/$part.c")
    for source in $(sed -n 's|^// with: ||p' "tests/record/$part.c"); do
        ${CC:-gcc} $flags -DJS_RING3 $own_flags -I"$dir/kernel/include" -c "$dir/kernel/$source.c" -o "$dir/$source.o"
        objects="$objects $dir/$source.o"
    done
    link_flags=$(sed -n 's|^// link: ||p' "tests/record/$part.c")
    ${CC:-gcc} $flags -I"$dir/kernel" -I"$dir/kernel/include" -I"$dir/user" -Itests/record \
        "tests/record/$part.c" $objects $link_flags -o "$dir/$part"
    "$dir/$part" > "$dir/$part.txt"
    cp "$dir/$part.txt" "tests/recorded/$part.txt"
    echo "recorded $part: $(wc -l < "tests/recorded/$part.txt") lines from $TAG"
done
