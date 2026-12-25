<div align="center">

# OS-DEV

A hobby x86-64 operating system with its own kernel, desktop, TLS stack, web browser and JavaScript engine.
It also runs unmodified Linux programs, including Firefox, Node.js and GCC.

[![host tests](https://github.com/milescoviello/OS-DEV/actions/workflows/ci.yml/badge.svg)](https://github.com/milescoviello/OS-DEV/actions/workflows/ci.yml)
[![License: MIT](https://img.shields.io/badge/license-MIT-lightgrey)](LICENSE)

![The desktop, the Apps menu, DOOM in a window and the browser loading a page over HTTPS](docs/images/demo.gif)

</div>

OS-DEV is moving from C to Rust, one part at a time: see [the plan](https://github.com/milescoviello/OS-DEV/issues/8).
The tag [`last-c`](https://github.com/milescoviello/OS-DEV/tree/last-c) holds the last version written in C, with its
changelog and design notes.

More about the project: [milescoviello.com/projects/os-dev](https://milescoviello.com/projects/os-dev/)

## What it does

- **Kernel:** preemptive scheduling on several CPUs, copy-on-write `fork`, demand paging, swap, signals, threads,
  pipes, `epoll`, an eBPF interpreter and a GDB stub.
- **Storage:** FAT32 with a crash-safe journal, ext2 with ext4 extents, ISO 9660, a shared block cache and software
  RAID, on IDE, AHCI, NVMe, virtio, USB and floppy disks.
- **Network:** TCP/IP, DNS, DHCP and a TLS 1.3 client, on Intel, Realtek and virtio cards.
- **Desktop:** a window manager, a Wayland compositor for Linux programs, sound, and USB and PS/2 input.
- **Programs:** a browser that runs outside the kernel in a sandbox, a scripting shell, a text editor, a spreadsheet,
  developer tools, and about 40 games. DOOM, Quake and two console emulators are ported.
- **Linux programs:** a second system call layer runs ordinary Linux binaries. With `cargo` and `rustc` on its disk, the
  system compiles its own kernel, and that kernel boots.

Everything except the ported programs is written for this project, with no third-party libraries.

| Browser | Spreadsheet | DOOM |
|---|---|---|
| ![The browser's start page](docs/images/browser.png) | ![A spreadsheet with formulas](docs/images/spreadsheet.png) | ![DOOM in a window](docs/images/doom.png) |

## C and Rust

The system was written in C first and then moved to Rust, one part at a time.
[`tests/measure.py`](tests/measure.py) compares the last C version with the Rust version in the same KVM guest:

| | C | Rust |
|---|---:|---:|
| own code without tests, lines | 139,900 | 100,300 |
| of these in `unsafe` | | 1,700 |
| kernel without symbols, MiB | 8.9 | 10.3 |
| memory in use at the idle desktop, MiB | 176 | 117 |
| system call from a Linux program, ns | 1,076 | 870 |
| `fork` and `wait`, ms | 10.1 | 1.2 |
| pipe, MiB/s | 8.9 | 289 |
| `node --version`, s | 0.50 | 0.30 |

## Limits

- It is a learning project. Do not keep data on it that matters.
- It is developed under QEMU. One laptop has booted it; see [bare metal](docs/bare-metal.md).
- The TLS client checks the certificate's host name and dates. It reports an unknown root certificate but does not
  refuse it ([#82](https://github.com/milescoviello/OS-DEV/issues/82)).
- Typing into a page does not work in Firefox ([#63](https://github.com/milescoviello/OS-DEV/issues/63)).
- Programs that need OpenGL do not work in a window yet.

## Build and run

Needs Rust through `rustup`, GCC, binutils, GNU make and QEMU for x86-64. With `e2fsprogs` installed, the build also makes the disk
image that holds the Linux programs, copied from the machine it is built on.

```sh
make          # kernel, programs and disk image
make run      # boot in a window
./check.sh    # lints and every test suite
```

There is also a [release](https://github.com/milescoviello/OS-DEV/releases/latest) that boots in QEMU without
building anything.

## Documentation

- [Architecture](docs/architecture.md): the parts, the memory layout and what is trusted.
- [Testing](docs/testing.md): the suites and how to debug a guest.
- [Bare metal](docs/bare-metal.md): booting a real machine.
- [AGENTS.md](AGENTS.md): rules for changes.

## License

MIT for this project's own code ([LICENSE](LICENSE)). The bundled programs keep their own licenses ([NOTICE](NOTICE)).
