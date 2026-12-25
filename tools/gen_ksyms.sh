#!/bin/sh
awk '
BEGIN { print ".section .rodata\n.balign 8\n.globl symbols, symbols_end\nsymbols:" }
$2 ~ /^[tT]$/ {
    printf ".quad 0x%s, name%d\n", $1, count
    sub(/^[^ ]+ [^ ]+ /, "")
    gsub(/[\\"]/, "")
    names[count++] = $0
}
END {
    print "symbols_end:"
    for (i = 0; i < count; i++) printf "name%d: .asciz \"%s\"\n", i, names[i]
    print ".section .note.GNU-stack, \"\", @progbits"
}'
