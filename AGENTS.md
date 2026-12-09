# AGENTS.md

**Reread this file often and never drop a rule from it.** This repository is public: write everything (code,
comments, docs, commits, issues, PRs) as neutral project text for any reader. No personal names, private hosts or
IPs (log excerpts use 192.0.2.x; QEMU's 10.0.2.x is fine), tokens, local setup details, or "you" addressed to a
maintainer. Machine settings for the test tools come from environment variables (`PVE_HOST`, `PVE_NODE`, ...).

OS-DEV is a hobby x86-64 operating system. See [README.md](README.md), [tests/README.md](tests/README.md), the
changelog [WHATS-NEXT.md](WHATS-NEXT.md) (newest first) and the per-milestone docs in [docs/](docs/).

## Check before every push

`make check` must pass with no suite excused except for a missing host tool. CI runs the host tests on every PR;
VM-boot and bare-metal results are separate evidence and are reported as such.

## Rules

- Every milestone gets a changelog entry at the top of `WHATS-NEXT.md` and, when it teaches something, a numbered
  doc in `docs/` indexed from the README table.
- A suite that is red has a real cause: find it, never excuse or skip it.
- Say which evidence a claim rests on: host suite, QEMU boot, or bare metal.
- Third-party code (DOOM, Quake, ports) keeps its license and notices.

## Code

- Every function does what it says or fails with a clear error. No fake success, no silent fallback.
- Short functions and files, clear names, comments only where useful. No dead code. No TODOs: open an issue.
- Every fixed bug gets a regression test.

## GitHub workflow

- An issue for every task and bug. One branch per topic, one PR per branch with `Fixes #N`.
- Label every issue and PR (type, area, priority p0-p2) and put it in a milestone.
- Conventional Commits for commits and PR titles. PR body: What, Tested, checklist.
- Merge your own PR once CI passes and the diff review is clean.
- Docs change in the same commit as the code. Few, short markdown files; notes and logs go in the PR or issue.
- Author `milescoviello`. No emojis.
