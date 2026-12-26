#!/usr/bin/env python3
"""osdrive.py -- drive OS-DEV headlessly under QEMU and capture the framebuffer.

QEMU emulates the VGA framebuffer even with -display none, and its monitor can
dump it (`screendump`) and inject input (keyboard over HMP, mouse over QMP).
This wraps all of that so you can script the desktop and screenshot it without a
display -- the workflow used to verify the M558-M561 desktop changes
(F1 help overlay, date clock, double-click maximize) entirely headlessly.

Usage:
    tools/osdrive.py [options] < script        # commands on stdin, one per line
    tools/osdrive.py [options] -c 'key f9; key ret; sleep 2; shot browser.png'
    echo 'shot desktop.png' | tools/osdrive.py  # just boot to desktop + screenshot

Options:
    --kernel PATH   multiboot kernel (default build/kernel32.elf)
    --disk PATH     FAT32 image    (default build/fat.img)
    --out DIR       where shots land (default .)
    --boot-timeout  seconds to wait for the desktop hand-off (default 25)
    --no-wait       don't wait for the desktop before running commands

Commands (one per line, or ';'-separated with -c):
    key NAME             HMP sendkey (f1 f9 ret esc up down left right a b ...)
    type TEXT            send each character of TEXT as a keystroke
    click X Y            left-click at screen pixel (X,Y)
    dblclick X Y         double-click at (X,Y)
    drag X0 Y0 X1 Y1     press at (X0,Y0), move to (X1,Y1), release
    press X Y            press the left button at (X,Y) and HOLD it
    release [X Y]        release the left button (optionally moving there first)
                         press/move/shot/release captures drag-time UI (snap preview)
    move X Y             move the pointer to (X,Y) without clicking
    wheel X Y N          scroll the wheel at (X,Y): N>0 up, N<0 down
    mclick X Y           middle-click at (X,Y) (clipboard paste)
    rclick X Y           right-click at (X,Y) (copy browser link URL)
    sleep SECS           wait (float ok)
    shot FILE            screendump -> FILE (.png via PIL if available, else .ppm)
    wait-text STR        wait (up to boot-timeout) for STR to appear on COM1
    settle               wait until the screen differs from the last settle and keeps still

The desktop's WM keys: f1 help, f2 switch, f3 min, f4 max, f5/f6 snap, f8 close,
f9 Apps menu, f12 screenshot-to-disk.
"""
import argparse, json, os, socket, subprocess, sys, tempfile, time, shutil

SCREEN_W, SCREEN_H = 1280, 960
HELD = 0.12  # programs look at the buttons every 25 ms or so

_UNSHIFTED = {" ": "spc", ".": "dot", "/": "slash", "-": "minus", "=": "equal",
              ";": "semicolon", "'": "apostrophe", ",": "comma", "`": "grave_accent",
              "[": "bracket_left", "]": "bracket_right", "\\": "backslash", "\t": "tab"}
_SHIFTED = {":": "semicolon", "?": "slash", "_": "minus", "+": "equal", "\"": "apostrophe",
            "(": "9", ")": "0", "!": "1", "@": "2", "#": "3", "$": "4", "%": "5",
            "^": "6", "&": "7", "*": "8", "<": "comma", ">": "dot", "~": "grave_accent",
            "{": "bracket_left", "}": "bracket_right", "|": "backslash"}
def char_keyname(ch):
    if ch.islower() or ch.isdigit():       return ch
    if ch.isupper():                        return "shift-" + ch.lower()
    if ch in _UNSHIFTED:                    return _UNSHIFTED[ch]
    if ch in _SHIFTED:                      return "shift-" + _SHIFTED[ch]
    return None

class Mon:
    """A QEMU HMP monitor over a unix socket (text commands)."""
    def __init__(self, path):
        self.s = socket.socket(socket.AF_UNIX); self.s.connect(path)
        self.s.settimeout(5)
        try: self.s.recv(4096)
        except OSError: pass
    def cmd(self, line):
        self.s.sendall((line + "\n").encode())
        time.sleep(0.05)
        try: self.s.recv(65536)
        except OSError: pass

class Qmp:
    """A QEMU QMP monitor over a unix socket (JSON; used for absolute mouse)."""
    def __init__(self, path):
        self.s = socket.socket(socket.AF_UNIX); self.s.connect(path)
        self.f = self.s.makefile("rw")
        self.f.readline()
        self._cmd({"execute": "qmp_capabilities"})
    def _cmd(self, o):
        self.f.write(json.dumps(o) + "\n"); self.f.flush(); self.f.readline()
    def _ev(self, events):
        self._cmd({"execute": "input-send-event", "arguments": {"events": events}})
    def _abs(self, x, y):
        return [{"type": "abs", "data": {"axis": "x", "value": x * 32767 // SCREEN_W}},
                {"type": "abs", "data": {"axis": "y", "value": y * 32767 // SCREEN_H}}]
    def move(self, x, y):
        self._ev(self._abs(x, y)); time.sleep(0.06)
    def click(self, x, y, n=1):
        self._ev(self._abs(x, y)); time.sleep(0.06)
        for _ in range(n):
            self._ev([{"type": "btn", "data": {"down": True, "button": "left"}}]); time.sleep(HELD)
            self._ev([{"type": "btn", "data": {"down": False, "button": "left"}}])
            time.sleep(0.05)
    def drag(self, x0, y0, x1, y1):
        self.move(x0, y0); time.sleep(0.08)
        self._ev([{"type": "btn", "data": {"down": True, "button": "left"}}]); time.sleep(0.08)
        for k in range(1, 11):
            self._ev(self._abs(x0 + (x1 - x0) * k // 10, y0 + (y1 - y0) * k // 10)); time.sleep(0.04)
        self._ev([{"type": "btn", "data": {"down": False, "button": "left"}}])
    def press(self, x, y):
        self.move(x, y); time.sleep(0.08)
        self._ev([{"type": "btn", "data": {"down": True, "button": "left"}}]); time.sleep(0.08)
    def release(self, x=None, y=None):
        if x is not None and y is not None:
            self.move(x, y); time.sleep(0.08)
        self._ev([{"type": "btn", "data": {"down": False, "button": "left"}}]); time.sleep(0.08)

    def mclick(self, x, y):
        self._ev(self._abs(x, y)); time.sleep(0.06)
        self._ev([{"type": "btn", "data": {"down": True, "button": "middle"}}]); time.sleep(HELD)
        self._ev([{"type": "btn", "data": {"down": False, "button": "middle"}}])
        time.sleep(0.05)
    def rclick(self, x, y):
        self._ev(self._abs(x, y)); time.sleep(0.06)
        self._ev([{"type": "btn", "data": {"down": True, "button": "right"}}]); time.sleep(HELD)
        self._ev([{"type": "btn", "data": {"down": False, "button": "right"}}])
        time.sleep(0.05)
    def wheel(self, x, y, n):
        self._ev(self._abs(x, y)); time.sleep(0.06)
        btn = "wheel-up" if n > 0 else "wheel-down"
        for _ in range(abs(n)):
            self._ev([{"type": "btn", "data": {"down": True, "button": btn}}])
            self._ev([{"type": "btn", "data": {"down": False, "button": btn}}])
            time.sleep(0.05)

def look(mon, ppm_path):
    """The screen as rows, read once the file of the dump is whole."""
    if os.path.exists(ppm_path):
        os.remove(ppm_path)
    mon.cmd("screendump " + ppm_path)
    size = None
    while size is None or not os.path.exists(ppm_path) or os.path.getsize(ppm_path) < size:
        time.sleep(0.05)
        if os.path.exists(ppm_path):
            with open(ppm_path, "rb") as file:
                head = file.readline() + file.readline()
            fields = head.split()
            size = int(fields[1]) * int(fields[2]) * 3 if len(fields) == 3 else None
    row = int(fields[1]) * 3
    data = open(ppm_path, "rb").read()[-size:]
    return [data[at:at + row] for at in range(0, size, row)]

def changed_rows(before, after):
    if before is None or len(before) != len(after):
        return len(after)
    return sum(a != b for a, b in zip(before, after))

def settle(mon, ppm_path, last, timeout):
    """A caret and a clock change a few rows all the time, which does not count."""
    RESTLESS = 40
    before, end = look(mon, ppm_path), time.time() + timeout
    while time.time() < end:
        time.sleep(0.3)
        now = look(mon, ppm_path)
        if changed_rows(last, now) > RESTLESS and changed_rows(before, now) <= RESTLESS:
            return now
        before = now
    return None

def save_shot(mon, ppm_path, out_path):
    look(mon, ppm_path)
    if out_path.endswith(".png"):
        try:
            from PIL import Image
            Image.open(ppm_path).save(out_path); return out_path
        except Exception:
            out_path = out_path[:-4] + ".ppm"
    shutil.copyfile(ppm_path, out_path); return out_path

def main():
    ap = argparse.ArgumentParser(add_help=False)
    ap.add_argument("--kernel", default="build/kernel32.elf")
    ap.add_argument("--disk",   default="build/fat.img")
    ap.add_argument("--disk2",  default=None, help="attach a 2nd drive (virtio-blk) — auto-mounted as /disk2")
    ap.add_argument("--disk3",  default=None, help="attach a 3rd drive (virtio-blk) — e.g. for a RAID mirror with --disk2")
    ap.add_argument("--cdrom", default=None, help="attach an ISO image as an ATAPI CD-ROM (-cdrom)")
    ap.add_argument("--hostfwd", default=None, help="QEMU user-net hostfwd spec, e.g. tcp::18080-:80 (inbound to the guest)")
    ap.add_argument("--append", default="", help="words for the kernel command line")
    ap.add_argument("--cpu", default=None, help="QEMU -cpu model, e.g. max (to expose SMEP/UMIP etc.)")
    ap.add_argument("--out",    default=".")
    ap.add_argument("--boot-timeout", type=float, default=25)
    ap.add_argument("--no-wait", action="store_true")
    ap.add_argument("-c", "--commands", default=None)
    ap.add_argument("-h", "--help", action="store_true")
    args = ap.parse_args()
    if args.help:
        print(__doc__); return 0

    qemu = shutil.which(os.environ.get("QEMU", "qemu-system-x86_64"))
    if not qemu:
        print("osdrive: qemu-system-x86_64 not found", file=sys.stderr); return 2

    script = args.commands.replace(";", "\n") if args.commands else sys.stdin.read()
    cmds = [ln.strip() for ln in script.splitlines() if ln.strip() and not ln.strip().startswith("#")]

    tmp = tempfile.mkdtemp(prefix="osdrive.")
    mon_sock, qmp_sock, slog, ppm = (os.path.join(tmp, n) for n in
                                     ("mon.sock", "qmp.sock", "serial.log", "shot.ppm"))
    netdev = "user,id=net0" + (",hostfwd=" + args.hostfwd if args.hostfwd else "")
    qcmd = [qemu, "-accel", "kvm", "-accel", "tcg", "-snapshot", "-no-reboot", "-no-shutdown", "-m", "256M", "-smp", "4", "-kernel", args.kernel,
        "-append", "fbres=%dx%d %s" % (SCREEN_W, SCREEN_H, args.append),
        ] + (["-cpu", args.cpu] if args.cpu else []) + [
        "-drive", "file=%s,format=raw,if=ide" % args.disk,
        "-netdev", netdev, "-device", "e1000,netdev=net0",
        "-device", "piix3-usb-uhci,id=uhci", "-device", "usb-tablet,bus=uhci.0",
        "-device", "AC97,audiodev=snd0", "-audiodev", "none,id=snd0",
        "-display", "none", "-serial", "file:" + slog,
        "-monitor", "unix:%s,server,nowait" % mon_sock,
        "-qmp", "unix:%s,server,nowait" % qmp_sock]
    if args.cdrom:
        qcmd += ["-cdrom", args.cdrom]
    if args.disk2:
        qcmd += ["-drive", "file=%s,format=raw,if=none,id=d2,cache=writethrough" % args.disk2,
                 "-device", "virtio-blk-pci,drive=d2"]
    if args.disk3:
        qcmd += ["-drive", "file=%s,format=raw,if=none,id=d3,cache=writethrough" % args.disk3,
                 "-device", "nvme,drive=d3,serial=osdev-d3"]
    qp = subprocess.Popen(qcmd, stdout=subprocess.DEVNULL, stderr=subprocess.DEVNULL)
    rc, last = 0, None
    try:
        deadline = time.time() + 10
        while (not os.path.exists(mon_sock) or not os.path.exists(qmp_sock)) and time.time() < deadline:
            time.sleep(0.1)
        mon, qmp = Mon(mon_sock), Qmp(qmp_sock)

        def wait_for(text, timeout):
            end = time.time() + timeout
            while time.time() < end:
                try:
                    if text in open(slog, "rb").read().decode("latin1"): return True
                except OSError: pass
                if qp.poll() is not None: return False
                time.sleep(0.3)
            return False

        if not args.no_wait:
            if not wait_for("launching the desktop", args.boot_timeout):
                print("osdrive: never reached the desktop", file=sys.stderr); rc = 1
            time.sleep(2)

        for c in cmds:
            t = c.split()
            op = t[0]
            if   op == "key":      mon.cmd("sendkey " + t[1])
            elif op == "type":
                for ch in c[len("type"):].strip():
                    k = char_keyname(ch)
                    if k: mon.cmd("sendkey " + k)
            elif op == "click":    qmp.click(int(t[1]), int(t[2]))
            elif op == "dblclick": qmp.click(int(t[1]), int(t[2]), 2)
            elif op == "move":     qmp.move(int(t[1]), int(t[2]))
            elif op == "drag":     qmp.drag(int(t[1]), int(t[2]), int(t[3]), int(t[4]))
            elif op == "press":    qmp.press(int(t[1]), int(t[2]))
            elif op == "release":
                if len(t) >= 3: qmp.release(int(t[1]), int(t[2]))
                else:           qmp.release()
            elif op == "wheel":    qmp.wheel(int(t[1]), int(t[2]), int(t[3]))
            elif op == "mclick":   qmp.mclick(int(t[1]), int(t[2]))
            elif op == "rclick":   qmp.rclick(int(t[1]), int(t[2]))
            elif op == "sleep":    time.sleep(float(t[1]))
            elif op == "wait-text":
                ok = wait_for(c[len("wait-text"):].strip(), args.boot_timeout)
                print("  wait-text:", "found" if ok else "TIMEOUT")
                rc = rc or int(not ok)
            elif op == "settle":
                now = settle(mon, ppm, last, args.boot_timeout)
                print("  settle:", "still" if now else "TIMEOUT")
                rc, last = rc or int(now is None), now or last
            elif op == "shot":
                out = save_shot(mon, ppm, os.path.join(args.out, t[1]))
                print("  shot ->", out)
            else:
                print("osdrive: unknown command:", c, file=sys.stderr); rc = 1
    finally:
        qp.kill(); qp.wait()
        try: shutil.copyfile(slog, os.path.join(args.out, "serial.log"))
        except OSError: pass
        shutil.rmtree(tmp, ignore_errors=True)
    return rc

if __name__ == "__main__":
    sys.exit(main())
