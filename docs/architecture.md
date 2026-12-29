# Architecture

## Parts

| Path | What it holds |
|---|---|
| `kernel/` | The kernel: memory, tasks, drivers, filesystems, network, window manager, both system call layers |
| `programs/` | Programs written for this system. Their library is `crates/ulib` |
| `user/doom`, `user/quake` | Third-party programs in C. `crates/program-c` offers them the library |
| `tools/` | Test drivers, and the Linux programs that probe the Linux layer (`tools/lx`) |
| `disk/` | The files on the demo disk: pages, scripts, pictures, text |
| `tests/` | Host suites and guest suites |

The browser program is `programs/src/bin/webview.rs`; the page renderer is `crates/browser` and scripts run in `crates/js`.

Rust code that does not depend on the kernel is in `crates/`: `acpi`, `browser`, `codec`, `crypto`, `desktop`, `disk`,
`documents`, `draw`, `elf`, `font`, `formula`, `image`, `js`, `net`, `number`, `terminal`, `tls`, `usb`, `wayland` and
`web`. `abi` has the numbers and structures of the native system calls, `mkfatfs` builds the disk image, and
`testkit` compares a test with its recording.

## Boot

1. QEMU or GRUB loads the kernel at 1 MiB and enters `_start` in 32-bit mode.
2. `kernel/src/start/boot.s` builds page tables, turns on long mode and jumps to the kernel's high address.
3. `start_kernel` in `kernel/src/start.rs` starts the console, memory, interrupts, the other CPUs, devices and disks, then the desktop.

QEMU's own loader refuses 64-bit ELF files, so `kernel.elf` (for debugging) is copied into a 32-bit container,
`kernel32.elf` (for booting). The code inside is the same.

Words on the kernel command line turn features and tests on. The common ones: `netcon` (debug console over the
network), `nodisk` (touch no disk), `lxdesktop` (start Linux programs from the shell), `nonetdemo` (skip the network
self-test), `gdbstub` (wait for GDB).

## Memory layout

| Address | Use |
|---|---|
| `0x40000000` | Native program |
| `0x48000000` | Its heap |
| `0x50000000` | Its stack, with a guard page |
| `0x80000000` | The time, for native programs |
| `0x100000000` | Its `mmap` area |
| `0x555555554000` | Linux program, with its heap behind it |
| `0x7F0010000000` | Linux dynamic linker |
| `0x7F001E000000` | Linux stack |
| `0x7F0020000000` | Linux `mmap` area |
| `0xFFFF800000000000` | All physical memory |
| `0xFFFF900000000000` | Kernel heap |
| `0xFFFF903000000000` | Memory files |
| `0xFFFF904000000000` | Kernel stacks, with guard pages |
| `0xFFFFFFFF80000000` | Kernel image |

Linux programs that cannot move load where they ask to. With a fixed address they can map anything above 64 KiB, which
the sanitizers of compilers need.

All programs that map a file have the same pages of it in memory (`kernel/src/files/shared_pages.rs`), and a private
mapping copies a page when its program writes there. When nobody uses a file any more, its pages stay for the next
program until memory runs low.

## Tasks and system calls

One run queue serves every CPU. The scheduler picks the task that has had the least weighted CPU time; real-time
tasks go first. Each task has its own kernel stack, 16 KiB unless it asks for more.

Programs written for this system use `int 0x80` (`kernel/src/native_calls.rs`). Linux programs use the `syscall`
instruction (`kernel/src/linux_calls.rs`), so the two number spaces never mix. Both end up in the same process, file and
memory code. For a Linux program `int 0x80` is a bad instruction: the native calls do not know users.

A program starts as root, like everything that runs in the kernel. A Linux program can become another user, by itself or
through a set-user-ID program such as `sudo`. From then on `kernel/src/linux_calls/permissions.rs` checks its files, its
signals, whom it traces and the first 1024 ports, by the capabilities that Linux has for them. A program that changed
its root still finds `/proc`, `/dev` and `/sys` there. Shared memory in `/dev/shm` has no owner yet. A program can also
give up calls with seccomp (`kernel/src/linux_calls/filters.rs`), as browsers do for their sandbox.

## Virtual machines

`kernel/src/guests.rs` is the interface of Linux's KVM for Intel CPUs. The parts that need no hardware are in
`crates/guests`: the decoder and emulator for accesses to devices, the page walk, the CPU features that a guest sees, the
interrupt controllers and the timer.

The CPU's unit for guests is on only while one runs, with interrupts off (`guests/session.rs`): every session turns it on,
loads the virtual CPU, and leaves nothing behind. An interrupt for the kernel ends the session, so the scheduler sees a
guest as part of its program. The second page tables hold a share of each frame. A fork takes all of them away first,
because it makes the program's pages copies.

## Desktop

The window manager (`crates/desktop`, run by `kernel/src/desktop.rs`) owns the screen and draws the bar, the dock and the
start menu. It draws only what changed, and copies only the lines of the picture that differ. A native program draws into
a pixel buffer that the window manager copies, or writes text into its own terminal (`crates/terminal`). A Linux program
connects to the built-in Wayland compositor (`crates/wayland`) over a Unix socket and shares its buffers. One that only
writes text gets a terminal too. The start menu lists the programs of the system and the ones that the Linux disk
describes in `/usr/share/applications`.

## What is trusted

| Input from outside | Read by | Runs in |
|---|---|---|
| Network frames, TCP, DNS, DHCP, TFTP | `crates/net` | Kernel |
| TLS records, certificates | `crates/tls` | Browser and `httpget`: ring 3. Shell downloads: kernel |
| Text that programs write to a terminal | `crates/terminal` | Kernel |
| Web pages, scripts, images | `crates/browser`, `crates/js`, `crates/image` | Ring 3, sandboxed |
| Disks, partition tables, FAT32, ext2 and ISO 9660 | `crates/disk` | Kernel |
| USB descriptors and disks | `crates/usb` | Kernel |
| Programs | `crates/elf` | Kernel |
| ACPI tables from firmware | `crates/acpi` | Kernel |
| System call arguments | `native_calls.rs`, `linux_calls.rs` | Kernel |

Protections in place: kernel code is read-only and data is not executable; kernel and program stacks have guard
pages; the CPU refuses to run program pages in ring 0 (SMEP); native programs can give up rights with `pledge` and
`unveil`. Suites break each of the first three on purpose and expect a fault.

A server at 127.0.0.1 is for this computer alone: a socket hears only what is sent to the address that it is bound to, and
packets from the network with an address that only this computer can have are dropped (`kernel/src/net.rs`).

TLS trusts the root certificates that Mozilla trusts for web servers. `tools/update-roots.py` makes
`crates/tls/src/roots.der` from that list; the version in use stands in `crates/tls/src/roots.rs`.

System calls copy program memory (`kernel/src/user.rs`) and never keep a reference to it. When another thread takes a
page away in the middle, the copy fails and the call answers `EFAULT`.
