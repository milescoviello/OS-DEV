# Bare metal

The kernel boots through GRUB with Multiboot2. One laptop has run it, driven over the network. Expect gaps on any
other machine.

## Images

| Command | Result |
|---|---|
| `make efi` | `build/BOOTX64.EFI` for UEFI |
| `make iso` | `build/os.iso` for BIOS; needs `xorriso` |
| `make efi-bringup`, `make iso-bringup` | The same, with the network console on and disks left alone |

**UEFI:** copy the file to `/EFI/BOOT/BOOTX64.EFI` on a FAT-formatted USB stick.
**BIOS:** write the ISO to a stick with `dd`. That erases the stick, so check the device name first.

**Start with a bring-up image.** An ordinary boot runs disk self-tests that write to the disks it finds. The bring-up
images pass `nodisk`, which skips those tests and mounts nothing.

## Network console

A bring-up image takes an address by DHCP and listens on TCP port 2323, so a machine with a dark screen can still be
inspected:

```sh
nc <address> 2323
```

`help` lists the commands. `dmesg` shows the boot log, `pci` the devices, `reboot` restarts the machine.

## Hardware

- **Network:** Intel 82540EM, I217 and I218, Realtek RTL8139, virtio. Other cards are not recognised.
- **Input:** PS/2, and USB behind a UHCI controller. Keyboards behind xHCI, as in most recent laptops, do not work.
- **Screen:** the framebuffer that UEFI provides.
- **Disk:** IDE, AHCI, NVMe and USB storage.

`make efitest` checks the GRUB path in QEMU with OVMF firmware. There the screen stays on the firmware's own buffer,
so the test uses the network console.
