# Testing

`make check` runs everything except the suites listed under "Run on request". A suite whose host tool is missing
prints `SKIP`, and the run repeats every skip at the end: a skipped suite was not tested.

| Group | What it proves |
|---|---|
| Host suites | One kernel or shell source file, built for the host with ASan and UBSan, against fixed cases and a seeded fuzz loop. Parsers, crypto, codecs, filesystems and shell helpers |
| Boot suites | The real kernel in QEMU: start-up markers, guard pages, no-execute, scheduling on four CPUs, crash recovery |
| Device suites | One QEMU device each: the driver starts, data goes out and comes back |
| Screen suites | The desktop, browser and page layout, checked from screenshots |
| Linux suites | Linux programs built on the host and run in the guest; each prints its own result |

CI runs the host suites. The others need QEMU and are run before a merge.

## Run on request

These take long or need more than the repository:

- `make selfhosttest`: the system builds its own kernel and boots it.
- `make nodetest`: Node.js with files, sockets and timers.
- `make firefoxtest`, `make firefoxpagetest`: Firefox starts and shows a page.
- `make claudetest`, `make claudebashtest`: Claude Code answers and runs a command. Needs a login on the host.
- `make lanreachabletest`: a connection from another machine.

## Writing a suite

- Prove that it can fail: break the code it guards and see it go red.
- Wait for something the guest reports, not for a number of seconds.
- A test that sends input first checks that the target is on the screen.
- Read only a log this run wrote.

## Debugging a guest

- `make test` boots without a window and prints the serial log.
- `tools/osdrive.py` sends keys and mouse input to a guest and takes screenshots:
  `tools/osdrive.py --out /tmp -c 'key f9; key ret; sleep 2; shot browser.png'`
- With `gdbstub` on the kernel command line, GDB attaches over the serial port. `build/kernel.elf` has the symbols.
- `tools/pve-run.sh` runs the current build in a Proxmox VM with KVM. The host comes from `PVE_HOST`.
