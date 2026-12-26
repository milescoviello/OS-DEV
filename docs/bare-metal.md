# Bare metal

The kernel boots through GRUB with Multiboot2. One laptop has run it, driven over the network. Expect gaps on any
other machine.

## Images

| Command | Result |
|---|---|
| `make efi` | `build/BOOTX64.EFI` for UEFI |
| `make iso` | `build/os.iso` for BIOS; needs `xorriso` |
| `make usb` | `build/usb`, a whole USB stick for UEFI: the system, its disk image, the network console on, and the machine's own disks left alone |
| `make iso-bringup` | An ISO for BIOS with the network console, without a disk image |

**UEFI:** copy what is in `build/usb` to a FAT-formatted USB stick, or `BOOTX64.EFI` to `/EFI/BOOT/`.
**BIOS:** write the ISO to a stick with `dd`. That erases the stick, so check the device name first.

**Start with `make usb`.** An ordinary boot runs disk self-tests that write to the disks it finds. The stick passes
`nodisk`, which skips those tests and mounts nothing of the machine.

GRUB reads the disk image from the stick and leaves it in memory, so the system needs no driver for the stick, which can
be pulled out once the desktop is there. Changes to the image are lost with the power.

`make usb LINUX_IMG=FILE` adds an ext2 image with Linux programs as `/disk2`. What is in it has to be smaller than about
2 GiB. The image itself can be larger: its empty pages are left out, and get memory when something is written to them.
Its programs have to run on the machine's processor: those that `make` copies are built for the one it runs on.
`USB_OPTIONS` replaces the words on the kernel's command line.

## Network console

The stick takes an address by DHCP and listens on TCP port 2323, so a machine with a dark screen can still be
inspected:

```sh
nc <address> 2323
```

`netkey=WORD` on the command line makes the console ask for that word first. The console can read every file and start
another kernel, and what is typed goes over the network as it is, so this only keeps out the curious.

`help` lists the commands. `dmesg` shows the boot log, `pci` the devices, `reboot` restarts the machine.

## Another kernel without the firmware

`boot <path> [options]` in the console starts the kernel in that file instead of the running one. The images stay in
memory, and the command line stays the same except for what is added. With `trial=120` among the options, the machine
restarts after 120 seconds unless someone sends `keep`, and then the boot loader starts its own kernel again. `watchdog`
restarts it after a panic. A kernel that hangs before its timer runs is not caught.

## Hardware

- **Network:** Intel 82540EM, I217 and I218, Realtek RTL8139, virtio. Other cards are not recognised.
- **Input:** PS/2, and USB behind a UHCI controller. Keyboards behind xHCI, as in most recent laptops, do not work.
- **Screen:** the framebuffer that UEFI provides.
- **Disk:** IDE, AHCI, NVMe and USB storage.

`make efitest` checks the GRUB path in QEMU with OVMF firmware. There the screen stays on the firmware's own buffer,
so the test uses the network console.
