<div align="center">

# OS-DEV

A hobby x86-64 operating system in Rust, with its own kernel, desktop, TLS stack, web browser and JavaScript engine.
It also runs unmodified Linux programs, including Firefox, Node.js, GCC and Minecraft.

[![host tests](https://github.com/milescoviello/OS-DEV/actions/workflows/ci.yml/badge.svg)](https://github.com/milescoviello/OS-DEV/actions/workflows/ci.yml)
[![License: MIT](https://img.shields.io/badge/license-MIT-lightgrey)](LICENSE)

![The desktop with its start menu, a spreadsheet, DOOM in a window and the browser loading a page over HTTPS](docs/images/demo.gif)

</div>

More about the project: [milescoviello.com/projects/os-dev](https://milescoviello.com/projects/os-dev/)

## What it does

- **Kernel:** preemptive scheduling on several CPUs, copy-on-write `fork`, demand paging, swap, signals, threads,
  pipes, `epoll`, an eBPF interpreter and a GDB stub.
- **Storage:** FAT32 with a crash-safe journal, ext2 with ext4 extents, ISO 9660, a shared block cache and software
  RAID, on IDE, AHCI, NVMe, virtio, USB and floppy disks.
- **Network:** TCP/IP, DNS, DHCP and a TLS 1.3 client, on Intel, Realtek and virtio cards.
- **Desktop:** windows, a dock, a start menu with search, a Wayland compositor for Linux programs, sound, and USB and
  PS/2 input.
- **Programs:** a browser that runs outside the kernel in a sandbox, a scripting shell, a text editor, a spreadsheet,
  developer tools, a small C compiler, emulators for two game consoles and about 40 games. DOOM and Quake are ported.
- **Linux programs:** a second system call layer runs ordinary Linux binaries. With `cargo` and `rustc` on its disk, the
  system compiles its own kernel, and that kernel boots.

Everything except the ported programs is written for this project, in Rust and with no third-party crates.

| Its own browser | Firefox for Linux |
|---|---|
| ![The system's own browser with a Wikipedia article](docs/images/browser.png) | ![Firefox with a Wikipedia article on a laptop](docs/images/firefox.png) |
| **Spreadsheet** | **DOOM** |
| ![A spreadsheet with formulas](docs/images/spreadsheet.png) | ![DOOM in a window](docs/images/doom.png) |

## C and Rust

The system was written in C first and then [moved to Rust](https://github.com/milescoviello/OS-DEV/issues/8), one part
at a time. The tag [`last-c`](https://github.com/milescoviello/OS-DEV/tree/last-c) holds the last version in C, with its
changelog and design notes. [`tests/measure.py`](tests/measure.py) compares the two in the same KVM guest:

| | C | Rust |
|---|---:|---:|
| own code without tests, lines | 139,900 | 105,900 |
| of these in `unsafe` | | 1,800 |
| kernel without symbols, MiB | 8.9 | 10.7 |
| boot to the desktop, s | 8.8 | 1.3 |
| memory in use at the idle desktop, MiB | 176 | 118 |
| system call from a Linux program, ns | 489 | 173 |
| `fork` and `wait`, µs | 9,800 | 76 |
| pipe, MiB/s | 11 | 1,180 |
| writing to ext2, MiB/s | 6 | 555 |
| `node --version`, s | 0.22 | 0.08 |
| boot until Firefox shows a page, s | 36 | 5.6 |

The Rust count includes the NES and Game Boy emulators and the C compiler. In the C version those were other people's
code and are not counted.

## Limits

- It is a learning project. Do not keep data on it that matters.
- It is developed under QEMU. One laptop has booted it; see [bare metal](docs/bare-metal.md).
- The TLS client speaks only TLS 1.3 and does not ask whether a certificate was revoked.
- OpenGL and WebGL need a graphics card with 3D, which QEMU has as `-device virtio-gpu-gl-pci`. Without one, Firefox
  draws in software.

## Build and run

Needs Rust through `rustup`, GCC, binutils, GNU make and QEMU for x86-64. With `e2fsprogs` installed, the build also
makes the disk image that holds the Linux programs, copied from the machine it is built on.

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
