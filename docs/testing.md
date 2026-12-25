# Testing

`./check.sh` is the check before every push: Rust formatting, lints and tests, then `make check`. With `--no-guest` it
leaves out the suites that boot the kernel.

`make check` runs every suite except those listed under "Run on request". A suite whose host tool is missing
prints `SKIP`, and the run repeats every skip at the end: a skipped suite was not tested.

| Group | What it proves |
|---|---|
| Host suites | One kernel or shell source file, built for the host with ASan and UBSan, against fixed cases and a seeded fuzz loop. Parsers, crypto, codecs, filesystems and shell helpers |
| Boot suites | The real kernel in QEMU: start-up markers, guard pages, no-execute, scheduling on four CPUs, crash recovery |
| Device suites | One QEMU device each: the driver starts, data goes out and comes back |
| Screen suites | The desktop, browser and page layout, checked from screenshots |
| `featuretest` | A program that tries the kernel's features from ring 3. `run featuretest` in the shell shows each result |
| Linux suites | Linux programs built on the host and run in the guest; each prints its own result |

CI runs `./check.sh --no-guest` and a few boot suites. The rest run before a merge.

## Run on request

These take long or need more than the repository:

- `make selfhosttest`: the system builds its own kernel and boots it.
- `make nodetest`: Node.js with files, sockets and timers.
- `make firefoxtest`, `make firefoxpagetest`: Firefox starts and shows a page.
- `make claudetest`, `make claudebashtest`: Claude Code answers and runs a command. Needs a login on the host.
- `make lanreachabletest`, `make udpporttest`, `make fkeytest`, `make firefoxconsistencytest`: need a Proxmox host in
  `PVE_HOST`.

## Comparing Rust with the C it replaces

A program in `tests/record/` runs the C on fixed and seeded random inputs and writes what it does to
`tests/recorded/`. The Rust test makes the same inputs and compares.

- `tests/record.sh url` makes the recording again. It takes the C from the tag `last-c`, so it still works after the
  C is deleted. It runs with ASan and UBSan.
- A line holds a name and bytes, or the running hash of a batch of random cases. When a batch differs, record its
  cases one by one to find the input.
- A recording changes only when the behaviour is meant to change. `// fixed: task.c s/old/new/` in the recorder then
  makes the same change to the C.
- `// newer: 1908ac75 wayland.c` takes a file from a later commit, for C that still changed after `last-c`.

## Playing the programs

`make programtest` runs every program in `tests/programs.txt` on the host. `crates/playback` loads the ELF file, answers
its system calls, and gives it seeded keys, mouse moves, lines and files by a clock that only moves when the program
sleeps. With `typed=TEXT` at the end of a program's line, one more session types exactly that. It notes the screen at every sleep, and the hash of a whole session must match `tests/recorded/programs.txt`.

- `playback compare tests/programs.txt OLD NEW [NAME...]` plays two builds of the same programs and writes the first
  screen that differs to a file for each.
- `playback record tests/programs.txt DIRECTORY tests/recorded/programs.txt` records again.
- The kernel's part of a system call is not tested here. The boot suites do that.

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
