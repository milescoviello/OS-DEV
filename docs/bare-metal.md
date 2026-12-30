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
be pulled out once the desktop is there. Changes to the image are lost with the power, unless the root is on the stick
itself, as below.

`make usb LINUX_IMG=FILE` adds an ext2 image with Linux programs as `/disk2`. What is in it has to be smaller than about
2 GiB. The image itself can be larger: its empty pages are left out, and get memory when something is written to them.
Its programs have to run on the machine's processor: those that `make` copies are built for the one it runs on.
`USB_OPTIONS` replaces the words on the kernel's command line.

## Laptops

The kernel runs the firmware's ACPI methods. What they tell is where Linux programs look for it:

| Path | Content |
|---|---|
| `/sys/class/power_supply` | The charger and the batteries |
| `/sys/class/thermal`, `/sys/class/hwmon` | Temperatures, from the sensor of the processor if it has one |
| `/sys/class/backlight` | The brightness of the screen, which can be written |
| `/sys/firmware/acpi/tables` | The firmware's tables |

The power button turns the machine off, after what programs wrote is on the disks. The keys for brightness and volume
work, and the screen is dark while the lid is closed. The machine goes on then: there is no sleep.

Touchpads of ALPS with the model `73 03 0a` and the firmware `88 08` report places: one finger points, two scroll, a tap
is a click, a tap with two fingers a right click, and a tap before a touch drags. Any other touchpad works as a mouse.

## Sound

Programs play and record through ALSA (`/dev/snd`) or OSS (`/dev/dsp`), several at the same time. `/proc/volume` has the
volume in percent and takes `40`, `+5`, `-5`, `mute` and `unmute`; the mixer of ALSA changes the same one. Firefox only
knows PulseAudio, so the development disk has `apulse`, which hands its sound on to ALSA.

## Disks for Linux programs

`/dev/sda`, `/dev/sda1` and so on are the disks and their partitions. `mount` puts a volume with FAT, ext2 or ISO 9660 on a
directory, and `mount --bind` another directory. The disks themselves can only be read, so partitioning and formatting is
left to another system.

## Camera

A camera behind the hub of an EHCI controller, where laptops have theirs, is `/dev/video0` for programs that use V4L2, such
as `ffmpeg` and `v4l2-ctl`. In a dark room a camera lights each picture longer and sends fewer of them, until
`v4l2-ctl -c auto_exposure=1` says otherwise. Cameras at an xHCI controller are not used.

## Other USB devices

What the kernel has no driver for is in `/dev/bus/usb` for programs that use `libusb`, when it is at an xHCI controller.
Transfers can be control, bulk and interrupt ones. Bluetooth is one of these devices: there are no Bluetooth sockets,
but a stack that brings its own driver, such as Bumble for Python, runs.

## Network console

The stick takes an address by DHCP and listens on TCP port 2323, so a machine with a dark screen can still be
inspected:

```sh
nc <address> 2323
```

`netkey=WORD` on the command line makes the console ask for that word first. The console can read every file and start
another kernel, and what is typed goes over the network as it is, so this only keeps out the curious.

`/proc/screen` is a picture of the screen, as a BMP file. With a login over SSH,
`ssh root@<address> cat /proc/screen > screen.bmp` saves it. What is written to it uses the desktop: `pointer X Y BUTTONS`,
`wheel UP`, and `key` with the bytes of a PC keyboard in hex. `desktop-use` on the development disk does both with names:
`desktop-use 'click 480 725' 'type sudoku' 'key enter' 'shot /tmp/screen.png'`.

`help` lists the commands. `dmesg` shows the boot log, `pci` the devices, `reboot` restarts the machine.

## Another kernel without the firmware

`boot <path> [options]` in the console starts the kernel in that file instead of the running one. The images stay in
memory, and the command line stays the same except for what is added. With `trial=120` among the options, the machine
restarts after 120 seconds unless someone sends `keep`, and then the boot loader starts its own kernel again. When
nobody keeps the next kernel either, that restart cuts the power for a moment, because a network card that is stuck
stays so through any other. `watchdog` restarts it after a panic, and after 15 seconds in which the clock did not tick.
With an ICH9 or an Intel chipset of the 8 series, the chipset's own timer also restarts a machine on which nothing works
any more, after 30 seconds. It keeps running when another kernel is started, so that one needs a driver for it too.

The kernel writes its log to a fixed place at the end of the memory as well, which keeps it through a restart. When a
kernel ended by a panic or by a watch, the next one shows the last lines, and has all of it in `/proc/last_log`.
`echo c > /proc/sysrq-trigger` makes a panic to try it.

## Development on the machine itself

`tools/dev-disk/build.sh IMAGE PUBLIC_KEY` makes an ext2 image with a login by key, compilers, debuggers, git and the
source. Who has the private half of the key can log in as root. `osboot` on it starts another kernel, on trial if asked
to. Programs that only know X11 get a window of Xwayland with a window manager in it, which `x11 --wait` opens when the
first of them starts and closes after the last.

The image also works as the second partition of the stick, and then work on it survives a restart:

1. Two partitions: FAT with what is in `build/usb`, made with `LINUX_IMG=IMAGE`, and one with the image. `resize2fs`
   makes the image as large as the partition.
2. Put a kernel in `/boot/kernel32.elf` of the image, and the options in `/boot/options.cfg`.
3. Start the entry with the root on the stick once, and run `osboot --keep`.

From then on the menu starts the root on the stick. The first volume with the name `osdev-root` is the root
(`root=NAME` on the command line). A start counts as good when a login over the network is possible. After two that were
not, the menu starts the small system for repairs in `/boot/rescue.elf` and `/boot/rescue.img`, and after that the copy
in memory from the first partition, which nothing on the running system writes to. They have the same login. Then it
begins again, because the network can have been away for a while. `osboot --install` stores the sums of these files, and
the menu starts nothing that is damaged. A system that ran and then stops answering restarts after ten minutes:
`osboot --watch` moves the end of a limit in `/proc/trial` while a login is possible.

The volume is marked while it is in use. After a power cut or a crash the next start finds the mark, and `/proc/needs_check`
names the volume. Then `osboot --repair` starts the small system once, which repairs the volume with `e2fsck` and starts
the usual system again. For that `rescue.img` needs `e2fsck`, `blkid` and `mount`. A disk can also be written by hand
(`mkfs.ext2 /dev/sdb1`, `dd`, `sfdisk`) as long as nothing on it is mounted or open; the root's own disk never is.
An image in a file is a disk, too: `mount -o loop image /mnt`, or `losetup -P -f image` for one with partitions.

`make quick` makes `build/quick/kernel32.elf` without optimization across crates. The first time takes minutes, a small
change after that seconds, so `make quick && osboot build/quick/kernel32.elf trial=180` is the way to try something.
`osboot --install KERNEL` replaces the kernel on the stick. `nousb` leaves the USB controllers as the firmware left them,
which is what the copy in memory should have: it has to work when the USB driver does not.

## Hardware

- **Network:** Intel 82540EM, I217 and I218, Realtek RTL8139, virtio. Other cards are not recognised.
- **Wi-Fi:** Intel 7260, see below.
- **Input:** PS/2, and USB behind a UHCI controller. Keyboards behind xHCI, as in most recent laptops, do not work.
- **Screen:** the framebuffer that UEFI provides.
- **Graphics processor:** Intel Haswell, see below. Others are not used, so programs draw with the CPU.
- **Disk:** IDE, AHCI, NVMe and USB storage behind UHCI, EHCI and xHCI, one disk for each kind of controller. It has to
  be in a socket of the machine, not in a hub.

### Graphics processor

Programs that use OpenGL draw with the graphics processor of a Haswell CPU through Mesa's driver `crocus`, which finds it as
`/dev/dri/renderD128`. The window manager still copies the finished pictures to the screen with the CPU. A batch that does not
end within 3 seconds is stopped, and its program gets an error. `nogpu` on the command line leaves the graphics processor
alone. `lxprobes lxi915` tests it.

### Virtual machines

A program can run virtual machines on an Intel CPU through `/dev/kvm`, with the interface of Linux, so QEMU with
`-accel kvm` works. The CPU needs EPT and "unrestricted guest", which it has since Westmere (2010), and the firmware must
not have turned VT-x off; `dmesg` says why there is no `/dev/kvm`. A guest can have 16 CPUs. The interrupt controllers and
the timer of a PC are in the kernel. Not here: AMD, guests inside guests, `irqfd` and `ioeventfd`, machine checks, moving a
running guest, and debugging one from outside. `lxprobes lxkvm` tests it, also on Linux.

### Wi-Fi

The Intel 7260 needs its firmware, `/lib/firmware/iwlwifi-7260-17.ucode` on the Linux root. The repository does not
contain it; the dev disk takes it from Debian. `dmesg` says when it is missing.

`wifi` shows the connection and the networks, and `wifi NAME` connects to one. It stores the key in
`/etc/osdev/wifi.conf`, so the next start connects by itself. The cable is used whenever it is plugged in; after
`echo prefer wifi > /proc/wifi` it is Wi-Fi.

Open networks and WPA2 with a password work, WPA3 and logins with a name do not. The driver uses 802.11ac and 802.11n
where the network has them, with two streams and up to 80 MHz. A Latitude 3340 receives 29 MB/s and sends 15 MB/s.

Without the tool, a program writes `join`, the name, and the password or its key in hexadecimal digits to `/proc/wifi`,
on a line each and in one call. `scan` and `leave` are the other two requests.

`make efitest` and `make bootmenutest` check the GRUB path in QEMU with OVMF firmware. There the screen stays on the firmware's own buffer,
so the test uses the network console.
