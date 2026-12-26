#!/bin/bash
set -e
cd /src
export PATH=/opt/rust/bin:/usr/bin LD_LIBRARY_PATH=/opt/rust/lib:/usr/lib64 HOME=/root CARGO_HOME=/tmp/cargo
SECONDS=0
cargo rustc -p kernel --features programs --lib --crate-type staticlib --release --target x86_64-unknown-none \
    --target-dir build/cargo --locked --offline
kernel=build/cargo/x86_64-unknown-none/release/libkernel.a
link() { as -o build/symbols.o && ld -n -T linker.ld --no-warn-rwx-segments -o "$1" build/symbols.o $kernel; }
bash tools/gen_ksyms.sh < /dev/null | link build/kernel_pass1.elf
nm -n --demangle build/kernel_pass1.elf | bash tools/gen_ksyms.sh | link build/kernel.elf
objcopy --strip-debug -I elf64-x86-64 -O elf32-i386 build/kernel.elf build/kernel32.elf
echo "SELFBUILT in $SECONDS s: $(wc -c < build/kernel32.elf) bytes"
