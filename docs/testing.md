# Testing

`./check.sh` is the check before every push: Rust formatting, lints and tests, then `make check`. With `--no-guest` it
leaves out the suites that boot the kernel.

`make check` runs every suite except those listed under "Run on request". A suite whose host tool is missing
prints `SKIP`, and the run repeats every skip at the end: a skipped suite was not tested.

| Group | What it proves |
|---|---|
| Host suites | Programs played on the host (see below), ext2 images checked with `e2fsck`, and the keyboard layout with `libxkbcommon` |
| Boot suites | The real kernel in QEMU: start-up markers, guard pages, no-execute, scheduling on four CPUs, crash recovery |
| Device suites | One QEMU device each: the driver starts, data goes out and comes back |
| Screen suites | The desktop, browser and page layout, checked from screenshots |
| `featuretest` | A program that tries the kernel's features from ring 3. `run featuretest` in the shell shows each result |
| Linux suites | Linux programs built on the host and run in the guest. `lxprobes NAME` holds the probes and runs on Linux, too |

CI runs `./check.sh --no-guest` and a few boot suites. The rest run before a merge.

## Run on request

These take long or need more than the repository:

- `make selfhosttest`: the system compiles its own kernel, and that kernel passes the feature tests. Needs KVM and 8 GB of
  memory.
- `make nodetest`: Node.js with files, sockets and timers.
- `make firefoxtest`, `make firefoxpagetest`: Firefox starts and shows a page. The second takes half a minute with KVM.
- `make claudetest`, `make claudebashtest`: Claude Code answers and runs a command. Needs a login on the host.
- `make lanreachabletest`, `make udpporttest`, `make fkeytest`, `make firefoxconsistencytest`: need a Proxmox host in
  `PVE_HOST`.

## Measuring

`tests/measure.py --runs 3 --linux build/ext2.img old=DIRECTORY new=DIRECTORY` boots two builds in turns and prints a
table of their sizes, boot time, memory, and how long system calls, pipes, files, Node.js and Firefox take.

## Recordings

The system was written in C first. `tests/recorded/` holds what the C did on fixed and seeded random inputs, and the
Rust tests make the same inputs and compare. The last C version has the tag `last-c`. The programs that made the
recordings are in the history of `tests/record/`.

- A line holds a name and bytes, or the running hash of a batch of random cases.
- A recording changes only when the behaviour is meant to change. The test prints the new bytes.

## Playing the programs

`make programtest` runs every program in `tests/programs.txt` on the host. `crates/playback` loads the ELF file, answers
its system calls, and gives it seeded keys, mouse moves, lines and files by a clock that only moves when the program
sleeps. With `typed=TEXT` at the end of a program's line, one more session types exactly that. It notes the screen at
every sleep, and the hash of a whole session must match `tests/recorded/programs.txt`.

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
  `tools/osdrive.py --out /tmp -c 'key f9; settle; key ret; settle; shot browser.png'`
  `settle` waits until the screen has changed and keeps still, and `wait-text` waits for a line of the log.
- With `gdbstub` on the kernel command line, GDB attaches over the serial port. `build/kernel.elf` has the symbols.
- Words on the kernel command line that print more: `lxnettrace` (calls on sockets), `unixverbose` (local sockets),
  `polltrace` (waits of more than 3 s), `lxhist` (how often each Linux call was made), `lxstall` (programs that made
  no call for 45 s, and where they wait). `env=NAME=VALUE` sets a variable for every Linux program, such as
  `env=EGL_LOG_LEVEL=debug`, and `run=/bin/sh,/start.sh` starts a program from the Linux disk with arguments.
- `nodma` reads IDE disks without DMA. `nvexec` starts an NVIDIA card.
- `tools/pve-run.sh` runs the current build in a Proxmox VM with KVM. The host comes from `PVE_HOST`.
