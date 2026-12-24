CC      := gcc
AS      := nasm
LD      := ld
OBJCOPY := objcopy
export QEMU ?= $(CURDIR)/tools/qemu.sh

# The kernel parses untrusted input with signed arithmetic, so overflow has to wrap (-fwrapv).
CFLAGS  := -std=gnu11 -ffreestanding -nostdlib \
           -fno-stack-protector -fno-pic -fno-pie -mcmodel=kernel \
           -mno-red-zone -mgeneral-regs-only -fwrapv \
           -fno-omit-frame-pointer \
           -Wall -Wextra -Ikernel/include -O2 -g -MMD -MP

ASFLAGS := -f elf64
LDFLAGS := -n -T linker.ld
# The image has a writable and executable segment for the eBPF JIT and the module loader, so newer ld
# warns about it. Older ld rejects the flag that silences the warning.
LDFLAGS += $(shell $(LD) --help 2>/dev/null | grep -q -- --no-warn-rwx-segments && echo --no-warn-rwx-segments)

# Quake does not start with QEMU's default 128 MB.
QEMUFLAGS := -no-reboot -no-shutdown -m 256M -smp 4

ACCEL := $(shell test -w /dev/kvm && echo -cpu host)

BUILD   := build
KERNEL64 := $(BUILD)/kernel.elf
KERNEL   := $(BUILD)/kernel32.elf
DISK      := $(BUILD)/fat.img

MKE2FS    := $(shell command -v mke2fs 2>/dev/null)
CLAUDE_BIN ?= $(shell readlink -f "$$(command -v claude 2>/dev/null)" 2>/dev/null)
FIREFOX_DIR ?= $(firstword $(wildcard /usr/lib64/firefox /usr/lib/firefox))
JDK_DIR ?= $(firstword $(wildcard /opt/openjdk-bin-25 /usr/lib/jvm/java-25-openjdk-amd64 /usr/lib/jvm/java-25-openjdk))
LXJAVAC := $(if $(JDK_DIR),$(JDK_DIR)/bin/javac)
MESA_SRC ?= $(lastword $(sort $(wildcard /var/cache/distfiles/mesa-[0-9]*.tar.xz)))
GCC_TARGET := $(shell $(CC) -dumpmachine)
GCC_MAJOR := $(shell $(CC) -dumpversion | cut -d. -f1)
# The driver cannot grow an extent tree or read hashed directories, so those features stay off.
EXT2SIZE := 4600M   # 512M -> 1500M -> 2200M -> 3200M -> 3900M -> 4600M (M2305/M2307/M2371: gp108 firmware + headroom; the 500 MB-free guard fired at 443 MB).
ifneq ($(MKE2FS),)
EXT2IMG   := $(BUILD)/ext2.img
EXT2FLAGS := -drive file=$(BUILD)/ext2.img,format=raw,if=ide
else
EXT2IMG   :=
EXT2FLAGS :=
endif

DISKFLAGS := -drive file=$(BUILD)/fat.img,format=raw,if=ide $(EXT2FLAGS)
NICFLAGS  := -netdev user,id=net0 -device e1000,netdev=net0
RTLNICFLAGS := -netdev user,id=net0 -device rtl8139,netdev=net0
VIRTIONICFLAGS := -netdev user,id=net0 -device virtio-net-pci,netdev=net0,disable-modern=on,disable-legacy=off
USBFLAGS  := -device piix3-usb-uhci,id=uhci -device usb-tablet,bus=uhci.0
AUDIODEV  ?= pa
AUDIOFLAGS := -device AC97,audiodev=snd0 -audiodev $(AUDIODEV),id=snd0
TESTAUDIOFLAGS := -device AC97,audiodev=snd0 -audiodev none,id=snd0
HDAAUDIOFLAGS := -device intel-hda -device hda-output,audiodev=snd0 -audiodev $(AUDIODEV),id=snd0
TESTHDAFLAGS := -device intel-hda -device hda-output,audiodev=snd0 -audiodev none,id=snd0

C_SRCS  := $(filter-out kernel/testmod.c,$(shell find kernel -name '*.c'))
ASM_SRCS:= $(filter-out kernel/asm/ap_trampoline.asm,$(shell find boot kernel -name '*.asm'))
OBJS    := $(patsubst %.c,$(BUILD)/%.o,$(C_SRCS)) \
           $(patsubst %.asm,$(BUILD)/%.o,$(ASM_SRCS))

.PHONY: all stackusagetest guestlogintest nodetest selfhosttest linuxabitest run run-rtl8139 run-virtio-net run-hda test rtl8139test virtionettest virtioblktest virtiorngtest virtioconsoletest nvmetest floppytest parttest blockdevtest raidtest ahcitest atapitest atalba48test idedmatest virtiogputest svgatest usbstoragetest usbkbdtest ehcitest xhcitest usbbottest layouttest layoutrendertest desktoptest ipctest hdatest httpdtest jstest lxinettest claudetest waylandtest firefoxtest firefoxpagetest lanreachabletest claudebashtest firefoxonscreentest faultvaddrtest ext2racetest bcachetest check check-all clean

all: $(KERNEL) $(DISK)

CARGO ?= cargo
CARGO_OUT := $(BUILD)/cargo
CARGO_BUILD = $(CARGO) --locked --offline --quiet
KERNEL_RS := $(CARGO_OUT)/x86_64-unknown-none/release/libkernel.a
PROGRAMS_OUT := $(CARGO_OUT)/x86_64-unknown-linux-gnu/release
RUST_PROGRAMS := gfxdemo

.PHONY: FORCE
PROGRAM_RS := $(PROGRAMS_OUT)/libprogram_c.a
HOST_RS := $(CARGO_OUT)/debug/libhost_c.a
$(KERNEL_RS): FORCE
	@$(CARGO_BUILD) rustc -p kernel --lib --crate-type staticlib --release --target x86_64-unknown-none --target-dir $(CARGO_OUT)

$(PROGRAM_RS): FORCE
	@CARGO_TARGET_X86_64_UNKNOWN_LINUX_GNU_RUSTFLAGS=-Crelocation-model=static \
	    $(CARGO_BUILD) rustc -p program-c --lib --crate-type staticlib --release --target x86_64-unknown-linux-gnu --target-dir $(CARGO_OUT)
$(HOST_RS): FORCE
	@$(CARGO_BUILD) rustc -p host-c --lib --crate-type staticlib --target-dir $(CARGO_OUT)

PROGRAM_LINK := -Crelocation-model=static -Clinker=$(LD) -Clinker-flavor=ld -Cdefault-linker-libraries=no \
	-Clink-arg=-T$(abspath user/user.ld) -Clink-arg=$(abspath $(BUILD)/user_ulib.o) -Clink-arg=$(abspath $(BUILD)/user_umalloc.o)
$(PROGRAMS_OUT)/.built: $(BUILD)/user_ulib.o $(BUILD)/user_umalloc.o user/user.ld FORCE
	@CARGO_TARGET_X86_64_UNKNOWN_LINUX_GNU_RUSTFLAGS="$(PROGRAM_LINK)" \
	    $(CARGO_BUILD) build -p programs --release --target x86_64-unknown-linux-gnu --target-dir $(CARGO_OUT)
	@touch $@
$(RUST_PROGRAMS:%=$(BUILD)/%.elf): $(BUILD)/%.elf: $(PROGRAMS_OUT)/.built
	@cmp -s $(PROGRAMS_OUT)/$* $@ || cp $(PROGRAMS_OUT)/$* $@

$(BUILD)/mkfatfs: tools/mkfatfs.c
	@mkdir -p $(BUILD)
	$(CC) -O2 -Wall -o $@ $<

$(BUILD)/dltest.so: user/dltest_lib.c Makefile
	@mkdir -p $(BUILD)
	$(CC) -shared -fPIC -nostdlib -ffreestanding -fno-stack-protector -mno-red-zone -fno-pie -O2 $< -o $@

$(BUILD)/dlbase.so: user/dlbase_lib.c Makefile
	@mkdir -p $(BUILD)
	$(CC) -shared -fPIC -nostdlib -ffreestanding -fno-stack-protector -mno-red-zone -fno-pie -O2 $< -o $@

$(BUILD)/dlext.so: user/dlext_lib.c Makefile
	@mkdir -p $(BUILD)
	$(CC) -shared -fPIC -nostdlib -ffreestanding -fno-stack-protector -mno-red-zone -fno-pie -O2 $< -o $@

$(DISK): $(BUILD)/mkfatfs $(BUILD)/dltest.so $(BUILD)/dlbase.so $(BUILD)/dlext.so $(BUILD)/testmod.ko
	$(BUILD)/mkfatfs $@

LXROOT  := $(BUILD)/lxroot
.PHONY: ff
ff:
	@tools/ff.sh $(URL)

FFURL_SRC := $(wildcard ffurl.txt)
ifneq ($(FFURL_SRC),)
FFURL_DST := $(LXROOT)/ffurl.txt
$(FFURL_DST): $(FFURL_SRC)
	@mkdir -p $(dir $@)
	@cp -f $< $@
	@echo "  FFURL   staged ./ffurl.txt -> /disk2/ffurl.txt ($$(wc -c < $<) bytes, not committed)"
else
FFURL_DST :=
endif
CLAUDE_CREDS ?= $(wildcard $(HOME)/.claude/.credentials.json)
GUEST_LOGIN := $(LXROOT)/root/.claude/.credentials.json
ifneq ($(CLAUDE_CREDS),)
$(GUEST_LOGIN): $(CLAUDE_CREDS)
	@install -D -m 600 $< $@
	@echo "  STAGE   the host's Claude Code login (CLAUDE_CREDS= leaves it out)"
endif

GUEST_OPTIONS := login=$(if $(CLAUDE_CREDS),yes,no) mesa=$(if $(MESA_SRC),yes,no)
$(BUILD)/guest-options: FORCE
	@mkdir -p $(BUILD)
	@[ "$$(cat $@ 2>/dev/null)" = "$(GUEST_OPTIONS)" ] || echo "$(GUEST_OPTIONS)" > $@
LXFLAGS := -static-pie -nostdlib -nostartfiles -fno-stack-protector \
           -fno-asynchronous-unwind-tables -O2
$(LXROOT)/hellofree: tools/lx/hellofree.c
	@mkdir -p $(LXROOT)
	$(CC) $(LXFLAGS) -o $@ $<
	@echo "  HOSTCC  $@ (a real Linux static-PIE binary)"

$(LXROOT)/hellolibc: tools/lx/hellolibc.c
	@mkdir -p $(LXROOT)
	$(CC) -static-pie -O2 -o $@ $<
	@echo "  HOSTCC  $@ (a real static-PIE LIBC binary)"

$(LXROOT)/lxfault: tools/lx/lxfault.c
	@mkdir -p $(LXROOT)
	$(CC) -static-pie -O2 -o $@ $<
	@echo "  HOSTCC  $@ (stops at an invalid instruction)"

$(LXROOT)/lxfileio: tools/lx/lxfileio.c
	@mkdir -p $(LXROOT)
	$(CC) -static-pie -O2 -o $@ $<
	@echo "  HOSTCC  $@ (glibc file I/O + directory listing)"

$(LXROOT)/lxbox: tools/lx/lxbox.c
	@mkdir -p $(LXROOT)
	$(CC) -static-pie -O2 -o $@ $<
	@echo "  HOSTCC  $@ (busybox-shaped multi-call binary: fork/execve/pipe)"

$(LXROOT)/lxcowprot: tools/lx/lxcowprot.c
	@mkdir -p $(LXROOT)
	$(CC) -static-pie -O2 -o $@ $<
	@echo "  HOSTCC  $@ (mprotect must not break copy-on-write, or forget a dirty page)"

$(LXROOT)/lxnone: tools/lx/lxnone.c
	@mkdir -p $(LXROOT)
	$(CC) -static-pie -O2 -o $@ $<
	@echo "  HOSTCC  $@ (PROT_NONE must FAULT, and must not discard what it protects)"

$(LXROOT)/lxsigctx: tools/lx/lxsigctx.c
	@mkdir -p $(LXROOT)
	$(CC) -static-pie -O2 -o $@ $<
	@echo "  HOSTCC  $@ (a handler must be able to MOVE THE PC -- how HotSpot does null checks)"

$(LXROOT)/lxmmap: tools/lx/lxmmap.c
	@mkdir -p $(LXROOT)
	$(CC) -static-pie -O2 -o $@ $<
	@echo "  HOSTCC  $@ (MAP_FIXED mmap)"

$(LXROOT)/lxwlraw: tools/lx/lxwlraw.c
	@mkdir -p $(LXROOT)
	$(CC) -static-pie -O2 -o $@ $<
	@echo "  HOSTCC  $@ (the Wayland handshake by hand, with a hexdump)"

tools/lx/gen/xdg-shell-client-protocol.h tools/lx/gen/xdg-shell-protocol.c:
	@mkdir -p tools/lx/gen
	@if command -v wayland-scanner >/dev/null 2>&1 && [ -f $(XDG_SHELL_XML) ]; then 	    wayland-scanner client-header $(XDG_SHELL_XML) tools/lx/gen/xdg-shell-client-protocol.h && 	    wayland-scanner private-code  $(XDG_SHELL_XML) tools/lx/gen/xdg-shell-protocol.c && 	    echo "  SCANNER tools/lx/gen/xdg-shell-*  (from $(XDG_SHELL_XML))"; 	 else echo "  SKIP    xdg-shell bindings (wayland-scanner or the XML is missing)"; fi

XDG_SHELL_XML ?= /usr/share/wayland-protocols/stable/xdg-shell/xdg-shell.xml

$(LXROOT)/lxwl: tools/lx/lxwl.c tools/lx/gen/xdg-shell-client-protocol.h tools/lx/gen/xdg-shell-protocol.c
	@mkdir -p $(LXROOT)
	@if [ -f tools/lx/gen/xdg-shell-protocol.c ]; then 	    $(CC) -O2 -Itools/lx/gen -o $@ $< tools/lx/gen/xdg-shell-protocol.c -lwayland-client -lwayland-cursor -lxkbcommon -lpthread && 	    echo "  HOSTCC  $@ (a REAL libwayland client + xdg-shell -- the same path Firefox uses)"; 	 else echo "  SKIP    $@ (no xdg-shell bindings)"; fi

$(LXROOT)/lxstress: tools/lx/lxstress.c
	@mkdir -p $(LXROOT)
	$(CC) -O2 -o $@ $< -lpthread
	@echo "  HOSTCC  $@ (mmap/thread/futex/signal churn: the shape Firefox dies in)"

$(LXROOT)/lxisa: tools/lx/lxisa.c
	@mkdir -p $(LXROOT)
	$(CC) -static-pie -O0 -o $@ $<
	@echo "  HOSTCC  $@ (which vector ISAs can actually execute under us)"

$(LXROOT)/lxtime: tools/lx/lxtime.c
	@mkdir -p $(LXROOT)
	$(CC) -static-pie -O2 -o $@ $< -lpthread
	@echo "  HOSTCC  $@ (absolute deadlines: a timed wait is neither a hang nor a spin)"

$(LXROOT)/lxnbpipe: tools/lx/lxnbpipe.c
	@mkdir -p $(LXROOT)
	$(CC) -static-pie -O2 -o $@ $<
	@echo "  HOSTCC  $@ (O_NONBLOCK on a pipe: the self-pipe drain every event loop runs)"

$(LXROOT)/lxpollout: tools/lx/lxpollout.c
	@mkdir -p $(LXROOT)
	$(CC) -static-pie -O2 -o $@ $<
	@echo "  HOSTCC  $@ (POLLOUT on a FULL socket: poll promised what the write refused)"

$(LXROOT)/lxpty: tools/lx/lxpty.c
	@mkdir -p $(LXROOT)
	$(CC) -static-pie -O2 -o $@ $< -lutil
	@echo "  HOSTCC  $@ (openpty from a Linux binary, and a full pty that reports what it took)"

$(LXROOT)/lxshcow: tools/lx/lxshcow.c
	@mkdir -p $(LXROOT)
	$(CC) -static-pie -O2 -o $@ $<
	@echo "  HOSTCC  $@ (a fork must not copy-on-write a MAP_SHARED page)"

$(LXROOT)/lxcage3: tools/lx/lxcage3.c
	@mkdir -p $(LXROOT)
	$(CC) -static-pie -O2 -o $@ $<
	@echo "  HOSTCC  $@ (JSC's pointer cage, argument-for-argument from the trace)"

$(LXROOT)/lxgcage: tools/lx/lxgcage.c
	@mkdir -p $(LXROOT)
	$(CC) -static-pie -O2 -o $@ $<
	@echo "  HOSTCC  $@ (reserve 8 GiB, trim to alignment, commit pieces: JSC's pointer cage)"

$(LXROOT)/lxwait: tools/lx/lxwait.c
	@mkdir -p $(LXROOT)
	$(CC) -static-pie -O2 -o $@ $< -lpthread
	@echo "  HOSTCC  $@ (fork/wait4/WNOHANG: the subprocess lifecycle Claude Code hung on)"

$(LXROOT)/lxsig: tools/lx/lxsig.c
	@mkdir -p $(LXROOT)
	$(CC) -static-pie -O2 -o $@ $<
	@echo "  HOSTCC  $@ (rt_sigaction/rt_sigprocmask honoured, not acknowledged)"

$(LXROOT)/lxfutex: tools/lx/lxfutex.c
	@mkdir -p $(LXROOT)
	$(CC) -static-pie -O2 -o $@ $< -lpthread
	@echo "  HOSTCC  $@ (a futex keyed by its PAGE stops working when fork moves the page)"

$(LXROOT)/lxzero: tools/lx/lxzero.c
	@mkdir -p $(LXROOT)
	$(CC) -static-pie -O2 -o $@ $<
	@echo "  HOSTCC  $@ (anonymous memory must be zero every time it is handed over)"

$(LXROOT)/lxstack: tools/lx/lxstack.c
	@mkdir -p $(LXROOT)
	$(CC) -static-pie -O2 -o $@ $< -lpthread
	@echo "  HOSTCC  $@ (a thread must be able to find its own stack: GC roots depend on it)"

$(LXROOT)/lxtsig: tools/lx/lxtsig.c
	@mkdir -p $(LXROOT)
	$(CC) -static-pie -O2 -o $@ $< -lpthread
	@echo "  HOSTCC  $@ (a signal sent to a thread must arrive at THAT thread)"

$(LXROOT)/lxtls: tools/lx/lxtls.c
	@mkdir -p $(LXROOT)
	$(CC) -static-pie -O2 -o $@ $< -lpthread
	@echo "  HOSTCC  $@ (every thread must see its own TLS, and a forked child must keep it)"

$(LXROOT)/lxlock: tools/lx/lxlock.c
	@mkdir -p $(LXROOT)
	$(CC) -static-pie -O2 -o $@ $<
	@echo "  HOSTCC  $@ (fcntl record locks + flock(2): both existed, neither was wired)"

$(LXROOT)/lxmsg: tools/lx/lxmsg.c
	@mkdir -p $(LXROOT)
	$(CC) -static-pie -O2 -o $@ $<
	@echo "  HOSTCC  $@ (sendmsg reported ENETUNREACH -- on a Unix socket -- for six different failures)"

$(LXROOT)/lxtlsmany: tools/lx/lxtlsmany.c
	@mkdir -p $(LXROOT)
	$(CC) -static-pie -O2 -o $@ $< -lpthread
	@echo "  HOSTCC  $@ (120 threads reading %fs:0x28 -- the scale Firefox dies at)"

$(LXROOT)/lxsockopt: tools/lx/lxsockopt.c
	@mkdir -p $(LXROOT)
	$(CC) -static-pie -O2 -o $@ $<
	@echo "  HOSTCC  $@ (getsockopt answered a confident ZERO to every option ever asked)"

$(LXROOT)/lxmadv: tools/lx/lxmadv.c
	@mkdir -p $(LXROOT)
	$(CC) -static-pie -O2 -o $@ $<
	@echo "  HOSTCC  $@ (MADV_DONTNEED kept every fork-shared page and returned success)"

$(LXROOT)/lxnread: tools/lx/lxnread.c
	@mkdir -p $(LXROOT)
	$(CC) -static-pie -O2 -o $@ $<
	@echo "  HOSTCC  $@ (FIONREAD was answered 'that descriptor is not a terminal')"

$(LXROOT)/lxrelolib.so: tools/lx/lxrelolib.c
	@mkdir -p $(LXROOT)
	$(CC) -shared -fPIC -O2 -o $@ $<
	@echo "  HOSTCC  $@ (4096 R_X86_64_RELATIVE pointers in .data.rel.ro, for ld.so to relocate)"

$(LXROOT)/lxrelo: tools/lx/lxrelo.c $(LXROOT)/lxrelolib.so
	@mkdir -p $(LXROOT)
	$(CC) -O2 -o $@ $< -L$(LXROOT) -l:lxrelolib.so -Wl,-rpath,/
	@echo "  HOSTCC  $@ (DYNAMIC on purpose: this tests ld.so's relocation arithmetic)"

$(LXROOT)/lxwrite: tools/lx/lxwrite.c
	@mkdir -p $(LXROOT)
	$(CC) -static-pie -O2 -o $@ $<
	@echo "  HOSTCC  $@ (the kernel half of Claude Code's Edit tool: openat/write/fsync/rename on ext2)"

$(LXROOT)/lxmapcmp: tools/lx/lxmapcmp.c
	@mkdir -p $(LXROOT)
	$(CC) -static-pie -O2 -o $@ $<
	@echo "  HOSTCC  $@ (a whole mapped library must equal its own file, both ways round)"

$(LXROOT)/lxpriv: tools/lx/lxpriv.c
	@mkdir -p $(LXROOT)
	$(CC) -static-pie -O2 -o $@ $<
	@echo "  HOSTCC  $@ (a MAP_PRIVATE file mapping must be private ACROSS PROCESSES)"

$(LXROOT)/lxcow: tools/lx/lxcow.c
	@mkdir -p $(LXROOT)
	$(CC) -static-pie -O2 -o $@ $< -lpthread
	@echo "  HOSTCC  $@ (concurrent COW breaks after fork must not lose writes)"

$(LXROOT)/gcstress.js: tools/lx/gcstress.js
	@mkdir -p $(LXROOT)
	@cp -f $< $@
	@echo "  STAGE   $@ (JSC heap integrity: a verified object graph across 40 collections)"

$(LXROOT)/gcstress2.js: tools/lx/gcstress2.js
	@mkdir -p $(LXROOT)
	@cp -f $< $@
	@echo "  STAGE   $@ (...the same, plus fork+exec of a real subprocess each round)"

$(LXROOT)/lxlongname: tools/lx/lxlongname.c
	@mkdir -p $(LXROOT)
	$(CC) -static-pie -O2 -o $@ $<
	@echo "  HOSTCC  $@ (a directory listing must give back the name that is there, to 255 chars)"

$(LXROOT)/lxepoll: tools/lx/lxepoll.c
	@mkdir -p $(LXROOT)
	$(CC) -static-pie -O2 -o $@ $<
	@echo "  HOSTCC  $@ (edge-triggered epoll must not lose an edge across an unobserved drain)"

$(LXROOT)/lxanon: tools/lx/lxanon.c
	@mkdir -p $(LXROOT)
	$(CC) -static-pie -O2 -o $@ $<
	@echo "  HOSTCC  $@ (the anonymous shared file every Wayland client makes)"

$(LXROOT)/lxcage: tools/lx/lxcage.c
	@mkdir -p $(LXROOT)
	$(CC) -static-pie -O2 -o $@ $<
	@echo "  HOSTCC  $@ (reserve, align, trim, and then USE it: JSC's pointer cage)"

$(LXROOT)/lxcwd: tools/lx/lxcwd.c
	@mkdir -p $(LXROOT)
	$(CC) -static-pie -O2 -o $@ $<
	@echo "  HOSTCC  $@ (every way a runtime can ask whether / exists)"

$(LXROOT)/lxgl: tools/lx/lxgl.c
	@mkdir -p $(LXROOT)
	$(CC) -O2 -I/usr/include/libdrm -o $@ $< -lEGL -lGLESv2 -ldrm -lwayland-client
	@echo "  HOSTCC  $@ (eight links from a GL call to the host iGPU)"

$(LXROOT)/lxnvdrm: tools/lx/lxnvdrm.c
	@mkdir -p $(LXROOT)
	$(CC) -O2 -I/usr/include/libdrm -o $@ $< -ldrm -lgbm
	@echo "  HOSTCC  $@ (what Mesa's nvc0 asks OS-DEV's nouveau render node)"

$(LXROOT)/lxdrm: tools/lx/lxdrm.c
	@mkdir -p $(LXROOT)
	$(CC) -static-pie -O2 -o $@ $<
	@echo "  HOSTCC  $@ (the four questions Mesa asks a render node)"

$(LXROOT)/lxmemfd: tools/lx/lxmemfd.c
	@mkdir -p $(LXROOT)
	$(CC) -static-pie -O2 -o $@ $<
	@echo "  HOSTCC  $@ (who owns the pages behind a memfd mapping)"

$(LXROOT)/lxscm: tools/lx/lxscm.c
	@mkdir -p $(LXROOT)
	$(CC) -static-pie -O2 -o $@ $<
	@echo "  HOSTCC  $@ (memfd + SCM_RIGHTS + MAP_SHARED: the wl_shm foundation)"

$(LXROOT)/lxnopiedyn: tools/lx/lxnopiedyn.c
	@mkdir -p $(LXROOT)
	$(CC) -no-pie -O2 -o $@ $<
	@echo "  HOSTCC  $@ (NON-PIE + DYNAMIC: Claude Code's exact ELF shape)"

$(LXROOT)/lxnopie: tools/lx/lxnopie.c
	@mkdir -p $(LXROOT)
	$(CC) -no-pie -static -O2 -o $@ $<
	@echo "  HOSTCC  $@ (NON-PIE ET_EXEC: needs the low 1 GiB to belong to the process)"

$(LXROOT)/lxinet: tools/lx/lxinet.c
	@mkdir -p $(LXROOT)
	$(CC) -static-pie -O2 -o $@ $<
	@echo "  HOSTCC  $@ (AF_INET sockets: DNS over UDP + HTTP over TCP, poll-driven)"

$(LXROOT)/lxgai: tools/lx/lxgai.c
	@mkdir -p $(LXROOT)/lib64 $(LXROOT)/usr/lib64
	$(CC) -O2 -o $@ $< -lresolv
	@for so in $$(ldd $@ 2>/dev/null | grep -oE '/[^ ]+\.so[^ ]*'); do \
	   d=$(LXROOT)$$(dirname $$so); mkdir -p $$d; cp -f $$so $$d/ 2>/dev/null || true; \
	 done
	@echo "  HOSTCC  $@ (glibc getaddrinfo: nsswitch -> libnss_dns -> resolv.conf)"

$(LXROOT)/lxport: tools/lx/lxport.c
	@mkdir -p $(LXROOT)
	$(CC) -O2 -static-pie -o $@ $<
	@echo "  HOSTCC  $@ (480 live datagram sockets: are any two on the same local port?)"

$(LXROOT)/lxdns: tools/lx/lxdns.c
	@mkdir -p $(LXROOT)/lib64 $(LXROOT)/usr/lib64
	$(CC) -O2 -o $@ $< -lresolv
	@for so in $$(ldd $@ 2>/dev/null | grep -oE '/[^ ]+\.so[^ ]*'); do \
	   d=$(LXROOT)$$(dirname $$so); mkdir -p $$d; cp -f $$so $$d/ 2>/dev/null || true; \
	 done
	@echo "  HOSTCC  $@ (200 getaddrinfo lookups: sample the intermittent EAI_AGAIN)"

$(LXROOT)/lxvmagap: tools/lx/lxvmagap.c
	@mkdir -p $(LXROOT)
	$(CC) -static-pie -O2 -o $@ $<
	@echo "  HOSTCC  $@ (big-mmap VMA overlap regression)"

$(LXROOT)/lxfmap: tools/lx/lxfmap.c
	@mkdir -p $(LXROOT)
	$(CC) -static-pie -O2 -o $@ $<
	@echo "  HOSTCC  $@ (file-backed mmap at an offset)"

$(LXROOT)/lxthread: tools/lx/lxthread.c
	@mkdir -p $(LXROOT)
	$(CC) -O2 -o $@ $< -lpthread
	@for so in $$(ldd $@ 2>/dev/null | grep -oE '/[^ ]+\.so[^ ]*'); do \
	   d=$(LXROOT)$$(dirname $$so); mkdir -p $$d; cp -f $$so $$d/ 2>/dev/null || true; \
	 done
	@echo "  HOSTCC  $@ (REAL pthreads: clone/futex/TLS)"

$(LXROOT)/lxdyn: tools/lx/lxdyn.c
	@mkdir -p $(LXROOT)/lib64 $(LXROOT)/usr/lib64
	$(CC) -O2 -o $@ $<
	@for so in $$(ldd $@ 2>/dev/null | grep -oE '/[^ ]+\.so[^ ]*'); do \
	   d=$(LXROOT)$$(dirname $$so); mkdir -p $$d; cp -f $$so $$d/ 2>/dev/null || true; \
	 done
	@echo "  HOSTCC  $@ (DYNAMICALLY linked, + its ld.so/libc staged)"

LXBINS := $(LXROOT)/lxfault $(LXROOT)/lxthread $(LXROOT)/lxdyn $(LXROOT)/hellofree $(LXROOT)/hellolibc $(LXROOT)/lxfileio $(LXROOT)/lxbox $(LXROOT)/lxmmap $(LXROOT)/lxnone $(LXROOT)/lxsigctx $(LXROOT)/lxcowprot $(LXROOT)/lxfmap $(LXROOT)/lxvmagap $(LXROOT)/lxinet $(LXROOT)/lxnopie $(LXROOT)/lxnopiedyn $(LXROOT)/lxscm $(LXROOT)/lxmemfd $(LXROOT)/lxcwd $(LXROOT)/lxcage $(LXROOT)/lxanon $(LXROOT)/lxnbpipe $(LXROOT)/lxpollout $(LXROOT)/lxpty $(LXROOT)/lxshcow $(LXROOT)/lxwait $(LXROOT)/lxepoll $(LXROOT)/lxlongname $(LXROOT)/lxsig $(LXROOT)/lxfutex $(LXROOT)/lxzero $(LXROOT)/lxstack $(LXROOT)/lxtsig $(LXROOT)/lxtls $(LXROOT)/lxlock $(LXROOT)/lxnread $(LXROOT)/lxmadv $(LXROOT)/lxsockopt $(LXROOT)/lxtlsmany $(LXROOT)/lxmsg $(LXROOT)/lxcow $(LXROOT)/lxpriv $(LXROOT)/lxmapcmp $(LXROOT)/lxwrite $(LXROOT)/lxrelo $(LXROOT)/gcstress.js $(LXROOT)/gcstress2.js $(LXROOT)/lxgcage $(LXROOT)/lxcage3 $(LXROOT)/lxtime $(LXROOT)/lxisa $(LXROOT)/lxstress $(LXROOT)/lxwl $(LXROOT)/lxwlraw $(LXROOT)/lxgai $(LXROOT)/lxdns $(LXROOT)/lxport $(LXROOT)/lxdrm $(LXROOT)/lxnvdrm $(LXROOT)/lxgl $(LXROOT)/lxgtk3

LXTOOLS := as ld objcopy nasm bash git grep sed awk find ps wc head tail cut sort uniq xargs tr env

$(LXROOT)/hello.s: tools/lx/hello.s
	@mkdir -p $(LXROOT)
	@cp -f $< $@
	@echo "  STAGE   $@ (source for the in-guest assemble+link demo)"

$(LXROOT)/hello.c: tools/lx/hello.c
	@mkdir -p $(LXROOT)
	@cp -f $< $@
	@echo "  STAGE   $@ (source for the in-guest COMPILE demo)"

$(LXROOT)/.src-staged: $(wildcard kernel/*.c kernel/include/*.h boot/*.asm kernel/asm/*.asm) tools/lx/Makefile.kernel
	@mkdir -p $(LXROOT)/src/build
	@cp -rp kernel boot linker.ld $(LXROOT)/src/ 2>/dev/null || true
	@rm -f $(LXROOT)/src/kernel/testmod.c
	@cp -fp tools/lx/Makefile.kernel $(LXROOT)/src/Makefile
	@cp -fp build/*.elf build/*.bin build/*.ko $(LXROOT)/src/build/ 2>/dev/null || true
	@printf '#include "ksyms.h"\nconst struct ksym ksyms[]={{0,0}};\nconst int ksyms_count=0;\n' > $(LXROOT)/src/ksyms_stub.c
	@rm -rf $(LXROOT)/src/.git
	@printf 'build/\n' > $(LXROOT)/src/.gitignore
	@cd $(LXROOT)/src && git init -q -b main >/dev/null 2>&1 && \
	   git add -A kernel boot linker.ld Makefile ksyms_stub.c .gitignore >/dev/null 2>&1 && \
	   git -c user.name='OS-DEV' -c user.email='osdev@localhost' \
	       -c commit.gpgsign=false commit -q \
	       -m 'OS-DEV kernel source as staged into the guest volume' >/dev/null 2>&1 && \
	   git repack -adq >/dev/null 2>&1 || true
	@touch $@
	@echo "  STAGE   $(LXROOT)/src (OS-DEV's own kernel source + Makefile + a real git repo, for the in-guest build)"

$(LXROOT)/ffpage.html: tools/lx/ffpage.html
	@mkdir -p $(LXROOT)
	@cp $< $@
	@echo "  STAGE   $@ (a real HTML page for Firefox to lay out)"

$(LXROOT)/lxgtk3: tools/lx/lxgtk3.c
	@mkdir -p $(LXROOT)
	@if pkg-config --exists gtk+-3.0 wayland-client; then \
	    $(CC) -O2 -o $@ $< $$(pkg-config --cflags --libs gtk+-3.0) -lwayland-client && echo "  HOSTCC  $@ (a GTK 3 client)"; \
	 else echo "  SKIP    $@ (no GTK 3 headers)"; fi

$(LXROOT)/ffinput.html: tools/lx/ffinput.html
	@mkdir -p $(LXROOT)
	@cp $< $@
	@echo "  STAGE   $@ (the CSS-only input probe page)"

$(LXROOT)/ffnav.html: tools/lx/ffnav.html
	@mkdir -p $(LXROOT)
	@cp -f $< $@ && echo "  STAGE   $@ (link-navigation start page)"

$(LXROOT)/ffnav2.html: tools/lx/ffnav2.html
	@mkdir -p $(LXROOT)
	@cp -f $< $@ && echo "  STAGE   $@ (link-navigation destination)"

$(LXROOT)/big.s: kernel/app.c
	@mkdir -p $(LXROOT)
	@$(CC) $(filter-out -MMD -MP -g,$(CFLAGS)) -S $< -o $@ 2>/dev/null || true
	@echo "  STAGE   $@ ($$(wc -c < $@) bytes of real assembly for the in-guest assembler)"

$(LXROOT)/Makefile.guest: tools/lx/Makefile.guest
	@mkdir -p $(LXROOT)
	@cp -f $< $@
	@echo "  STAGE   $@ (the Makefile GNU make runs INSIDE OS-DEV)"

$(LXROOT)/.jdk-staged:
	@if [ -d "$(JDK_DIR)" ]; then \
	    mkdir -p $(LXROOT)/opt/jdk && \
	    rsync -a --delete --copy-unsafe-links --exclude=/include --exclude=/man --exclude=/lib/ct.sym \
	          --exclude='/lib/server/classes*_coh.jsa' "$(JDK_DIR)/" $(LXROOT)/opt/jdk/ && \
	    echo "  STAGE   jdk <- $(JDK_DIR) ($$(du -sh $(LXROOT)/opt/jdk | cut -f1))"; \
	 else echo "  SKIP    jdk (no JDK 25 found; set JDK_DIR=)"; fi
	@touch $@

$(LXROOT)/opt/lxjava/LxJava.class: tools/lx/LxJava.java
	@mkdir -p $(dir $@)
	@if [ -x "$(LXJAVAC)" ]; then $(LXJAVAC) --release 25 -d $(dir $@) $< && \
	    echo "  JAVAC   $@ (a JVM doing on purpose what Minecraft makes it do)"; \
	 else echo "  SKIP    LxJava (no javac; set JDK_DIR=)"; fi

$(LXROOT)/.mesa-staged: tools/build-mesa-virgl.sh $(MESA_SRC) $(LXROOT)/.tools-staged
	@MESA_SRC="$(MESA_SRC)" tools/build-mesa-virgl.sh >/dev/null || { echo "  MESA    FAILED -- see tools/build-mesa-virgl.sh"; exit 1; }
	@echo "  MESA    $(LXROOT)/usr/lib64 (virgl + nouveau nvc0, no LLVM) staged AFTER the tool closure"
	@touch $@

$(LXROOT)/.tools-staged: tools/stage-linux-tool.sh $(LXROOT)/lxwl Makefile tools/lx/osdev-firefox-prefs.js
	@mkdir -p $(LXROOT)
	@for t in $(LXTOOLS); do tools/stage-linux-tool.sh $(LXROOT) $$t; done
	@tools/stage-linux-tool.sh $(LXROOT) make "$$(command -v gmake || command -v make)"
	@tools/stage-linux-tool.sh $(LXROOT) cc1  "$$(gcc -print-prog-name=cc1 2>/dev/null)"
	@tools/stage-linux-tool.sh $(LXROOT) collect2 "$$(gcc -print-prog-name=collect2 2>/dev/null)"
	@tools/stage-linux-tool.sh $(LXROOT) gcc
	@mkdir -p $(LXROOT)/bin
	@for t in bash git grep sed awk; do \
	    if [ -f $(LXROOT)/usr/bin/$$t ]; then cp -fp $(LXROOT)/usr/bin/$$t $(LXROOT)/bin/$$t; fi; \
	 done
	@echo "  STAGE   /bin aliases (bash git grep sed awk) -- execve uses the /bin path"
	@gi="$$(gcc -print-file-name=include 2>/dev/null)"; \
	 if [ -d "$$gi" ]; then mkdir -p $(LXROOT)$$gi && cp -rp "$$gi/." $(LXROOT)$$gi/ && \
	   echo "  STAGE   gcc freestanding headers <- $$gi"; fi
	@gi="$$(gcc -print-file-name=include 2>/dev/null)"; \
	 if [ -d "$$gi" ]; then mkdir -p $(LXROOT)/lib/gcc/$(GCC_TARGET)/$(GCC_MAJOR) && \
	   cp -rp "$$gi" $(LXROOT)/lib/gcc/$(GCC_TARGET)/$(GCC_MAJOR)/ && \
	   echo "  STAGE   gcc freestanding headers (also at /lib/gcc/...)"; fi
	@gv=$(GCC_MAJOR); gt=$(GCC_TARGET); 	 mkdir -p $(LXROOT)/libexec/gcc/$$gt/$$gv; 	 for p in cc1 collect2; do 	   src="$$(gcc -print-prog-name=$$p 2>/dev/null)"; 	   if [ -f "$$src" ]; then cp -f "$$src" $(LXROOT)/libexec/gcc/$$gt/$$gv/$$p; fi; 	 done; 	 echo "  STAGE   cc1 + collect2 (also at /libexec/gcc/$$gt/$$gv, where the driver looks)"
	@for t in mkdir rm cp touch printf nm; do tools/stage-linux-tool.sh $(LXROOT) $$t; done
	@mkdir -p $(LXROOT)/tmp $(LXROOT)/var/tmp && chmod 1777 $(LXROOT)/tmp $(LXROOT)/var/tmp
	@echo "  STAGE   /tmp and /var/tmp (mode 1777) -- a tool that cannot write a temp file cannot run"
	@mkdir -p $(LXROOT)/bin && for t in mkdir rm cp touch printf; do cp -fp $(LXROOT)/usr/bin/$$t $(LXROOT)/bin/$$t 2>/dev/null || true; done
	@tools/stage-linux-tool.sh $(LXROOT) bash
	@tools/stage-linux-tool.sh $(LXROOT) node
	@tools/stage-linux-tool.sh $(LXROOT) bun
	@if [ -f $(LXROOT)/lxwl ]; then tools/stage-linux-tool.sh $(LXROOT) lxwl $(abspath $(LXROOT)/lxwl); fi
	@for t in echo cat ls; do tools/stage-linux-tool.sh $(LXROOT) $$t; done
	@mkdir -p $(LXROOT)/bin && for t in echo cat ls; do cp -fp $(LXROOT)/usr/bin/$$t $(LXROOT)/bin/$$t 2>/dev/null || true; done
	@if [ -n "$(CLAUDE_BIN)" ] && [ -f "$(CLAUDE_BIN)" ]; then 	    tools/stage-linux-tool.sh $(LXROOT) claude "$(CLAUDE_BIN)"; 	 else echo "  SKIP    claude (not installed; set CLAUDE_BIN=/path to stage it)"; fi
	@if [ -d "$(FIREFOX_DIR)" ]; then 	    mkdir -p $(LXROOT)$(FIREFOX_DIR) && cp -a "$(FIREFOX_DIR)/." $(LXROOT)$(FIREFOX_DIR)/ && 	    echo "  STAGE   firefox <- $(FIREFOX_DIR) ($$(du -sh $(FIREFOX_DIR) | cut -f1))"; 	    tools/stage-linux-tool.sh $(LXROOT) libxul "$(FIREFOX_DIR)/libxul.so" >/dev/null 2>&1 || true; 	    n=0; for so in $$(ldd "$(FIREFOX_DIR)/libxul.so" 2>/dev/null | grep -oE '/[^ ]+\.so[^ ]*' | sort -u); do 	        r=$$(readlink -f "$$so" 2>/dev/null) || continue; [ -f "$$r" ] || continue; 	        mkdir -p $(LXROOT)$$(dirname "$$so") $(LXROOT)/usr/lib64; 	        cp -f "$$r" $(LXROOT)$$so; cp -f "$$r" $(LXROOT)/usr/lib64/$$(basename "$$so") 2>/dev/null || true; 	        n=$$((n+1)); done; 	    echo "  STAGE   libxul closure (+ $$n shared libs)"; 	 mkdir -p $(LXROOT)$(FIREFOX_DIR)/browser/defaults/preferences && cp -f tools/lx/osdev-firefox-prefs.js $(LXROOT)$(FIREFOX_DIR)/browser/defaults/preferences/osdev-prefs.js && echo "  STAGE   osdev-prefs.js (software WebRender: there is no EGL in this image)"; 	 for so in libsoftokn3.so libfreebl3.so libnssckbi.so libnssdbm3.so libnsssysinit.so; do for d in "$(FIREFOX_DIR)" /usr/lib64 /usr/lib; do if [ -f "$$d/$$so" ]; then cp -f "$$d/$$so" $(LXROOT)/usr/lib64/$$so; cp -f "$$d/$$so" $(LXROOT)$(FIREFOX_DIR)/$$so; break; fi; done; done; echo "  STAGE   NSS dlopen modules (softokn/freebl/nssckbi -- ldd cannot see these)"; 	 else echo "  SKIP    firefox (not installed; set FIREFOX_DIR=)"; fi
	@if [ -d /etc/fonts ]; then 	    mkdir -p $(LXROOT)/etc/fonts && cp -a /etc/fonts/. $(LXROOT)/etc/fonts/ && 	    echo "  STAGE   /etc/fonts"; fi
	@if [ -d /usr/share/fontconfig ]; then 	    mkdir -p $(LXROOT)/usr/share/fontconfig && cp -a /usr/share/fontconfig/. $(LXROOT)/usr/share/fontconfig/; fi
	@for f in dejavu liberation-fonts; do 	    if [ -d /usr/share/fonts/$$f ]; then mkdir -p $(LXROOT)/usr/share/fonts/$$f && 	      cp -a /usr/share/fonts/$$f/. $(LXROOT)/usr/share/fonts/$$f/ && 	      echo "  STAGE   fonts/$$f ($$(du -sh /usr/share/fonts/$$f | cut -f1))"; fi; done
	@if [ -f /usr/share/glib-2.0/schemas/gschemas.compiled ]; then 	    mkdir -p $(LXROOT)/usr/share/glib-2.0/schemas && 	    cp -f /usr/share/glib-2.0/schemas/gschemas.compiled $(LXROOT)/usr/share/glib-2.0/schemas/ && 	    echo "  STAGE   compiled GSettings schemas"; fi
	@mkdir -p $(LXROOT)/usr/share/X11/xkb && cp -a tools/xkb/. $(LXROOT)/usr/share/X11/xkb/ && 	  echo "  STAGE   OS-DEV's own XKB tree -> /usr/share/X11/xkb"
	@if [ -d /usr/share/icons/Adwaita/cursors ]; then 	    mkdir -p $(LXROOT)/usr/share/icons/Adwaita/cursors && 	    cp -a /usr/share/icons/Adwaita/cursors/. $(LXROOT)/usr/share/icons/Adwaita/cursors/ && 	    cp -f /usr/share/icons/Adwaita/index.theme $(LXROOT)/usr/share/icons/Adwaita/ 2>/dev/null; 	    echo "  STAGE   Adwaita cursors"; fi
	@if [ -d /usr/lib/locale ]; then mkdir -p $(LXROOT)/usr/lib/locale && 	    cp -a /usr/lib/locale/. $(LXROOT)/usr/lib/locale/ 2>/dev/null || true; fi
	@for d in /usr/share/mime /usr/share/icons/hicolor /usr/share/X11/locale; do 	    if [ -d $$d ]; then mkdir -p $(LXROOT)$$d && cp -a $$d/. $(LXROOT)$$d/ 2>/dev/null || true; fi; done
	@mkdir -p $(LXROOT)/bin && cp -f $(LXROOT)/usr/bin/bash $(LXROOT)/bin/sh
	@if [ -x $(LXROOT)/lxmapcmp ]; then 	    $(LXROOT)/lxmapcmp --gen /usr/lib64/firefox/libxul.so /usr/lib64/libgtk-3.so.0 	        /usr/lib64/libc.so.6 /ffpage.html=$(LXROOT)/ffpage.html $(FIREFOX_DIR)/browser/defaults/preferences/osdev-prefs.js=tools/lx/osdev-firefox-prefs.js > $(LXROOT)/lxmapcmp.manifest 2>/dev/null || true; 	    echo "  STAGE   lxmapcmp.manifest ($$(wc -l < $(LXROOT)/lxmapcmp.manifest) host-computed hashes)"; fi
	@touch $@

GP108_FW_SRC := /lib/firmware/nvidia/gp108
GP108_FW_DST := $(LXROOT)/lib/firmware/nvidia/gp108
$(LXROOT)/.fw-staged: $(LXROOT)/.tools-staged
	@if [ -d $(GP108_FW_SRC) ]; then \
	  rm -rf $(GP108_FW_DST); mkdir -p $(GP108_FW_DST); \
	  cp -rL $(GP108_FW_SRC)/. $(GP108_FW_DST)/; \
	  n=$$(find $(GP108_FW_DST) -type f | wc -l); \
	  b=$$(du -sk $(GP108_FW_DST) | cut -f1); \
	  if [ "$$n" -lt 20 ]; then \
	    echo "  FATAL   only $$n gp108 firmware files staged, expected 20."; \
	    echo "          ACR cannot authenticate a partial set; fix the source tree."; \
	    exit 1; fi; \
	  echo "  FW      gp108: $$n files, $$b KB (acr, gr, sec2, nvdec)"; \
	else \
	  echo "  FW      WARNING: $(GP108_FW_SRC) is absent -- the NVIDIA driver will"; \
	  echo "          have no signed microcode and secboot cannot run."; \
	fi
	@touch $@

EXT2_DEPS := $(BUILD)/guest-options $(if $(CLAUDE_CREDS),$(GUEST_LOGIN)) $(FFURL_DST) $(LXBINS) $(LXROOT)/.tools-staged $(if $(MESA_SRC),$(LXROOT)/.mesa-staged) $(LXROOT)/hello.s $(LXROOT)/hello.c $(LXROOT)/Makefile.guest $(LXROOT)/big.s $(LXROOT)/ffpage.html $(LXROOT)/ffinput.html $(LXROOT)/ffnav.html $(LXROOT)/ffnav2.html $(LXROOT)/.src-staged $(LXROOT)/.fw-staged $(LXROOT)/.jdk-staged $(LXROOT)/opt/lxjava/LxJava.class
MKE2FS_FLAGS := -F -q -b 4096 -O ^resize_inode,^dir_index,^ext_attr,^has_journal,^extent

.PHONY: lxroot-ready
lxroot-ready: $(EXT2_DEPS)

print-%:
	@echo '$($*)'

$(BUILD)/ext2.img: $(EXT2_DEPS)
	@[ -n "$(CLAUDE_CREDS)" ] || [ ! -e $(GUEST_LOGIN) ] || { \
	    echo "  FATAL   $(GUEST_LOGIN) is left from an earlier build; delete it or run make clean"; exit 1; }
	@[ -n "$(MESA_SRC)" ] || echo "  SKIP    mesa, so no OpenGL in the guest (MESA_SRC= names a source tarball)"
	@mkdir -p $(BUILD)
	@rm -f $@ && truncate -s $(EXT2SIZE) $@
	@mke2fs $(MKE2FS_FLAGS) -d $(LXROOT) $@ >/dev/null 2>&1
	@echo "  MKE2FS  $@ ($(EXT2SIZE), 4K blocks, classic ext2, Linux binaries staged in)"
	@python3 -c "import struct,sys; f=open('$@','rb'); f.seek(1024); sb=f.read(1024); 	 tb,fb=struct.unpack_from('<I',sb,4)[0],struct.unpack_from('<I',sb,12)[0]; 	 ti,fi=struct.unpack_from('<I',sb,0)[0],struct.unpack_from('<I',sb,16)[0]; 	 mb=fb*4096//1048576; 	 print('  SPACE   %d MB free (%.1f%%), %d inodes free' % (mb, 100.0*fb/tb, fi)); 	 sys.exit(0 if mb >= 500 else 1)" || 	  { echo '  FATAL   the image is nearly full before the guest has written a byte.'; 	    echo '          Raise EXT2SIZE in the Makefile -- a full ext2 makes every'; 	    echo '          runtime mkdir/write fail, which presents as a hung desktop.'; exit 1; }

$(BUILD)/%.o: %.c Makefile
	@mkdir -p $(dir $@)
	$(CC) $(CFLAGS) -c $< -o $@

# JavaScript numbers are doubles, which need SSE. The scheduler saves FPU state for every task.
$(BUILD)/kernel/js.o: kernel/js.c Makefile
	@mkdir -p $(dir $@)
	$(CC) $(filter-out -mgeneral-regs-only,$(CFLAGS)) -msse2 -mfpmath=sse -c $< -o $@

$(BUILD)/testmod.ko: kernel/testmod.c Makefile
	@mkdir -p $(dir $@)
	$(CC) $(CFLAGS) -c $< -o $@
$(BUILD)/kernel/asm/mod_blob.o: $(BUILD)/testmod.ko

$(BUILD)/%.o: %.asm
	@mkdir -p $(dir $@)
	$(AS) $(ASFLAGS) $< -o $@

USER_CFLAGS := -ffreestanding -nostdlib -fno-pic -fno-pie -mno-red-zone \
               -mgeneral-regs-only -std=gnu11 -O2 -fwrapv -Wall -Ikernel/include -MMD -MP
USER_ELFS := $(BUILD)/shell.elf $(BUILD)/clock.elf $(BUILD)/calc.elf $(BUILD)/snake.elf $(BUILD)/editor.elf $(BUILD)/g2048.elf $(BUILD)/life.elf $(BUILD)/tetris.elf $(BUILD)/breakout.elf $(BUILD)/mines.elf $(BUILD)/sudoku.elf $(BUILD)/calendar.elf $(BUILD)/timer.elf $(BUILD)/mandel.elf $(BUILD)/piano.elf $(BUILD)/maze.elf $(BUILD)/adv.elf $(BUILD)/matrix.elf $(BUILD)/paint.elf $(BUILD)/hangman.elf $(BUILD)/jukebox.elf $(BUILD)/ttt.elf $(BUILD)/bj.elf $(BUILD)/typing.elf $(BUILD)/simon.elf $(BUILD)/c4.elf $(BUILD)/wordle.elf $(BUILD)/gfxdemo.elf $(BUILD)/scene3d.elf $(BUILD)/terrain.elf $(BUILD)/demoscene.elf $(BUILD)/doom.elf $(BUILD)/quake.elf $(BUILD)/nes.elf $(BUILD)/reversi.elf $(BUILD)/lights.elf $(BUILD)/fifteen.elf $(BUILD)/mastermind.elf $(BUILD)/pong.elf $(BUILD)/halflife.elf $(BUILD)/memory.elf $(BUILD)/sokoban.elf $(BUILD)/battleship.elf $(BUILD)/pig.elf $(BUILD)/raycast.elf $(BUILD)/tron.elf $(BUILD)/spaceinv.elf $(BUILD)/asteroids.elf $(BUILD)/flappy.elf $(BUILD)/gb.elf $(BUILD)/lander.elf $(BUILD)/yahtzee.elf $(BUILD)/checkers.elf $(BUILD)/gomoku.elf $(BUILD)/frogger.elf $(BUILD)/chess.elf $(BUILD)/vpoker.elf $(BUILD)/mancala.elf $(BUILD)/dotsbox.elf $(BUILD)/missile.elf $(BUILD)/pacman.elf $(BUILD)/solitaire.elf $(BUILD)/gems.elf $(BUILD)/columns.elf $(BUILD)/freecell.elf $(BUILD)/spider.elf $(BUILD)/sandbox.elf $(BUILD)/forth.elf $(BUILD)/cc.elf $(BUILD)/crash.elf $(BUILD)/futex.elf $(BUILD)/nettcp.elf $(BUILD)/crashinfo.elf $(BUILD)/forktest.elf $(BUILD)/execdemo.elf $(BUILD)/nstest.elf $(BUILD)/steptest.elf $(BUILD)/scnotify.elf $(BUILD)/fswaittest.elf $(BUILD)/sigfdtest.elf $(BUILD)/bpftest.elf $(BUILD)/fantest.elf $(BUILD)/iouringtest.elf $(BUILD)/msealtest.elf $(BUILD)/httpd.elf $(BUILD)/uffdtest.elf $(BUILD)/mmapfile.elf $(BUILD)/threads.elf $(BUILD)/robustfutex.elf $(BUILD)/overlay.elf $(BUILD)/pcwd.elf $(BUILD)/hexedit.elf $(BUILD)/aclock.elf $(BUILD)/sysgraph.elf $(BUILD)/taskman.elf $(BUILD)/gcal.elf $(BUILD)/gauges.elf $(BUILD)/gsw.elf $(BUILD)/bclock.elf $(BUILD)/gfont.elf $(BUILD)/gtimer.elf $(BUILD)/imgview.elf $(BUILD)/gcalc.elf $(BUILD)/gcolor.elf $(BUILD)/gfire.elf $(BUILD)/gmetro.elf $(BUILD)/gconv.elf $(BUILD)/gbase.elf $(BUILD)/gpass.elf $(BUILD)/gclip.elf $(BUILD)/gtodo.elf $(BUILD)/gseq.elf $(BUILD)/pietest.elf $(BUILD)/jsrun.elf $(BUILD)/imgdec.elf $(BUILD)/httpget.elf $(BUILD)/webview.elf $(BUILD)/sheet.elf $(BUILD)/plot.elf $(BUILD)/gpaint.elf $(BUILD)/gjson.elf $(BUILD)/gregex.elf $(BUILD)/gdiff.elf $(BUILD)/garc.elf $(BUILD)/ghash.elf

$(BUILD)/user_%.o: user/%.c Makefile
	@mkdir -p $(BUILD)
	$(CC) $(USER_CFLAGS) -c $< -o $@

$(BUILD)/user_cc.o: user/cc.c Makefile
	@mkdir -p $(BUILD)
	$(CC) $(USER_CFLAGS) -w -c user/cc.c -o $@

$(BUILD)/user_crash.o: user/crash.c Makefile
	@mkdir -p $(BUILD)
	$(CC) $(USER_CFLAGS) -fno-omit-frame-pointer -c user/crash.c -o $@

$(BUILD)/%.elf: $(BUILD)/user_%.o $(BUILD)/user_ulib.o $(BUILD)/user_umalloc.o user/user.ld
	$(LD) -T user/user.ld -o $@ $(BUILD)/user_$*.o $(BUILD)/user_ulib.o $(BUILD)/user_umalloc.o
	@echo "Built $@ (userspace program)"

$(BUILD)/pietest.elf: user/pietest.c Makefile
	@mkdir -p $(BUILD)
	$(CC) -ffreestanding -nostdlib -fPIE -pie -mno-red-zone -mcmodel=small -std=gnu11 -O2 -w -e _start -o $@ user/pietest.c
	@echo "Built $@ (PIE test executable)"

DOOM_CFLAGS := -ffreestanding -nostdlib -fno-pic -fno-pie -mno-red-zone \
               -std=gnu11 -O2 -w -fcommon -msse2 -mfpmath=sse \
               -Iuser/doom/include -Ikernel/include \
               -DDOOMGENERIC_RESX=320 -DDOOMGENERIC_RESY=200 -DNORMALUNIX

DOOM_SRCS := $(wildcard user/doom/*.c)
DOOM_OBJS := $(patsubst user/doom/%.c,$(BUILD)/doom/%.o,$(DOOM_SRCS))

$(BUILD)/doom/%.o: user/doom/%.c Makefile
	@mkdir -p $(BUILD)/doom
	$(CC) $(DOOM_CFLAGS) -c $< -o $@

$(BUILD)/doom.elf: $(DOOM_OBJS) $(BUILD)/user_ulib.o $(BUILD)/user_umalloc.o user/user.ld
	$(LD) -T user/user.ld -o $@ $(DOOM_OBJS) $(BUILD)/user_ulib.o $(BUILD)/user_umalloc.o
	@echo "Built $@ (DOOM)"

QUAKE_CFLAGS := -ffreestanding -nostdlib -fno-pic -fno-pie -mno-red-zone \
                -std=gnu11 -O2 -w -fcommon -msse2 -mfpmath=sse \
                -Iuser/quake/include -Iuser/quake -Ikernel/include \
                -DQUAKEGENERIC_RESX=320 -DQUAKEGENERIC_RESY=240 -DNORMALUNIX

QUAKE_SRCS := $(wildcard user/quake/*.c)
QUAKE_OBJS := $(patsubst user/quake/%.c,$(BUILD)/quake/%.o,$(QUAKE_SRCS))

$(BUILD)/quake/%.o: user/quake/%.c Makefile
	@mkdir -p $(BUILD)/quake
	$(CC) $(QUAKE_CFLAGS) -c $< -o $@

$(BUILD)/quake.elf: $(QUAKE_OBJS) $(BUILD)/user_ulib.o $(BUILD)/user_umalloc.o user/user.ld
	$(LD) -T user/user.ld -o $@ $(QUAKE_OBJS) $(BUILD)/user_ulib.o $(BUILD)/user_umalloc.o
	@echo "Built $@ (Quake)"

NES_CFLAGS := -ffreestanding -nostdlib -fno-pic -fno-pie -mno-red-zone \
              -std=gnu11 -O2 -w -fcommon -msse2 -mfpmath=sse \
              -Iuser/nes -Iuser/nes/include -Ikernel/include

NES_SRCS := $(wildcard user/nes/*.c)
NES_OBJS := $(patsubst user/nes/%.c,$(BUILD)/nes/%.o,$(NES_SRCS))

$(BUILD)/nes/%.o: user/nes/%.c Makefile
	@mkdir -p $(BUILD)/nes
	$(CC) $(NES_CFLAGS) -c $< -o $@

$(BUILD)/nes.elf: $(NES_OBJS) $(BUILD)/user_ulib.o $(BUILD)/user_umalloc.o user/user.ld
	$(LD) -T user/user.ld -o $@ $(NES_OBJS) $(BUILD)/user_ulib.o $(BUILD)/user_umalloc.o
	@echo "Built $@ (NES)"

GB_CFLAGS := -ffreestanding -nostdlib -fno-pic -fno-pie -mno-red-zone \
             -std=gnu11 -O2 -w -fcommon -msse2 -mfpmath=sse \
             -Iuser/gb -Iuser/gb/include -Ikernel/include

GB_SRCS := $(wildcard user/gb/*.c)
GB_OBJS := $(patsubst user/gb/%.c,$(BUILD)/gb/%.o,$(GB_SRCS))

$(BUILD)/gb/%.o: user/gb/%.c Makefile
	@mkdir -p $(BUILD)/gb
	$(CC) $(GB_CFLAGS) -c $< -o $@

$(BUILD)/gb.elf: $(GB_OBJS) $(BUILD)/user_ulib.o $(BUILD)/user_umalloc.o user/user.ld
	$(LD) -T user/user.ld -o $@ $(GB_OBJS) $(BUILD)/user_ulib.o $(BUILD)/user_umalloc.o
	@echo "Built $@ (Game Boy)"

$(BUILD)/raycast.elf: user/raycast.c $(BUILD)/user_ulib.o $(BUILD)/user_umalloc.o user/user.ld Makefile
	@mkdir -p $(BUILD)
	$(CC) -ffreestanding -nostdlib -fno-pic -fno-pie -mno-red-zone -std=gnu11 -O2 -w \
	      -msse2 -mfpmath=sse -Ikernel/include -c user/raycast.c -o $(BUILD)/raycast_app.o
	$(LD) -T user/user.ld -o $@ $(BUILD)/raycast_app.o $(BUILD)/user_ulib.o $(BUILD)/user_umalloc.o
	@echo "Built $@ (Raycaster)"

$(BUILD)/jsrun.elf: user/jsrun.c kernel/js.c $(BUILD)/user_ulib.o $(BUILD)/user_umalloc.o user/user.ld Makefile
	@mkdir -p $(BUILD)
	$(CC) -ffreestanding -nostdlib -fno-pic -fno-pie -mno-red-zone -std=gnu11 -O2 -w \
	      -msse2 -mfpmath=sse -Ikernel/include -DJS_RING3 -DJS_ARENA=16777216 \
	      -c kernel/js.c -o $(BUILD)/jsrun_js.o
	$(CC) -ffreestanding -nostdlib -fno-pic -fno-pie -mno-red-zone -std=gnu11 -O2 -Wall \
	      -msse2 -mfpmath=sse -Ikernel/include -c user/jsrun.c -o $(BUILD)/jsrun_app.o
	$(LD) -T user/user.ld -o $@ $(BUILD)/jsrun_app.o $(BUILD)/jsrun_js.o $(BUILD)/user_ulib.o $(BUILD)/user_umalloc.o
	@echo "Built $@ (ring-3 JavaScript engine)"

$(BUILD)/gregex.elf: user/gregex.c kernel/js.c $(BUILD)/user_ulib.o $(BUILD)/user_umalloc.o user/user.ld Makefile
	@mkdir -p $(BUILD)
	$(CC) -ffreestanding -nostdlib -fno-pic -fno-pie -mno-red-zone -std=gnu11 -O2 -w \
	      -msse2 -mfpmath=sse -Ikernel/include -DJS_RING3 -DJS_ARENA=16777216 \
	      -c kernel/js.c -o $(BUILD)/gregex_js.o
	$(CC) -ffreestanding -nostdlib -fno-pic -fno-pie -mno-red-zone -std=gnu11 -O2 -Wall \
	      -msse2 -mfpmath=sse -Ikernel/include -c user/gregex.c -o $(BUILD)/gregex_app.o
	$(LD) -T user/user.ld -o $@ $(BUILD)/gregex_app.o $(BUILD)/gregex_js.o $(BUILD)/user_ulib.o $(BUILD)/user_umalloc.o
	@echo "Built $@ (regex tester)"

IMGDEC_CC = $(CC) -ffreestanding -nostdlib -fno-pic -fno-pie -mno-red-zone -std=gnu11 -O2 -msse2 -mfpmath=sse -Ikernel/include -Iuser
$(BUILD)/imgdec.elf: user/imgdec.c kernel/png.c kernel/gif.c kernel/jpeg.c kernel/bmp.c kernel/svg.c kernel/webp.c kernel/inflate.c $(BUILD)/user_ulib.o $(BUILD)/user_umalloc.o user/user.ld Makefile
	@mkdir -p $(BUILD)
	$(IMGDEC_CC) -w -DPNG_THREADED -c kernel/png.c     -o $(BUILD)/imgdec_png.o
	$(IMGDEC_CC) -w -DGIF_THREADED -c kernel/gif.c     -o $(BUILD)/imgdec_gif.o
	$(IMGDEC_CC) -w -DJPEG_THREADED -c kernel/jpeg.c    -o $(BUILD)/imgdec_jpeg.o
	$(IMGDEC_CC) -w -c kernel/bmp.c     -o $(BUILD)/imgdec_bmp.o
	$(IMGDEC_CC) -w -c kernel/svg.c     -o $(BUILD)/imgdec_svg.o
	$(IMGDEC_CC) -w -c kernel/webp.c    -o $(BUILD)/imgdec_webp.o
	$(IMGDEC_CC) -w -c kernel/inflate.c -o $(BUILD)/imgdec_inflate.o
	$(IMGDEC_CC) -w -c kernel/font.c    -o $(BUILD)/imgdec_font.o
	$(IMGDEC_CC) -w -c kernel/fontext.c -o $(BUILD)/imgdec_fontext.o
	$(IMGDEC_CC) -Wall -c user/imgdec.c -o $(BUILD)/imgdec_app.o
	$(LD) -T user/user.ld -o $@ $(BUILD)/imgdec_app.o $(BUILD)/imgdec_png.o $(BUILD)/imgdec_gif.o $(BUILD)/imgdec_jpeg.o $(BUILD)/imgdec_bmp.o $(BUILD)/imgdec_svg.o $(BUILD)/imgdec_webp.o $(BUILD)/imgdec_inflate.o $(BUILD)/imgdec_font.o $(BUILD)/imgdec_fontext.o $(BUILD)/user_ulib.o $(BUILD)/user_umalloc.o
	@echo "Built $@ (ring-3 image decoders)"

$(BUILD)/gpaint.elf: user/gpaint.c kernel/png_encode.c kernel/deflate.c $(BUILD)/user_ulib.o $(BUILD)/user_umalloc.o user/user.ld Makefile
	@mkdir -p $(BUILD)
	$(IMGDEC_CC) -w -c kernel/png_encode.c -o $(BUILD)/gpaint_pngenc.o
	$(IMGDEC_CC) -w -DDEFLATE_HOST -c kernel/deflate.c -o $(BUILD)/gpaint_deflate.o   # DEFLATE_HOST = ring-3 build: no privileged cli in the lock
	$(IMGDEC_CC) -Wall -c user/gpaint.c    -o $(BUILD)/gpaint_app.o
	$(LD) -T user/user.ld -o $@ $(BUILD)/gpaint_app.o $(BUILD)/gpaint_pngenc.o $(BUILD)/gpaint_deflate.o $(BUILD)/user_ulib.o $(BUILD)/user_umalloc.o
	@echo "Built $@ (paint, with PNG export)"

$(BUILD)/imgview.elf: user/imgview.c kernel/png.c kernel/gif.c kernel/jpeg.c kernel/bmp.c kernel/svg.c kernel/webp.c kernel/inflate.c kernel/font.c $(BUILD)/user_ulib.o $(BUILD)/user_umalloc.o user/user.ld Makefile
	@mkdir -p $(BUILD)
	$(IMGDEC_CC) -w -DPNG_THREADED -c kernel/png.c     -o $(BUILD)/imgview_png.o
	$(IMGDEC_CC) -w -DGIF_THREADED -c kernel/gif.c     -o $(BUILD)/imgview_gif.o
	$(IMGDEC_CC) -w -DJPEG_THREADED -c kernel/jpeg.c    -o $(BUILD)/imgview_jpeg.o
	$(IMGDEC_CC) -w -c kernel/bmp.c     -o $(BUILD)/imgview_bmp.o
	$(IMGDEC_CC) -w -c kernel/svg.c     -o $(BUILD)/imgview_svg.o
	$(IMGDEC_CC) -w -c kernel/webp.c    -o $(BUILD)/imgview_webp.o
	$(IMGDEC_CC) -w -c kernel/inflate.c -o $(BUILD)/imgview_inflate.o
	$(IMGDEC_CC) -w -c kernel/font.c    -o $(BUILD)/imgview_font.o
	$(IMGDEC_CC) -Wall -c user/imgview.c -o $(BUILD)/imgview_app.o
	$(LD) -T user/user.ld -o $@ $(BUILD)/imgview_app.o $(BUILD)/imgview_png.o $(BUILD)/imgview_gif.o $(BUILD)/imgview_jpeg.o $(BUILD)/imgview_bmp.o $(BUILD)/imgview_svg.o $(BUILD)/imgview_webp.o $(BUILD)/imgview_inflate.o $(BUILD)/imgview_font.o $(BUILD)/user_ulib.o $(BUILD)/user_umalloc.o
	@echo "Built $@ (ring-3 image viewer)"

WEBVIEW_CC = $(CC) -ffreestanding -nostdlib -fno-pic -fno-pie -mno-red-zone -std=gnu11 -O2 -msse2 -mfpmath=sse -Ikernel/include -Iuser -w
WEBVIEW_PARSERS = png gif jpeg bmp svg webp inflate font fontext http cssprop color htmlentity htmlattr reader
WEBVIEW_TLS_CC = $(CC) -ffreestanding -nostdlib -fno-pic -fno-pie -mno-red-zone -mgeneral-regs-only -std=gnu11 -O2 -Ikernel/include -w
WEBVIEW_CRYPTO = aes aesgcm bignum chachapoly ecdsa hkdf rsa sha256 sha512 x25519 x509 rootca
$(BUILD)/webview.elf: user/webview.c kernel/browser.c kernel/js.c $(patsubst %,kernel/%.c,$(WEBVIEW_PARSERS)) kernel/tls.c $(patsubst %,kernel/%.c,$(WEBVIEW_CRYPTO)) $(PROGRAM_RS) $(BUILD)/user_ulib.o $(BUILD)/user_umalloc.o user/user.ld Makefile
	@mkdir -p $(BUILD)
	$(WEBVIEW_CC) -DBROWSER_RING3 -c kernel/browser.c -o $(BUILD)/webview_browser.o
	$(WEBVIEW_CC) -DJS_RING3 -DJS_ARENA=16777216 -c kernel/js.c -o $(BUILD)/webview_js.o
	@for m in $(WEBVIEW_PARSERS); do echo "  CC kernel/$$m.c (ring-3 browser)"; extra=""; [ "$$m" = "jpeg" ] && extra="-DJPEG_THREADED"; [ "$$m" = "png" ] && extra="-DPNG_THREADED"; [ "$$m" = "gif" ] && extra="-DGIF_THREADED"; $(WEBVIEW_CC) $$extra -c kernel/$$m.c -o $(BUILD)/webview_$$m.o || exit 1; done
	$(WEBVIEW_TLS_CC) -DTLS_RING3 -c kernel/tls.c -o $(BUILD)/webview_tls.o
	@for m in $(WEBVIEW_CRYPTO); do echo "  CC kernel/$$m.c (ring-3 browser TLS/crypto)"; extra=""; [ "$$m" = "aes" ] && extra="-DAES_RING3"; $(WEBVIEW_TLS_CC) $$extra -c kernel/$$m.c -o $(BUILD)/webview_$$m.o || exit 1; done
	$(WEBVIEW_CC) -c user/webview.c -o $(BUILD)/webview_app.o
	$(LD) -T user/user.ld -o $@ $(BUILD)/webview_app.o $(BUILD)/webview_browser.o $(BUILD)/webview_js.o $(patsubst %,$(BUILD)/webview_%.o,$(WEBVIEW_PARSERS)) $(BUILD)/webview_tls.o $(patsubst %,$(BUILD)/webview_%.o,$(WEBVIEW_CRYPTO)) $(BUILD)/user_ulib.o $(BUILD)/user_umalloc.o $(PROGRAM_RS)
	@echo "Built $@ (ring-3 web browser + ring-3 TLS)"

HTTPGET_CC = $(CC) -ffreestanding -nostdlib -fno-pic -fno-pie -mno-red-zone -mgeneral-regs-only -std=gnu11 -O2 -Ikernel/include
HTTPGET_CRYPTO = aes aesgcm bignum chachapoly ecdsa hkdf rsa sha256 sha512 x25519 x509 rootca
$(BUILD)/httpget.elf: user/httpget.c kernel/tls.c $(PROGRAM_RS) $(patsubst %,kernel/%.c,$(HTTPGET_CRYPTO)) $(BUILD)/user_ulib.o $(BUILD)/user_umalloc.o user/user.ld Makefile
	@mkdir -p $(BUILD)
	$(HTTPGET_CC) -w -DTLS_RING3 -c kernel/tls.c -o $(BUILD)/httpget_tls.o
	@for m in $(HTTPGET_CRYPTO); do echo "  CC kernel/$$m.c (ring-3 crypto)"; extra=""; [ "$$m" = "aes" ] && extra="-DAES_RING3"; $(HTTPGET_CC) -w $$extra -c kernel/$$m.c -o $(BUILD)/httpget_$$m.o || exit 1; done
	$(HTTPGET_CC) -Wall -c user/httpget.c -o $(BUILD)/httpget_app.o
	$(LD) -T user/user.ld -o $@ $(BUILD)/httpget_app.o $(BUILD)/httpget_tls.o $(patsubst %,$(BUILD)/httpget_%.o,$(HTTPGET_CRYPTO)) $(BUILD)/user_ulib.o $(BUILD)/user_umalloc.o $(PROGRAM_RS)
	@echo "Built $@ (ring-3 TLS 1.3 client)"

$(BUILD)/scene3d.elf: user/scene3d.c $(BUILD)/user_ulib.o $(BUILD)/user_umalloc.o user/user.ld Makefile
	@mkdir -p $(BUILD)
	$(CC) -ffreestanding -nostdlib -fno-pic -fno-pie -mno-red-zone -std=gnu11 -O2 -w \
	      -msse2 -mfpmath=sse -Ikernel/include -c user/scene3d.c -o $(BUILD)/scene3d_app.o
	$(LD) -T user/user.ld -o $@ $(BUILD)/scene3d_app.o $(BUILD)/user_ulib.o $(BUILD)/user_umalloc.o
	@echo "Built $@ (3D Engine)"

$(BUILD)/terrain.elf: user/terrain.c $(BUILD)/user_ulib.o $(BUILD)/user_umalloc.o user/user.ld Makefile
	@mkdir -p $(BUILD)
	$(CC) -ffreestanding -nostdlib -fno-pic -fno-pie -mno-red-zone -std=gnu11 -O2 -w \
	      -msse2 -mfpmath=sse -Ikernel/include -c user/terrain.c -o $(BUILD)/terrain_app.o
	$(LD) -T user/user.ld -o $@ $(BUILD)/terrain_app.o $(BUILD)/user_ulib.o $(BUILD)/user_umalloc.o
	@echo "Built $@ (Terrain)"

$(BUILD)/asteroids.elf: user/asteroids.c $(BUILD)/user_ulib.o $(BUILD)/user_umalloc.o user/user.ld Makefile
	@mkdir -p $(BUILD)
	$(CC) -ffreestanding -nostdlib -fno-pic -fno-pie -mno-red-zone -std=gnu11 -O2 -w \
	      -msse2 -mfpmath=sse -Ikernel/include -c user/asteroids.c -o $(BUILD)/asteroids_app.o
	$(LD) -T user/user.ld -o $@ $(BUILD)/asteroids_app.o $(BUILD)/user_ulib.o $(BUILD)/user_umalloc.o
	@echo "Built $@ (Asteroids)"

$(BUILD)/lander.elf: user/lander.c $(BUILD)/user_ulib.o $(BUILD)/user_umalloc.o user/user.ld Makefile
	@mkdir -p $(BUILD)
	$(CC) -ffreestanding -nostdlib -fno-pic -fno-pie -mno-red-zone -std=gnu11 -O2 -w \
	      -msse2 -mfpmath=sse -Ikernel/include -c user/lander.c -o $(BUILD)/lander_app.o
	$(LD) -T user/user.ld -o $@ $(BUILD)/lander_app.o $(BUILD)/user_ulib.o $(BUILD)/user_umalloc.o
	@echo "Built $@ (Lunar Lander)"

$(BUILD)/missile.elf: user/missile.c $(BUILD)/user_ulib.o $(BUILD)/user_umalloc.o user/user.ld Makefile
	@mkdir -p $(BUILD)
	$(CC) -ffreestanding -nostdlib -fno-pic -fno-pie -mno-red-zone -std=gnu11 -O2 -w \
	      -msse2 -mfpmath=sse -Ikernel/include -c user/missile.c -o $(BUILD)/missile_app.o
	$(LD) -T user/user.ld -o $@ $(BUILD)/missile_app.o $(BUILD)/user_ulib.o $(BUILD)/user_umalloc.o
	@echo "Built $@ (Missile Command)"

$(BUILD)/calc.elf: user/calc.c user/calceval.h user/dmath.h $(BUILD)/user_ulib.o $(BUILD)/user_umalloc.o user/user.ld Makefile
	@mkdir -p $(BUILD)
	$(CC) -ffreestanding -nostdlib -fno-pic -fno-pie -mno-red-zone -std=gnu11 -O2 -fwrapv -Wall \
	      -Wno-misleading-indentation -Wno-stringop-overflow \
	      -msse2 -mfpmath=sse -Ikernel/include -c user/calc.c -o $(BUILD)/user_calc.o
	$(LD) -T user/user.ld -o $@ $(BUILD)/user_calc.o $(BUILD)/user_ulib.o $(BUILD)/user_umalloc.o
	@echo "Built $@ (scientific calculator)"

$(BUILD)/sheet.elf: user/sheet.c user/sheeteval.h user/dmath.h $(BUILD)/user_ulib.o $(BUILD)/user_umalloc.o user/user.ld Makefile
	@mkdir -p $(BUILD)
	$(CC) -ffreestanding -nostdlib -fno-pic -fno-pie -mno-red-zone -std=gnu11 -O2 -fwrapv -Wall \
	      -Wno-misleading-indentation -Wno-stringop-overflow -Wno-unused-function \
	      -msse2 -mfpmath=sse -Ikernel/include -c user/sheet.c -o $(BUILD)/user_sheet.o
	$(LD) -T user/user.ld -o $@ $(BUILD)/user_sheet.o $(BUILD)/user_ulib.o $(BUILD)/user_umalloc.o
	@echo "Built $@ (spreadsheet)"

$(BUILD)/plot.elf: user/plot.c user/ploteval.h user/dmath.h $(BUILD)/user_ulib.o $(BUILD)/user_umalloc.o user/user.ld Makefile
	@mkdir -p $(BUILD)
	$(CC) -ffreestanding -nostdlib -fno-pic -fno-pie -mno-red-zone -std=gnu11 -O2 -fwrapv -Wall \
	      -Wno-misleading-indentation -Wno-stringop-overflow -Wno-unused-function \
	      -msse2 -mfpmath=sse -Ikernel/include -c user/plot.c -o $(BUILD)/user_plot.o
	$(LD) -T user/user.ld -o $@ $(BUILD)/user_plot.o $(BUILD)/user_ulib.o $(BUILD)/user_umalloc.o
	@echo "Built $@ (graphing calculator)"

$(BUILD)/kernel/asm/user_blob.o: $(USER_ELFS)

$(BUILD)/ap_trampoline.bin: kernel/asm/ap_trampoline.asm
	@mkdir -p $(BUILD)
	$(AS) -f bin $< -o $@
$(BUILD)/kernel/asm/ap_blob.o: $(BUILD)/ap_trampoline.bin

KSYMSC  := $(BUILD)/ksyms_table.c
KSYMSO  := $(BUILD)/ksyms_table.o
# Two link passes: the first fixes the function addresses for the symbol table, which lands after .text
# and so moves none of them.
$(KERNEL64): $(OBJS) $(KERNEL_RS) linker.ld tools/gen_ksyms.sh
	@mkdir -p $(dir $@)
	@printf '#include "ksyms.h"\nconst struct ksym ksyms[]={{0,0}};\nconst int ksyms_count=0;\n' > $(KSYMSC)
	$(CC) $(filter-out -MMD -MP,$(CFLAGS)) -c $(KSYMSC) -o $(KSYMSO)
	$(LD) $(LDFLAGS) -o $(BUILD)/kernel_pass1.elf $(OBJS) $(KSYMSO) $(KERNEL_RS)
	@nm -n --demangle $(BUILD)/kernel_pass1.elf | sh tools/gen_ksyms.sh > $(KSYMSC)
	$(CC) $(filter-out -MMD -MP,$(CFLAGS)) -c $(KSYMSC) -o $(KSYMSO)
	$(LD) $(LDFLAGS) -o $@ $(OBJS) $(KSYMSO) $(KERNEL_RS)

$(KERNEL): $(KERNEL64)
	$(OBJCOPY) -I elf64-x86-64 -O elf32-i386 $< $@
	@echo "Built $@ (64-bit kernel in a multiboot-loadable 32-bit container)"

run: $(KERNEL) $(DISK) $(EXT2IMG)
	$(QEMU) $(QEMUFLAGS) $(ACCEL) -kernel $(KERNEL) $(DISKFLAGS) $(NICFLAGS) $(USBFLAGS) $(AUDIOFLAGS) -serial stdio

iso: $(KERNEL)
	@command -v xorriso >/dev/null || { echo "iso: needs xorriso — emerge dev-libs/libisoburn"; exit 1; }
	@mkdir -p $(BUILD)/isodir/boot/grub
	cp $(KERNEL) $(BUILD)/isodir/boot/kernel32.elf
	printf 'set timeout=0\nset default=0\nmenuentry "OS-DEV" {\n\tmultiboot2 /boot/kernel32.elf\n\tboot\n}\n' > $(BUILD)/isodir/boot/grub/grub.cfg
	grub-mkrescue -d /usr/lib/grub/i386-pc -o $(BUILD)/os.iso $(BUILD)/isodir
	@echo "Built $(BUILD)/os.iso — verify: qemu-system-x86_64 -cdrom $(BUILD)/os.iso -serial stdio"

efi: $(KERNEL)
	printf 'set timeout=0\nset default=0\ninsmod all_video\nmenuentry "OS-DEV" {\n\tmultiboot2 /boot/kernel32.elf\n\tboot\n}\n' > $(BUILD)/grub-efi.cfg
	grub-mkstandalone -O x86_64-efi -o $(BUILD)/BOOTX64.EFI \
	    --modules="multiboot2 normal all_video efi_gop efi_uga part_gpt fat" \
	    "boot/grub/grub.cfg=$(BUILD)/grub-efi.cfg" "boot/kernel32.elf=$(KERNEL)"
	@echo "Built $(BUILD)/BOOTX64.EFI — copy to <USB>/EFI/BOOT/BOOTX64.EFI on a FAT ESP"

iso-bringup: $(KERNEL)
	@command -v xorriso >/dev/null || { echo "iso-bringup: needs xorriso — emerge dev-libs/libisoburn"; exit 1; }
	@mkdir -p $(BUILD)/isodir-bringup/boot/grub
	cp $(KERNEL) $(BUILD)/isodir-bringup/boot/kernel32.elf
	printf 'set timeout=0\nset default=0\nmenuentry "OS-DEV (netcon bring-up)" {\n\tmultiboot2 /boot/kernel32.elf netcon nodisk watchdog\n\tboot\n}\n' > $(BUILD)/isodir-bringup/boot/grub/grub.cfg
	grub-mkrescue -d /usr/lib/grub/i386-pc -o $(BUILD)/os-bringup.iso $(BUILD)/isodir-bringup
	@echo "Built $(BUILD)/os-bringup.iso (cmdline: netcon) — dd to USB: dd if=$(BUILD)/os-bringup.iso of=/dev/sdX bs=4M"

efi-bringup: $(KERNEL)
	printf 'set timeout=0\nset default=0\ninsmod all_video\nmenuentry "OS-DEV (netcon bring-up)" {\n\tmultiboot2 /boot/kernel32.elf netcon nodisk watchdog\n\tboot\n}\n' > $(BUILD)/grub-efi-bringup.cfg
	grub-mkstandalone -O x86_64-efi -o $(BUILD)/BOOTX64-bringup.EFI \
	    --modules="multiboot2 normal all_video efi_gop efi_uga part_gpt fat" \
	    "boot/grub/grub.cfg=$(BUILD)/grub-efi-bringup.cfg" "boot/kernel32.elf=$(KERNEL)"
	@echo "Built $(BUILD)/BOOTX64-bringup.EFI (cmdline: netcon) — copy to <USB>/EFI/BOOT/BOOTX64.EFI on a FAT ESP"

run-rtl8139: $(KERNEL) $(DISK)
	$(QEMU) $(QEMUFLAGS) $(ACCEL) -kernel $(KERNEL) $(DISKFLAGS) $(RTLNICFLAGS) $(USBFLAGS) $(AUDIOFLAGS) -serial stdio

run-virtio-net: $(KERNEL) $(DISK)
	$(QEMU) $(QEMUFLAGS) $(ACCEL) -kernel $(KERNEL) $(DISKFLAGS) $(VIRTIONICFLAGS) $(USBFLAGS) $(AUDIOFLAGS) -serial stdio

rtl8139test: $(KERNEL) $(DISK)
	@tests/run-rtl8139-tests.sh

virtionettest: $(KERNEL) $(DISK)
	@tests/run-virtio-net-tests.sh

virtioblktest: $(KERNEL) $(DISK)
	@tests/run-virtio-blk-tests.sh

virtiorngtest: $(KERNEL) $(DISK)
	@tests/run-virtio-rng-tests.sh

virtioconsoletest: $(KERNEL) $(DISK)
	@tests/run-virtio-console-tests.sh

nvmetest: $(KERNEL) $(DISK)
	@tests/run-nvme-tests.sh

floppytest: $(KERNEL) $(DISK)
	@tests/run-floppy-tests.sh

parttest: $(KERNEL) $(DISK)
	@tests/run-partition-tests.sh

blockdevtest: $(KERNEL) $(DISK)
	@tests/run-blockdev-tests.sh

raidtest: $(KERNEL) $(DISK)
	@tests/run-raid-tests.sh

ahcitest: $(KERNEL) $(DISK)
	@tests/run-ahci-tests.sh

atapitest: $(KERNEL) $(DISK)
	@tests/run-atapi-tests.sh

atalba48test: $(KERNEL) $(DISK)
	@tests/run-ata-lba48-tests.sh

httpdtest: $(KERNEL) $(DISK)
	@tests/run-httpd-tests.sh

idedmatest: $(KERNEL) $(DISK)
	@tests/run-ide-dma-tests.sh

virtiogputest: $(KERNEL) $(DISK)
	@tests/run-virtio-gpu-tests.sh

svgatest: $(KERNEL) $(DISK)
	@tests/run-svga-tests.sh

usbstoragetest: $(KERNEL) $(DISK)
	@tests/run-usb-storage-tests.sh

usbkbdtest: $(KERNEL) $(DISK)
	@tests/run-usb-kbd-tests.sh

ehcitest: $(KERNEL) $(DISK)
	@tests/run-ehci-tests.sh

xhcitest: $(KERNEL) $(DISK)
	@tests/run-xhci-tests.sh

run-hda: $(KERNEL) $(DISK)
	$(QEMU) $(QEMUFLAGS) $(ACCEL) -kernel $(KERNEL) $(DISKFLAGS) $(NICFLAGS) $(USBFLAGS) $(HDAAUDIOFLAGS) -serial stdio

hdatest: $(KERNEL) $(DISK)
	@tests/run-hda-tests.sh

test: $(KERNEL) $(DISK)
	@echo "--- booting headless, capturing COM1 (5s) ---"
	@timeout 5 $(QEMU) $(QEMUFLAGS) -kernel $(KERNEL) $(DISKFLAGS) $(NICFLAGS) $(USBFLAGS) $(TESTAUDIOFLAGS) \
	    -display none -serial stdio ; \
	    echo "--- qemu exited ---"

jstest:
	@tests/run-js-tests.sh

imgtest:
	@tests/run-img-tests.sh

x509test:
	@tests/run-x509-tests.sh

tlsfuzztest: $(HOST_RS)
	@tests/run-tls-tests.sh

nettest: $(HOST_RS)
	@tests/run-net-tests.sh

tcpreliabletest: $(HOST_RS)
	@tests/run-tcp-reliable-test.sh

fstest:
	@tests/run-fs-tests.sh

nodetest: $(KERNEL) $(DISK) $(EXT2IMG)
	@sh tests/run-node-test.sh

selfhosttest: $(KERNEL) $(DISK) $(EXT2IMG)
	@sh tests/run-selfhost-test.sh

guestlogintest: $(EXT2IMG)
	@CLAUDE_CREDS="$(CLAUDE_CREDS)" tests/run-guest-login-test.sh

linuxabitest: $(KERNEL) $(DISK) $(EXT2IMG)
	@tests/run-linuxabi-tests.sh

ext2test:
	@tests/run-ext2-tests.sh

xattrtest:
	@tests/run-xattr-tests.sh

iso9660test:
	@tests/run-iso9660-tests.sh

kattest:
	@tests/run-crypto-tests.sh

bignumfuzztest:
	@tests/run-bignum-fuzz-tests.sh

barrettfuzztest:
	@tests/run-barrett-fuzz-tests.sh

stringtest:
	@tests/run-string-tests.sh

svgtest:
	@tests/run-svg-tests.sh

deflatetest:
	@tests/run-deflate-tests.sh

pngenctest:
	@tests/run-pngenc-tests.sh

ziptest:
	@tests/run-zip-tests.sh

tartest:
	@tests/run-tar-tests.sh

heaptest:
	@tests/run-heap-tests.sh

journaltest:
	@tests/run-journal-tests.sh

wavtest:
	@tests/run-wav-tests.sh

acpiamltest:
	@tests/run-acpiaml-tests.sh

webptest:
	@tests/run-webp-tests.sh

elftest:
	@tests/run-elf-tests.sh

httptest:
	@tests/run-http-tests.sh

kheaptest:
	@tests/run-kheap-tests.sh

jsonfuzztest:
	@tests/run-jsonfuzz-tests.sh

regexfuzztest:
	@tests/run-regexfuzz-tests.sh

jssrcfuzztest:
	@tests/run-jssrcfuzz-tests.sh

htmlentfuzztest:
	@tests/run-htmlentfuzz-tests.sh

htmlattrtest:
	@tests/run-htmlattr-tests.sh

urltest:
	@$(CARGO_BUILD) test -p web --test url

colortest:
	@tests/run-color-tests.sh

csstest:
	@tests/run-css-tests.sh

csseltest:
	@tests/run-cssel-tests.sh

readertest:
	@tests/run-reader-tests.sh

shgreptest:
	@tests/run-shgrep-tests.sh

shsedtest:
	@tests/run-shsed-tests.sh

shmathtest:
	@tests/run-shmath-tests.sh

shsplittest:
	@tests/run-shsplit-tests.sh

shbracetest:
	@tests/run-shbrace-tests.sh

shexpandtest:
	@tests/run-shexpand-tests.sh

shquotetest:
	@tests/run-shquote-tests.sh

shtesttest:
	@tests/run-shtest-tests.sh

lsfmttest:
	@tests/run-lsfmt-tests.sh

shsorttest:
	@tests/run-shsort-tests.sh

shtxttest:
	@tests/run-shtxt-tests.sh

wsframetest:
	@tests/run-wsframe-tests.sh

usbbottest:
	@tests/run-usbbot-tests.sh

layouttest:
	@tests/run-layout-tests.sh

layoutrendertest: $(KERNEL) $(DISK)
	@tests/run-layout-render-tests.sh

desktoptest: $(KERNEL) $(DISK)
	@tests/run-desktop-tests.sh

bcachetest:
	@tests/run-bcache-tests.sh

ext2racetest: $(KERNEL) $(DISK)
	@tests/run-ext2-race-test.sh

faultvaddrtest: $(KERNEL) $(DISK)
	@tests/run-fault-vaddr-test.sh

ipctest: $(KERNEL) $(DISK)
	@tests/run-ipc-tests.sh

wsclienttest:
	@tests/run-wsclient-tests.sh

sha1test:
	@tests/run-sha1-tests.sh

calctest:
	@tests/run-calc-tests.sh

sheettest:
	@tests/run-sheet-tests.sh

plottest:
	@tests/run-plot-tests.sh

jsoncoretest:
	@tests/run-json-tests.sh

difftest:
	@tests/run-diff-tests.sh

mdtest:
	@tests/run-md-tests.sh

editortest:
	@tests/run-editor-tests.sh

arctest:
	@tests/run-arc-tests.sh

hashtest:
	@tests/run-hash-tests.sh

normpathtest:
	@tests/run-normpath-tests.sh

lxargsplittest:
	@tests/run-lxargsplit-tests.sh

xkbtest:
	@tests/run-xkb-tests.sh

completetest:
	@tests/run-complete-tests.sh

boottest: $(KERNEL) $(DISK)
	@tests/run-boot-tests.sh

kstacktest: $(KERNEL) $(DISK)
	@tests/run-kstack-test.sh

ustacktest: $(KERNEL) $(DISK)
	@tests/run-ustack-test.sh

wxtest: $(KERNEL) $(DISK)
	@tests/run-wx-test.sh

smeptest: $(KERNEL) $(DISK)
	@tests/run-smep-test.sh

smpthreadtest: $(KERNEL) $(DISK)
	@tests/run-smpthread-test.sh

smpschedtest: $(KERNEL) $(DISK)
	@tests/run-smpsched-test.sh

journalguesttest: $(KERNEL) $(DISK)
	@tests/run-journal-guest-test.sh

fatjournaltest: $(KERNEL) $(DISK)
	@tests/run-fatjournal-test.sh

netcontest: $(KERNEL) $(DISK)
	@tests/run-netcon-test.sh

efitest: $(KERNEL) $(DISK)
	@tests/run-efi-netcon-test.sh

gdbstubtest: $(KERNEL)
	@tests/run-gdbstub-test.sh

gfxtest: $(KERNEL) $(DISK)
	@tests/run-gfx-tests.sh

browsertest: $(KERNEL) $(DISK)
	@tests/run-browser-tests.sh

firefoxtest: $(KERNEL) $(DISK) $(EXT2IMG)
	@tests/run-firefox-test.sh

firefoxpagetest: $(KERNEL) $(DISK) $(EXT2IMG)
	@tests/run-firefox-page-test.sh

lanreachabletest: $(KERNEL) $(DISK) $(EXT2IMG)
	@tests/run-lan-reachable-test.sh

claudebashtest: $(KERNEL) $(DISK) $(EXT2IMG)
	@tests/run-claude-bash-test.sh

firefoxonscreentest: $(KERNEL) $(DISK) $(EXT2IMG)
	@tests/run-firefox-onscreen-test.sh

waylandtest: $(KERNEL) $(DISK) $(EXT2IMG)
	@tests/run-wayland-tests.sh

claudetest: $(KERNEL) $(DISK) $(EXT2IMG)
	@tests/run-claude-test.sh

lxinettest: $(KERNEL) $(DISK) $(EXT2IMG)
	@tests/run-lxinet-tests.sh

# These drive the guest through the QEMU monitor with fixed sleeps, which fail when other guests run beside them (#18).
CHECKJOBS ?= 6
CHECK_SERIAL := gfxtest browsertest layoutrendertest desktoptest httpdtest usbkbdtest
check:
	@mkdir -p $(BUILD)
	@{ $(MAKE) --no-print-directory -j$(CHECKJOBS) -Otarget check-all 2>&1; echo $$? > $(BUILD)/check.rc; } | tee $(BUILD)/check.log
	@test "$$(cat $(BUILD)/check.rc)" = 0
	@{ $(MAKE) --no-print-directory $(CHECK_SERIAL) 2>&1; echo $$? > $(BUILD)/check.rc; } | tee -a $(BUILD)/check.log
	@test "$$(cat $(BUILD)/check.rc)" = 0
	@echo "ALL TESTS PASSED (parallel pool + $(CHECK_SERIAL) serially)"
	@n=$$(grep -c '^SKIP' $(BUILD)/check.log || true); if [ "$$n" -gt 0 ]; then \
	    echo "BUT $$n suite(s) SKIPPED -- these were NOT tested on this host:"; \
	    grep '^SKIP' $(BUILD)/check.log | sed 's/^/    /'; fi

stackusagetest:
	@tools/check-stack-usage.py

.PHONY: cookietest imgsrctest fkeytest udpporttest firefoxconsistencytest
cookietest:
	@tests/run-cookie-tests.sh

imgsrctest:
	@tests/run-imgsrc-tests.sh

fkeytest:
	@tests/run-fkey-test.sh

udpporttest:
	@tests/run-udp-port-test.sh

firefoxconsistencytest:
	@tests/run-firefox-consistency-test.sh

HOST_SUITES := stackusagetest xkbtest jstest imgtest x509test tlsfuzztest nettest tcpreliabletest fstest ext2test \
	xattrtest iso9660test kattest bignumfuzztest barrettfuzztest stringtest svgtest deflatetest pngenctest ziptest \
	tartest heaptest journaltest wavtest acpiamltest webptest elftest httptest kheaptest jsonfuzztest regexfuzztest \
	jssrcfuzztest htmlentfuzztest htmlattrtest urltest colortest csstest csseltest readertest shgreptest shsedtest \
	shmathtest shsplittest shbracetest shexpandtest shquotetest shtesttest lsfmttest shsorttest shtxttest wsframetest \
	wsclienttest usbbottest layouttest sha1test calctest sheettest plottest jsoncoretest difftest mdtest editortest \
	arctest hashtest normpathtest completetest lxargsplittest bcachetest \
	cookietest imgsrctest
GUEST_SUITES := guestlogintest waylandtest lxinettest boottest kstacktest ustacktest wxtest smeptest smpthreadtest smpschedtest \
	journalguesttest fatjournaltest netcontest gdbstubtest rtl8139test virtionettest virtioblktest virtiorngtest \
	virtioconsoletest nvmetest floppytest parttest blockdevtest raidtest ahcitest atapitest atalba48test idedmatest \
	virtiogputest svgatest usbstoragetest ehcitest xhcitest hdatest ipctest faultvaddrtest ext2racetest linuxabitest

.PHONY: check-host
check-host: $(HOST_SUITES)
	@echo "ALL HOST SUITES PASSED ($(words $^))"

check-all: $(HOST_SUITES) $(GUEST_SUITES)
	@echo "ALL TESTS PASSED ($(words $^) suites in the parallel pool: $^)"

clean:
	rm -rf $(BUILD)

# The staged guest root has directories named *.d, so only regular files outside it are dependency lists.
-include $(shell find $(BUILD) -path '$(BUILD)/lxroot' -prune -o -type f -name '*.d' -print 2>/dev/null)
