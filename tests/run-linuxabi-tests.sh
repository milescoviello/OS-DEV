#!/bin/sh
set -e
cd "$(dirname "$0")/.."

QEMU=${QEMU:-qemu-system-x86_64}
KERNEL=build/kernel32.elf
DISK=build/fat.img
EXT2=build/ext2.img
command -v "$QEMU" >/dev/null 2>&1 || { echo "SKIP: linuxabi test ($QEMU not found)"; exit 0; }
[ -f "$EXT2" ] || { echo "SKIP: linuxabi test (no $EXT2 -- mke2fs not installed?)"; exit 0; }

SLOG=$(mktemp /tmp/osdev_lxabi.XXXXXX.log)
QPID=""
cleanup() { rc=$?; [ -n "$QPID" ] && { pkill -KILL -P "$QPID" 2>/dev/null || true; kill -9 "$QPID" 2>/dev/null || true; wait "$QPID" 2>/dev/null || true; }; rm -f "$SLOG"; exit "$rc"; }
trap cleanup EXIT

echo "booting headless and running a host-built static-PIE Linux binary..."
timeout -s KILL 300 "$QEMU" -snapshot -no-reboot -no-shutdown -m 256M -smp 4 -kernel "$KERNEL" \
    -append "lxabitest" \
    -drive file="$DISK",format=raw,if=ide \
    -drive file="$EXT2",format=raw,if=ide \
    -netdev user,id=net0 -device e1000,netdev=net0 \
    -display none -serial file:"$SLOG" >/dev/null 2>&1 &
QPID=$!
i=0
while [ $i -lt 580 ]; do
    grep -aqE "guest exited with status 42|KERNEL PANIC" "$SLOG" 2>/dev/null && break
    sleep 0.5; i=$((i+1))
done

fail=0
if grep -aqE "TLB shootdown IPI: [0-9]+ core\(s\) acked" "$SLOG" && ! grep -aq "TLB shootdown timed out" "$SLOG"; then
    echo "  ok: the TLB-shootdown IPI round-tripped ($(grep -ao 'core(s) acked in [0-9]*ms' "$SLOG" | head -1))"
else
    echo "  FAIL: the TLB-shootdown IPI was not acknowledged -- other cores keep stale translations:"
    grep -a "TLB shootdown" "$SLOG" | head -2; fail=1
fi
if grep -aq "hello from a freestanding static-PIE Linux binary" "$SLOG"; then
    echo "  ok: a host-built Linux static-PIE binary ran and printed via Linux write(2)"
else
    echo "  FAIL: the Linux binary produced no output"; fail=1
fi
if grep -aq "guest exited with status 42" "$SLOG"; then
    echo "  ok: exit_group(42) delivered its status through the ABI"
else
    echo "  FAIL: exit_group status wrong or missing:"; grep -a "linuxabi" "$SLOG" | tail -3; fail=1
fi

if grep -aq "WOULD NOT START" "$SLOG"; then
    echo "  FAIL: a program could not start:"; grep -a "WOULD NOT START" "$SLOG" | head -3; fail=1
else
    echo "  ok: every program started, so the ones before it gave their memory back"
fi

[ $fail -eq 0 ] || { echo "FAIL: Linux ABI test"; exit 1; }
echo "PASS: Linux ABI — a real static-PIE Linux binary runs under OS-DEV"

pkill -KILL -P "$QPID" 2>/dev/null || true; kill -9 "$QPID" 2>/dev/null || true; wait "$QPID" 2>/dev/null || true; QPID=""
SLOG2=$(mktemp /tmp/osdev_lxfault.XXXXXX.log)
QPID2=""
cleanup2() { [ -n "$QPID2" ] && { pkill -KILL -P "$QPID2" 2>/dev/null || true; kill -9 "$QPID2" 2>/dev/null || true; wait "$QPID2" 2>/dev/null || true; }; rm -f "$SLOG2"; }
trap 'rc=$?; cleanup2; exit $rc' EXIT

echo "booting with a deliberately-faulting Linux binary (console-lock deadlock regression)..."
timeout -s KILL 600 "$QEMU" -snapshot -no-reboot -no-shutdown -m 256M -smp 4 -kernel "$KERNEL" \
    -append "lxfaulttest" \
    -drive file="$DISK",format=raw,if=ide \
    -drive file="$EXT2",format=raw,if=ide \
    -netdev user,id=net0 -device e1000,netdev=net0 \
    -display none -serial file:"$SLOG2" >/dev/null 2>&1 &
QPID2=$!
i=0
while [ $i -lt 560 ]; do
    grep -aq "boot network self-test finished" "$SLOG2" 2>/dev/null && grep -aq "\[fault\].*ring-3 task" "$SLOG2" && break
    sleep 0.5; i=$((i+1))
done

f2=0
if grep -aq "\[fault\].*ring-3 task" "$SLOG2"; then
    echo "  ok: the ring-3 fault was REPORTED (the console lock did not swallow it)"
else
    echo "  FAIL: no [fault] line -- the report was swallowed (console-lock deadlock?)"; f2=1
fi
if grep -aq "boot network self-test finished" "$SLOG2"; then
    echo "  ok: the boot ran to completion despite the fault (no deadlock)"
else
    echo "  FAIL: the boot did not reach its end marker within the budget ($(wc -l < "$SLOG2") log lines; a full boot is ~306)"; f2=1
fi
if [ $f2 -ne 0 ]; then
    cp "$SLOG2" /tmp/osdev-linuxabi-FAULT-FAIL.log 2>/dev/null && {
        echo "  (the failing boot's serial log is at /tmp/osdev-linuxabi-FAULT-FAIL.log; its tail:)"
        tail -15 "$SLOG2" | sed 's/^/      /'; }
    echo "FAIL: console-lock/fault-reporting regression"; exit 1
fi
echo "PASS: a ring-3 fault mid-print is reported and never deadlocks the console"

if "$QEMU" -cpu help 2>/dev/null | grep -q '^  max'; then
    SLOG3=$(mktemp /tmp/osdev_lxavx.XXXXXX.log)
    pkill -KILL -P "$QPID2" 2>/dev/null || true; kill -9 "$QPID2" 2>/dev/null || true; wait "$QPID2" 2>/dev/null || true; QPID2=""
    QPID3=""
    cleanup3() { [ -n "$QPID3" ] && { pkill -KILL -P "$QPID3" 2>/dev/null || true; kill -9 "$QPID3" 2>/dev/null || true; wait "$QPID3" 2>/dev/null || true; }; rm -f "$SLOG3"; }
    trap 'rc=$?; cleanup3; exit $rc' EXIT

    echo "booting with -cpu max to exercise the XSAVE/AVX path..."
    timeout -s KILL 900 "$QEMU" -cpu max -snapshot -no-reboot -no-shutdown -m 1G -smp 4 -kernel "$KERNEL" \
        -append "lxfulltest nonetdemo" \
        -drive file="$DISK",format=raw,if=ide \
        -drive file="$EXT2",format=raw,if=ide \
        -netdev user,id=net0 -device e1000,netdev=net0 \
        -display none -serial file:"$SLOG3" >/dev/null 2>&1 &
    QPID3=$!
    lxfull_markers="fpu: XSAVE enabled, XCR0=
static-PIE LIBC binary: argc=1 argv0=/hellolibc
LXIO: wrote+read 200 lines
LXIO: reading a directory while deleting it returned every entry
LXBOX: pipeline wc=4 writer=0
LXBOX: DUP3 OK
LXMMAP: MAP_FIXED honoured
LXMMAP-PROT:
LXFMAP: file-backed mmap at offset 8192 read the right page
LXVMAGAP: a 2MiB mmap next to an unaligned gap
LXSCM: CROSS OK
LXSCM: memfd + SCM_RIGHTS + MAP_SHARED
LXMEMFD-RESULT:
LXNOPIE: ET_EXEC ran below 1 GiB
LXNOPIEDYN: ET_EXEC + PT_INTERP ran
LXDYN: a dynamically-linked binary ran
guest exited with status 11
LXTHREAD: 4 threads
LXEPOLL: ALL PASSED
LXLONG: ALL PASSED
LXSIG: ALL PASSED
LXTLS: OK
LXLOCK: OK
LXNREAD: OK
LXMADV: OK
LXSOCKOPT: OK
LXMSG: OK
LXTLSMANY: OK
LXWAIT: reaped 40/40 children
[lxabi] LXTHREAD exit -> 17"
    i=0
    while [ $i -lt 1700 ]; do
        grep -aqE "Invalid Opcode|KERNEL PANIC" "$SLOG3" 2>/dev/null && break
        missing=0
        IFS='
'
        for m in $lxfull_markers; do
            grep -aqF "$m" "$SLOG3" 2>/dev/null || { missing=1; break; }
        done
        unset IFS
        [ "$missing" -eq 0 ] && break
        sleep 0.5; i=$((i+1))
    done

    f3=0
    if grep -aq "KERNEL PANIC" "$SLOG3"; then
        echo "  FAIL: KERNEL PANIC during a Linux syscall:"
        grep -a -A2 "KERNEL PANIC" "$SLOG3" | head -3
        f3=1
    fi
    xcr0=$(grep -ao "fpu: XSAVE enabled, XCR0=[0-9a-f]*" "$SLOG3" | head -1 | sed 's/.*XCR0=//')
    if [ -n "$xcr0" ] && [ $(( 0x$xcr0 & 6 )) -eq 6 ]; then
        echo "  ok: XSAVE armed with SSE+AVX state on a CPU that has it (XCR0=$xcr0, $(grep -ao 'state area [0-9]* bytes' "$SLOG3" | head -1))"
    else
        echo "  FAIL: XSAVE/AVX was not enabled under -cpu max (XCR0='$xcr0')"; f3=1
        grep -a "fpu:" "$SLOG3" | head -2
    fi
    if grep -aq "LXISA: GFNI ok" "$SLOG3" &&
       [ "$(grep -ac "LXISA: gfni .* matches" "$SLOG3")" -ge 3 ] &&
       ! grep -aq "LXISA: gfni .* [1-9][0-9]* byte(s) differ" "$SLOG3"; then
        echo "  ok: GFNI executes and its results are byte-identical to hardware ($(grep -ao 'gfni 256-bit result matches[^)]*)' "$SLOG3" | head -1))"
    else
        echo "  FAIL: GFNI:"; grep -a "LXISA: gfni\|LXISA: trying GFNI\|LXISA: GFNI" "$SLOG3" | head -5; f3=1
    fi
    if grep -aq "\[vexemu\] completing vgf2p8affineqb in software" "$SLOG3"; then
        echo "  ok: ...and those results came from OUR EMULATOR, not from the CPU (the #UD handler completed the instruction)"
    else
        echo "  ok: (GFNI ran natively on this CPU -- the emulator was not needed)"
    fi
    if grep -aq "LXISA: all probed instruction sets executed" "$SLOG3"; then
        echo "  ok: every vector ISA glibc and libxul dispatch on executed here (SSE2/AVX/AVX2/FMA/AES-NI/PCLMULQDQ/GFNI/VAES)"
    else
        echo "  FAIL: a probed instruction set did not execute:"; grep -a "LXISA" "$SLOG3" | tail -6; f3=1
    fi
    if grep -aq "static-PIE LIBC binary: argc=1 argv0=/hellolibc" "$SLOG3"; then
        echo "  ok: a real GLIBC binary ran printf() and read argc/argv from our SysV stack"
    else
        echo "  FAIL: the glibc binary did not print its argc/argv:"; grep -a "static-PIE LIBC" "$SLOG3" | head -1; f3=1
    fi
    if grep -aqE "LXIO: wrote\+read 200 lines / 1690 bytes, stat size=1690, dir entries=[1-9]" "$SLOG3"; then
        echo "  ok: glibc stdio wrote+re-read a 200-line file on ext2 AND listed the directory"
    else
        echo "  FAIL: glibc file I/O wrong:"; grep -a "LXIO:" "$SLOG3" | head -1; f3=1
    fi
    if grep -aq "LXIO: dup'd and forked descriptors share one offset" "$SLOG3"; then
        echo "  ok: dup'd and forked descriptors share one file offset, and O_APPEND appends every write"
    else
        echo "  FAIL: shared file offsets:"; grep -a "LXIO: shared" "$SLOG3" | head -2; f3=1
    fi
    if grep -aq "LXIO: reading a directory while deleting it returned every entry" "$SLOG3"; then
        echo "  ok: getdents64 returns every entry while the caller deletes as it reads (rm -r)"
    else
        echo "  FAIL: deleting while reading a directory:"; grep -a "LXIO: deleting" "$SLOG3" | head -2; f3=1
    fi
    if grep -aq "LXBOX: pipeline wc=4 writer=0" "$SLOG3"; then
        echo "  ok: fork+execve+dup2+pipe: reader counted all 4 lines, status returned via wait4"
    else
        echo "  FAIL: the pipeline did not deliver 4 lines:"; grep -a "LXBOX" "$SLOG3" | head -2; f3=1
    fi
    if grep -aq "LXEPOLL: ALL PASSED" "$SLOG3"; then
        echo "  ok: an edge-triggered epoll edge survives an unobserved drain, 100x, on an eventfd and a pipe"
    else
        echo "  FAIL: edge-triggered epoll lost an edge:"; grep -a "LXEPOLL" "$SLOG3" | tail -3; f3=1
    fi
    if grep -aq "LXSIG: ALL PASSED" "$SLOG3"; then
        echo "  ok: rt_sigaction/rt_sigprocmask/kill are honoured -- a handler runs, a block blocks, SIG_IGN discards"
    else
        echo "  FAIL: signal dispositions are not honoured:"; grep -a "LXSIG" "$SLOG3" | grep -a FAIL | head -4; f3=1
    fi
    if grep -aq "LXNONE: ALL PASSED" "$SLOG3"; then
        echo "  ok: PROT_NONE faults on read and on write, protects rather than discards, and faults when mmap'd that way from the start"
    else
        echo "  FAIL: PROT_NONE is not enforced:"; grep -a "LXNONE" "$SLOG3" | grep -a FAIL | head -4; f3=1
    fi
    if grep -aq "LXCOWPROT: ALL PASSED" "$SLOG3"; then
        echo "  ok: an mprotect over a forked page keeps it copy-on-write, and keeps the dirty bit msync needs"
    else
        echo "  FAIL: mprotect breaks copy-on-write or loses a dirty page:"; grep -a "LXCOWPROT" "$SLOG3" | grep -a FAIL | head -4; f3=1
    fi
    if grep -aq "LXTLS: OK" "$SLOG3"; then
        echo "  ok: every thread sees its own TLS across 1600 checks, and a child forked from a NON-MAIN thread keeps that thread's TLS (M2083)"
    else
        echo "  FAIL: per-thread TLS or a non-main-thread fork is broken:"; grep -a "LXTLS" "$SLOG3" | tail -4; f3=1
    fi
    if grep -aq "LXLOCK: OK" "$SLOG3"; then
        echo "  ok: fcntl F_GETLK/F_SETLK/F_UNLCK with l_whence, cross-process conflict reported as EAGAIN, flock(2), and EINVAL rather than EBADF for an unknown command (M2085, 11 checks)"
    else
        echo "  FAIL: record locks are not honoured:"; grep -a "LXLOCK" "$SLOG3" | grep -a FAIL | head -4; f3=1
    fi
    lost=$(grep -a "LXBLOCKED exit -> 0, " "$SLOG3" | sed -E 's/.*, ([0-9]+) KiB lost.*/\1/')
    if [ -n "$lost" ] && [ "$lost" -lt 1024 ]; then
        echo "  ok: programs that end while their threads wait give back all their memory ($lost KiB lost in 10 runs)"
    else
        echo "  FAIL: threads that wait when their program ends keep memory:"; grep -a "LXBLOCKED" "$SLOG3" | tail -1; f3=1
    fi
    if grep -aq "LXNREAD: OK" "$SLOG3"; then
        echo "  ok: FIONREAD reports real byte counts on sockets/pipes/files/ptys/inotify, refuses the types Linux refuses, and FIONBIO/FIOCLEX/FIONCLEX reach the fcntl state they name (M2086, 32 checks)"
    else
        echo "  FAIL: FIONREAD or the FIO* family is wrong:"; grep -a "LXNREAD" "$SLOG3" | grep -a FAIL | head -6; f3=1
    fi
    if grep -aq "LXSCM: CROSS OK" "$SLOG3"; then
        echo "  ok: a FORKED child maps a memfd AND writes through a socket endpoint passed over SCM_RIGHTS, both directions (M2107/M2111)"
    else
        echo "  FAIL: cross-process memfd sharing is broken:"; grep -a "LXSCM: FAIL" "$SLOG3" | head -3; f3=1
    fi
    if grep -aq "LXBOX: DUP3 OK" "$SLOG3"; then
        echo "  ok: dup3 duplicates and really sets FD_CLOEXEC, dup2 really clears it, dup3(fd,fd) is EINVAL (M2107, 4 checks)"
    else
        echo "  FAIL: dup3 is wrong:"; grep -a "LXBOX" "$SLOG3" | grep -a FAIL | head -4; f3=1
    fi
    if grep -aq "LXMADV: OK" "$SLOG3"; then
        echo "  ok: MADV_DONTNEED zeroes a COW-shared range, leaves the forked child's copy intact, and an UNALIGNED one is refused without destroying the bytes before it (M2106/M2194, 16 checks)"
    else
        echo "  FAIL: MADV_DONTNEED is not honouring its contract:"; grep -a "LXMADV" "$SLOG3" | grep -a FAIL | head -6; f3=1
    fi
    if grep -aq "LXNONE: ALL PASSED" "$SLOG3"; then
        echo "  ok: PROT_NONE faults on read and write, does not discard what it protects, and an UNALIGNED mprotect is refused without revoking the neighbouring page (M2179/M2197, 7 checks)"
    else
        echo "  FAIL: PROT_NONE or unaligned-mprotect handling is wrong:"; grep -a "LXNONE: FAIL" "$SLOG3" | head -5; f3=1
    fi
    MADVN=$(grep -ac "\[madvise\] REFUSING unaligned" "$SLOG3" || true)
    if [ "${MADVN:-0}" -ge 2 ]; then
        echo "  ok: the kernel complains about EVERY unaligned MADV_DONTNEED, not just the first ($MADVN lines for 2 calls) (M2195)"
    else
        echo "  FAIL: only $MADVN complaint(s) for 2 unaligned calls -- the instrument is a one-shot and mutes itself:"; grep -a "\[madvise\]" "$SLOG3" | head -3; f3=1
    fi
    if grep -aq "LXSOCKOPT: OK" "$SLOG3"; then
        echo "  ok: socket options report real values -- a nonzero send buffer a write can actually fill, SO_TYPE/SO_DOMAIN/SO_ACCEPTCONN, SO_PEERCRED's full ucred, booleans that round-trip, and ENOPROTOOPT for what is not implemented (M2088, 24 checks)"
    else
        echo "  FAIL: getsockopt is still answering fiction:"; grep -a "LXSOCKOPT" "$SLOG3" | grep -a FAIL | head -6; f3=1
    fi
    if grep -aq "LXMSG: OK" "$SLOG3"; then
        echo "  ok: sendmsg/recvmsg report the errno that happened -- EFAULT, EAGAIN, EPIPE, EBADF, EMSGSIZE -- a full non-blocking socket blocks or says EAGAIN rather than returning 0, and MSG_CMSG_CLOEXEC is honoured (M2090, 14 checks)"
    else
        echo "  FAIL: a socket message failure is still misreported:"; grep -a "LXMSG" "$SLOG3" | grep -a FAIL | head -6; f3=1
    fi
    if grep -aq "LXTLSMANY: OK" "$SLOG3"; then
        echo "  ok: $(grep -ao 'LXTLSMANY: [0-9]* checks across [0-9]* threads, [0-9]* wrong' "$SLOG3" | tail -1) (M2089)"
    else
        echo "  FAIL: per-thread TLS does not survive Firefox's thread count:"; grep -a "LXTLSMANY" "$SLOG3" | tail -3; f3=1
    fi
    if grep -aq "LXLONG: ALL PASSED" "$SLOG3"; then
        echo "  ok: filenames up to 240 chars round-trip through a directory listing and are openable"
    else
        echo "  FAIL: a directory listing truncated a filename:"; grep -a "LXLONG" "$SLOG3" | head -3; f3=1
    fi
    if grep -aq "LXWAIT: reaped 40/40 children" "$SLOG3"; then
        echo "  ok: fork/wait4 reaped 40 of 40 children"
    else
        echo "  FAIL: wait4 did not reap every child:"; grep -a "LXWAIT" "$SLOG3" | tail -3; f3=1
    fi
    if grep -aq "WNOHANG polled without blocking" "$SLOG3"; then
        echo "  ok: wait4 honoured WNOHANG instead of blocking on it"
    else
        echo "  FAIL: WNOHANG blocked:"; grep -a "LXWAIT" "$SLOG3" | tail -3; f3=1
    fi
    if grep -aq "LXMMAP: MAP_FIXED honoured" "$SLOG3"; then
        echo "  ok: mmap honoured MAP_FIXED at the caller's address"
    else
        echo "  FAIL: MAP_FIXED not honoured:"; grep -a "LXMMAP" "$SLOG3" | head -1; f3=1
    fi
    if grep -aq "LXFMAP: file-backed mmap at offset 8192 read the right page" "$SLOG3"; then
        echo "  ok: file-backed mmap at a non-zero offset read the correct page"
    else
        echo "  FAIL: file-backed mmap offset wrong:"; grep -a "LXFMAP" "$SLOG3" | head -1; f3=1
    fi
    if grep -aq "LXVMAGAP: a 2MiB mmap next to an unaligned gap did not alias" "$SLOG3"; then
        echo "  ok: a big anonymous mmap next to an unaligned gap did not alias its neighbour"
    else
        echo "  FAIL: a big mmap overlapped an existing mapping:"; grep -a "LXVMAGAP" "$SLOG3" | head -2; f3=1
    fi
    if grep -aq "LXCWD: readlink /proc/self/cwd -> /" "$SLOG3"; then
        echo "  ok: /proc/self/cwd is a readable magic link (how Zig/Bun asks where it is)"
    else
        echo "  FAIL: /proc/self/cwd:"; grep -a "LXCWD: readlink" "$SLOG3" | head -3; f3=1
    fi
    if grep -aqE "LXCWD: readlink /proc/self/fd/[0-9]+ -> /" "$SLOG3"; then
        echo "  ok: /proc/self/fd/<n> resolves a descriptor back to its path (how Zig/Bun does realpath)"
    else
        echo "  FAIL: /proc/self/fd/<n>:"; grep -a "LXCWD: readlink" "$SLOG3" | head -3; f3=1
    fi
    if grep -aqE "LXCWD: stat ok mode=755 dir=1 size=[0-9]+ nlink=([2-9]|[1-9][0-9]+) ino=[1-9]" "$SLOG3"; then
        echo "  ok: the root directory reports a real inode and a link count of at least 2 ($(grep -ao 'nlink=[0-9]* ino=[0-9]*' "$SLOG3" | head -1))"
    else
        echo "  FAIL: the root's stat fields:"; grep -a "LXCWD: stat ok" "$SLOG3" | head -2; f3=1
    fi
    if grep -aq "LXCWD: mkdir /root/lxcwd/projects/-/memory ok" "$SLOG3" && \
       grep -aq "LXCWD: wrote a file into the deepest directory" "$SLOG3"; then
        echo "  ok: a nested directory tree can be created one level at a time and written into"
    else
        echo "  FAIL: nested mkdir:"; grep -a "LXCWD: mkdir\|LXCWD: rmdir" "$SLOG3" | head -5; f3=1
    fi
    if grep -aq "LXCWD: open() FOLLOWED our symlink" "$SLOG3" && \
       grep -aq "LXCWD: opened the cursor through its symlink" "$SLOG3"; then
        echo "  ok: symlink(2) creates a real ext2 symlink, and open() follows one"
    else
        echo "  FAIL: symlinks:"; grep -a "LXCWD: .*symlink\|LXCWD: cursor" "$SLOG3" | head -4; f3=1
    fi
    if grep -aq "LXCWD: lstat reports the link itself" "$SLOG3"; then
        echo "  ok: lstat/fstatat/statx NOFOLLOW report a symlink as S_IFLNK; stat follows it"
    else
        echo "  FAIL: lstat of a symlink:"; grep -a "LXCWD: lstat" "$SLOG3" | head -3; f3=1
    fi
    if grep -aq "LXCWD: hard link shares the inode" "$SLOG3"; then
        echo "  ok: link(2) makes a hard link, and both names report the same inode ($(grep -ao 'shares the inode ([0-9]*)' "$SLOG3" | head -1))"
    else
        echo "  FAIL: hard links:"; grep -a "LXCWD: .*link" "$SLOG3" | head -3; f3=1
    fi
    if grep -aq "LXCWD: utimensat set mtime and stat read it back" "$SLOG3"; then
        echo "  ok: utimensat(2) sets a file's mtime AND stat reads the real value back (what make compares)"
    else
        echo "  FAIL: file timestamps:"; grep -a "LXCWD: utimensat" "$SLOG3" | head -2; f3=1
    fi
    if grep -aq "LXCWD: 0 probe(s) failed" "$SLOG3"; then
        echo "  ok: every root-directory probe answered (stat/lstat/statx/access/O_DIRECTORY/opendir/realpath/O_PATH/fstatat/chdir/mkdir)"
    else
        echo "  FAIL: the root-directory probe:"; grep -a "LXCWD" "$SLOG3" | grep -a "FAILED" | head -4; f3=1
    fi
    if grep -aq "LXANON: posix_fallocate(4096) ok" "$SLOG3"; then
        echo "  ok: posix_fallocate sizes a memfd (a memfd is a regular FILE, not a FIFO -- fstat has to say so)"
    else
        echo "  FAIL: sizing a memfd:"; grep -a "LXANON" "$SLOG3" | head -5; f3=1
    fi
    if grep -aq "LXANON: F_ADD_SEALS ok and F_GET_SEALS reads it back" "$SLOG3"; then
        echo "  ok: F_ADD_SEALS/F_GET_SEALS on a memfd (how a client promises a compositor its pool cannot shrink)"
    else
        echo "  FAIL: memfd seals:"; grep -a "LXANON: F_" "$SLOG3" | head -3; f3=1
    fi
    if grep -aq "LXANON: 0 failure(s)" "$SLOG3"; then
        echo "  ok: memfd + seals + posix_fallocate + MAP_SHARED -- the whole wl_shm pool path a cursor theme needs"
    else
        echo "  FAIL: the anonymous-shared-file chain:"; grep -a "LXANON" "$SLOG3" | head -6; f3=1
    fi
    if grep -aq "LXANON: TWO PROCESSES SHARE ONE /dev/shm SEGMENT BY NAME" "$SLOG3"; then
        echo "  ok: two processes share one /dev/shm segment found by name ($(grep -ao 'BY NAME ([^)]*)' "$SLOG3" | head -1))"
    else
        echo "  FAIL: POSIX shared memory:"; grep -a "LXANON: shm\|LXANON: TWO\|LXANON: the child" "$SLOG3" | head -4; f3=1
    fi
    if grep -aq "LXANON: a second O_EXCL create is refused with EEXIST" "$SLOG3" && \
       grep -aq "LXANON: shm_unlink removed the name" "$SLOG3"; then
        echo "  ok: O_EXCL and shm_unlink -- how two processes agree on which of them owns the segment"
    else
        echo "  FAIL: shm naming:"; grep -a "LXANON: shm\|O_EXCL" "$SLOG3" | head -4; f3=1
    fi
    if grep -aq "LXNB: THE SELF-PIPE DRAIN LOOP TERMINATES" "$SLOG3" && \
       grep -aq "LXNB: 0 failure(s)" "$SLOG3"; then
        echo "  ok: O_NONBLOCK on a pipe -- empty reads and full writes return EAGAIN, EOF still reads as EOF"
    else
        echo "  FAIL: O_NONBLOCK on a pipe:"; grep -a "LXNB" "$SLOG3" | head -8; f3=1
    fi
    if grep -aq "LXNB: socketpair(SOCK_NONBLOCK|SOCK_CLOEXEC) HONOURS BOTH FLAGS" "$SLOG3"; then
        echo "  ok: socketpair honours SOCK_NONBLOCK and SOCK_CLOEXEC (queried back through the descriptor, not remembered)"
    else
        echo "  FAIL: socketpair flags:"; grep -a "LXNB: socketpair" "$SLOG3" | head -4; f3=1
    fi
    if grep -aq "LXCALLS: 0 failure(s)" "$SLOG3"; then
        echo "  ok: calls use every argument: directories, offsets, flags and signal masks"
    else
        echo "  FAIL: a call ignores an argument:"; grep -a "LXCALLS: FAIL" "$SLOG3" | head -8; f3=1
    fi
    if grep -aq "LXPOLLOUT: 0 failure(s)" "$SLOG3"; then
        echo "  ok: poll says when a write works, also while a connection is made"
    else
        echo "  FAIL: POLLOUT honesty:"; grep -a "LXPOLLOUT" "$SLOG3" | head -8; f3=1
    fi
    if grep -aq "LXPTY: 0 failure(s)" "$SLOG3"; then
        echo "  ok: openpty() works from a Linux binary, and a full pty reports a short write (M2206)"
    else
        echo "  FAIL: pty from a Linux binary:"; grep -a "LXPTY" "$SLOG3" | head -8; f3=1
    fi
    if grep -aq "LXSHCOW: 0 failure(s)" "$SLOG3"; then
        echo "  ok: a MAP_SHARED mapping survives a fork on both sides (M2209)"
    else
        echo "  FAIL: fork unshares a MAP_SHARED mapping:"; grep -a "LXSHCOW" "$SLOG3" | head -8; f3=1
    fi
    if grep -aq "LXTIME: pthread_cond_timedwait waited" "$SLOG3" && \
       grep -aq "LXTIME: 0 failure(s)" "$SLOG3"; then
        echo "  ok: absolute deadlines ($(grep -ao 'pthread_cond_timedwait waited [0-9]*ms for a [0-9]*ms ABSOLUTE deadline' "$SLOG3" | head -1)), and TIMER_ABSTIME does not spin"
    else
        echo "  FAIL: absolute deadlines:"; grep -a "LXTIME" "$SLOG3" | head -8; f3=1
    fi
    if grep -aq "ok   CLOCK_MONOTONIC has sub-millisecond resolution" "$SLOG3"; then
        echo "  ok: CLOCK_MONOTONIC has real sub-millisecond resolution and clock_getres does not overstate it (M2114)"
    else
        echo "  FAIL: the monotonic clock is too coarse to measure a frame:"; grep -a "LXTIME: .*step\|LXTIME: FAIL" "$SLOG3" | head -4; f3=1
    fi
    if grep -aq "LXCAGE: 4GiB/4GiB wrote and read back" "$SLOG3" && \
       grep -aq "LXCAGE: 0 failure(s)" "$SLOG3"; then
        echo "  ok: reserve 8 GiB, align to 4 GiB, trim head and tail -- and the kept region is still writable end to end"
    else
        echo "  FAIL: the pointer-cage shape:"; grep -a "LXCAGE" "$SLOG3" | head -6; f3=1
    fi
    if grep -aq "LXSCM: memfd + SCM_RIGHTS + MAP_SHARED" "$SLOG3"; then
        echo "  ok: fd passing + shared memory ($(grep -ao 'fd [0-9]* passed as [0-9]*, [0-9]* KiB shared both ways' "$SLOG3" | head -1))"
    else
        echo "  FAIL: memfd/SCM_RIGHTS/MAP_SHARED:"; grep -a "LXSCM" "$SLOG3" | head -2; f3=1
    fi
    if grep -aq "LXMMAP-PROT: the tail of an mprotect-split anonymous mapping is still writable" "$SLOG3"; then
        echo "  ok: the tail of an mprotect-split anonymous mapping is still writable (the VMA records its own prot)"
    else
        echo "  FAIL: an anonymous mapping lost its protection across an mprotect split:"; grep -a "LXMMAP" "$SLOG3" | head -3; f3=1
    fi
    if grep -aq "LXMEMFD-OK: the memfd's contents SURVIVED munmap" "$SLOG3"; then
        echo "  ok: a memfd's pages survive munmap + 4 MiB of churn -- the process only BORROWS the kernel's heap"
    else
        echo "  FAIL: munmap of a memfd mapping freed kernel-heap pages:"; grep -a "LXMEMFD" "$SLOG3" | head -3; f3=1
    fi
    if grep -aq "LXMEMFD-OK: a write through a MAP_PRIVATE memfd mapping stays private" "$SLOG3" && \
       grep -aq "LXMEMFD-OK: a write-sealed memfd refuses a shared writable mapping with EPERM" "$SLOG3" && \
       grep -aq "LXMEMFD-OK: ...and still maps read-only" "$SLOG3" && \
       grep -aq "LXMEMFD-OK: MAP_FIXED on a memfd lands exactly where it was asked, or fails" "$SLOG3"; then
        echo "  ok: a memfd maps as asked -- MAP_PRIVATE is private, a write seal holds, MAP_FIXED never lands elsewhere"
    else
        echo "  FAIL: a memfd mapping ignored its prot or flags:"; grep -a "LXMEMFD-FAIL" "$SLOG3" | head -4; f3=1
    fi
    if grep -aq "LXMEMFD-OK: the mapping OUTLIVED the last close" "$SLOG3"; then
        echo "  ok: ...and a mapping outlives the last close() of the memfd, which is how every toolkit uses one"
    else
        echo "  FAIL: closing a mapped memfd freed its buffer:"; grep -a "LXMEMFD" "$SLOG3" | head -3; f3=1
    fi
    if grep -aq "LXMEMFD-OK: after growing a MAPPED memfd, the mapping and the file are still ONE object" "$SLOG3"; then
        echo "  ok: growing a mapped memfd keeps the mapping and the file one object (M2200)"
    else
        echo "  FAIL: a grown memfd unshared itself from its own mapping:"; grep -a "LXMEMFD" "$SLOG3" | grep -a -iE "disagree|grow" | head -4; f3=1
    fi
    if grep -aq "LXMEMFD-OK: after a grow, a mapping made at an offset still covers the same bytes" "$SLOG3" && \
       grep -aq "LXMEMFD-OK: /proc/self/maps reports the mapping's real object offset" "$SLOG3"; then
        echo "  ok: a memfd mapping made at an offset survives a grow, and maps reports the offset (M2205)"
    else
        echo "  FAIL: memfd mapping offsets:"; grep -a "LXMEMFD" "$SLOG3" | grep -aiE "offset|grow" | head -5; f3=1
    fi
    if grep -aq "LXMEMFD-RESULT: 0 failure" "$SLOG3"; then
        echo "  ok: the memfd ownership test reported no failures"
    else
        echo "  FAIL: the memfd ownership test failed:"; grep -a "LXMEMFD" "$SLOG3" | head -4; f3=1
    fi
    if grep -aq "LXNOPIE: ET_EXEC ran below 1 GiB" "$SLOG3"; then
        echo "  ok: a non-PIE ET_EXEC binary ran at its link-time address below 1 GiB ($(grep -ao 'main=[0-9a-f]*' "$SLOG3" | head -1))"
    else
        echo "  FAIL: the non-PIE binary did not run:"; grep -a "LXNOPIE:" "$SLOG3" | head -2; f3=1
    fi
    if grep -aq "LXNOPIEDYN: ET_EXEC + PT_INTERP ran" "$SLOG3"; then
        echo "  ok: and a non-PIE DYNAMIC one -- ld.so found program headers that are not at base+e_phoff"
    else
        echo "  FAIL: the non-PIE dynamic binary did not run:"; grep -a "LXNOPIEDYN" "$SLOG3" | head -2; f3=1
    fi
    if grep -aq "LXDYN: a dynamically-linked binary ran, argc=1 argv0=/lxdyn" "$SLOG3"; then
        echo "  ok: ld-linux-x86-64.so.2 ran, mapped libc.so.6 and started a dynamic binary"
    else
        echo "  FAIL: the dynamically-linked binary did not run:"
        grep -aE "LXDYN|dynamically linked|error while loading" "$SLOG3" | head -3; f3=1
    fi
    if grep -aq "guest exited with status 11" "$SLOG3"; then
        echo "  ok: the dynamic binary exited through glibc's exit path with status 11"
    else
        echo "  FAIL: the dynamic binary did not exit cleanly:"; grep -a "guest exited" "$SLOG3" | tail -3; f3=1
    fi
    if grep -aq "LXTHREAD: 4 threads, counter=8000 (want 8000), joined=406 (want 406), tls=per-thread" "$SLOG3"; then
        echo "  ok: REAL pthreads -- 4 threads, shared memory, mutex, condvar, join, per-thread TLS"
    else
        echo "  FAIL: real threads did not work:"; grep -aE "LXTHREAD|unimplemented Linux syscall (56|202|186|435)" "$SLOG3" | head -3; f3=1
    fi
    if grep -aq "\[lxabi\] LXTHREAD exit -> 17" "$SLOG3"; then
        echo "  ok: the threaded program exited 17 after joining every thread"
    else
        echo "  FAIL: the threaded program did not exit cleanly:"; grep -a "LXTHREAD exit" "$SLOG3" | tail -2; f3=1
    fi
    if grep -aq "guest exited with status 7" "$SLOG3"; then
        echo "  ok: it exited cleanly through exit_group with the right status"
    else
        echo "  FAIL: the glibc binary never exited cleanly:"; grep -a "guest exited\|fault\]" "$SLOG3" | head -2; f3=1
    fi
    if grep -aq "Invalid Opcode" "$SLOG3"; then
        echo "  FAIL: an Invalid Opcode fault occurred (AVX not usable?):"
        grep -a "Invalid Opcode" "$SLOG3" | head -1; f3=1
    fi
    if [ $f3 -ne 0 ]; then
        cp "$SLOG3" /tmp/osdev-linuxabi-FAIL.log 2>/dev/null && \
            echo "  (the failing boot's serial log is at /tmp/osdev-linuxabi-FAIL.log)"
    fi
    [ $f3 -eq 0 ] || { echo "FAIL: the full Linux-ABI probe suite (see the ok/FAIL lines above for which check)"; exit 1; }
    echo "PASS: a real GLIBC static-PIE binary runs under OS-DEV (AVX via XSAVE, SysV auxv stack, clean exit)"

    SLOG4=$(mktemp /tmp/osdev_lxtool.XXXXXX.log)
    pkill -KILL -P "$QPID3" 2>/dev/null || true; kill -9 "$QPID3" 2>/dev/null || true; wait "$QPID3" 2>/dev/null || true; QPID3=""
    QPID4=""
    cleanup4() { [ -n "$QPID4" ] && { pkill -KILL -P "$QPID4" 2>/dev/null || true; kill -9 "$QPID4" 2>/dev/null || true; wait "$QPID4" 2>/dev/null || true; }; rm -f "$SLOG4"; }
    trap 'rc=$?; cleanup4; exit $rc' EXIT

    echo "booting to assemble+link a program with the borrowed host toolchain..."
    timeout -s KILL 420 "$QEMU" -cpu max -snapshot -no-reboot -no-shutdown -m 2G -smp 4 -kernel "$KERNEL" \
        -append "lxtooltest nonetdemo" \
        -drive file="$DISK",format=raw,if=ide \
        -drive file="$EXT2",format=raw,if=ide \
        -display none -serial file:"$SLOG4" >/dev/null 2>&1 &
    QPID4=$!
    i=0
    while [ $i -lt 800 ]; do
        grep -aqE "MAKEBUILT exit|KERNEL PANIC" "$SLOG4" 2>/dev/null && break
        sleep 0.5; i=$((i+1))
    done

    f4=0
    if grep -aq "KERNEL PANIC" "$SLOG4"; then
        echo "  FAIL: KERNEL PANIC while running the toolchain:"
        grep -a -A2 "KERNEL PANIC" "$SLOG4" | head -3; f4=1
    fi
    if grep -aq "GNU assembler" "$SLOG4"; then
        echo "  ok: real GNU as printed its version ($(grep -ao 'GNU assembler.*' "$SLOG4" | head -1))"
    else
        echo "  FAIL: the borrowed assembler did not run:"
        grep -aE "symbol lookup|error while loading|openat.*ENOENT|fault\]" "$SLOG4" | head -3; f4=1
    fi
    if grep -aq "\[lxtool\] as -> 0" "$SLOG4"; then
        echo "  ok: as assembled /hello.s -> /t.o inside OS-DEV"
    else
        echo "  FAIL: as could not assemble:"; grep -a "\[lxtool\] as ->" "$SLOG4" | tail -1; f4=1
    fi
    if grep -aq "\[lxtool\] ld -> 0" "$SLOG4"; then
        echo "  ok: ld linked /t.o -> /t.elf inside OS-DEV"
    else
        echo "  FAIL: ld could not link:"; grep -a "\[lxtool\] ld ->" "$SLOG4" | tail -1; f4=1
    fi
    if grep -aq "SELFBUILT: assembled and linked by binutils running inside OS-DEV" "$SLOG4" &&
       grep -aq "\[lxtool\] SELFBUILT exit -> 23" "$SLOG4"; then
        echo "  ok: OS-DEV RAN THE PROGRAM IT JUST BUILT (exit 23, its own status)"
    else
        echo "  FAIL: the self-built program did not run:"
        grep -aE "SELFBUILT" "$SLOG4" | head -2; f4=1
    fi
    if grep -aq "\[lxtool\] cc1 -> 0" "$SLOG4"; then
        echo "  ok: real GCC (cc1, 42 MB) compiled a C file to assembly inside OS-DEV"
    else
        echo "  FAIL: cc1 did not compile:"; grep -aE "\[lxtool\] cc1 ->|cc1:|mapload" "$SLOG4" | head -3; f4=1
    fi
    if grep -aq "CCSELF: compiled by real GCC running inside OS-DEV" "$SLOG4" &&
       grep -aq "\[lxtool\] CCSELF exit -> 29" "$SLOG4"; then
        echo "  ok: OS-DEV COMPILED, ASSEMBLED, LINKED AND RAN A C PROGRAM (exit 29)"
    else
        echo "  FAIL: the compiled C program did not run:"; grep -aE "CCSELF" "$SLOG4" | head -2; f4=1
    fi
    if grep -aq "MKDONE" "$SLOG4" && grep -aq "\[lxtool\] make -> 0" "$SLOG4"; then
        echo "  ok: GNU make ran cc1 + as + ld in dependency order and exited 0"
    else
        echo "  FAIL: make did not complete the build:"
        grep -aE "\[lxtool\] make ->|^make:|MKDONE" "$SLOG4" | head -4; f4=1
    fi
    if grep -aq "\[lxtool\] MAKEBUILT exit -> 29" "$SLOG4"; then
        echo "  ok: OS-DEV RAN THE PROGRAM ITS OWN make BUILT (exit 29)"
    else
        echo "  FAIL: make's output did not run:"; grep -aE "MAKEBUILT" "$SLOG4" | head -2; f4=1
    fi
    [ $f4 -eq 0 ] || { echo "FAIL: in-guest toolchain"; exit 1; }
    echo "PASS: real GCC/as/ld + GNU make build and run programs inside OS-DEV"

    SLOG5=$(mktemp /tmp/osdev_lxgcc.XXXXXX.log)
    pkill -KILL -P "$QPID4" 2>/dev/null || true; kill -9 "$QPID4" 2>/dev/null || true; wait "$QPID4" 2>/dev/null || true; QPID4=""
    QPID5=""
    cleanup5() { [ -n "$QPID5" ] && { pkill -KILL -P "$QPID5" 2>/dev/null || true; kill -9 "$QPID5" 2>/dev/null || true; wait "$QPID5" 2>/dev/null || true; }; rm -f "$SLOG5"; }
    trap 'rc=$?; cleanup5; exit $rc' EXIT

    echo "booting to compile DOOM's p_enemy.c with the in-guest gcc..."
    timeout -s KILL 2400 "$QEMU" -cpu max -snapshot -no-reboot -no-shutdown -m 2G -smp 4 -kernel "$KERNEL" \
        -append "lxgcctest nonetdemo" \
        -drive file="$DISK",format=raw,if=ide \
        -drive file="$EXT2",format=raw,if=ide \
        -display none -serial file:"$SLOG5" >/dev/null 2>&1 &
    QPID5=$!
    i=0
    while [ $i -lt 4600 ]; do
        grep -aqE "nm\(enemy.o\) ->|KERNEL PANIC" "$SLOG5" 2>/dev/null && break
        sleep 0.5; i=$((i+1))
    done

    f5=0
    if grep -aq "\[lxtool\] as(big.s) -> 0" "$SLOG5"; then
        echo "  ok: the in-guest assembler handled the assembly of a large source file"
    else
        echo "  FAIL: as could not assemble the large file:"; grep -a "as(big.s)" "$SLOG5" | head -1; f5=1
    fi
    if grep -aq "\[lxtool\] gcc(p_enemy.c) -> 0" "$SLOG5"; then
        echo "  ok: the real gcc driver compiled DOOM's p_enemy.c in-guest"
    else
        echo "  FAIL: gcc could not compile p_enemy.c:"
        cp "$SLOG5" /tmp/osdev-lxgcc-FAIL.log 2>/dev/null && \
            echo "  (the failing boot's serial log is at /tmp/osdev-lxgcc-FAIL.log)"
        grep -aE "\[lxtool\] gcc\(p_enemy|error:|TRUNCATED" "$SLOG5" | head -4; f5=1
    fi
    if grep -aq "T A_BossDeath" "$SLOG5" && grep -aq "\[lxtool\] nm(enemy.o) -> 0" "$SLOG5"; then
        echo "  ok: nm read A_BossDeath out of the object OS-DEV compiled"
    else
        echo "  FAIL: the compiled object has no symbol table:"; grep -aE "nm\(enemy.o\)|A_BossDeath" "$SLOG5" | head -3; f5=1
    fi
    [ $f5 -eq 0 ] || { echo "FAIL: in-guest compile of a large source file"; exit 1; }
    echo "PASS: PHASE 5 -- the in-guest GCC compiled a source file of a real program"
else
    echo "SKIP: XSAVE/AVX + toolchain tests (this QEMU has no -cpu max)"
fi
