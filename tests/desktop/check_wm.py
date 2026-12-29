#!/usr/bin/env python3
"""check_wm.py — assert desktop window-manager behaviour from framebuffer dumps.

Takes four captures, in order:
    a_ws1        workspace 1 with its windows
    b_ws2        after Ctrl+Alt+Right  (workspace 2, empty)
    c_ws1_again  after Ctrl+Alt+Left   (back on workspace 1)
    d_closed     after Alt+F4          (focused window closed)

The assertions are relative, so windows and wallpaper can change without touching this file. Open windows are counted by the
marks that the dock has under the icons of running programs.
"""
import sys

BAR_HEIGHT = 36
MARKS_ABOVE_BOTTOM = range(10, 20)
MARK_COLORS = b'\xb6\x9c\xff', b'\x9b\x98\xa8'


def read_ppm(path):
    with open(path, "rb") as f:
        data = f.read()
    if not data.startswith(b"P6"):
        raise SystemExit("FAIL: %s is not a binary PPM (P6)" % path)
    fields, i = [], 2
    while len(fields) < 3:
        while i < len(data) and data[i:i + 1].isspace():
            i += 1
        if data[i:i + 1] == b"#":
            while i < len(data) and data[i] != 0x0A:
                i += 1
            continue
        j = i
        while j < len(data) and not data[j:j + 1].isspace():
            j += 1
        fields.append(int(data[i:j]))
        i = j
    w, h, maxv = fields
    if maxv != 255:
        raise SystemExit("FAIL: unsupported PPM maxval %d" % maxv)
    return w, h, data[i + 1:]


def diff_pct(a, b, windows_only=False):
    """% of pixels that differ. The clock in the bar changes by itself, so windows_only leaves the bar out."""
    (wa, ha, pa), (wb, hb, pb) = a, b
    if (wa, ha) != (wb, hb):
        return 100.0
    rows = range(BAR_HEIGHT if windows_only else 0, ha)
    d = 0
    for y in rows:
        row = y * wa * 3
        for x in range(0, wa * 3, 3):
            if pa[row + x:row + x + 3] != pb[row + x:row + x + 3]:
                d += 1
    return 100.0 * d / float(wa * len(rows))


def marks(img):
    w, h, px = img
    count = 0
    for y in (h - above for above in MARKS_ABOVE_BOTTOM):
        row = px[y * w * 3:(y + 1) * w * 3]
        count += sum(row[x:x + 3] in MARK_COLORS for x in range(0, len(row), 3))
    return count


def main():
    if len(sys.argv) != 5:
        raise SystemExit("usage: check_wm.py a_ws1 b_ws2 c_ws1_again d_closed")
    a, b, c, d = (read_ppm(p) for p in sys.argv[1:5])

    fails, checks = [], 0

    def ck(cond, msg):
        nonlocal checks
        checks += 1
        if cond:
            print("  ok: %s" % msg)
        else:
            print("  FAIL: %s" % msg)
            fails.append(msg)

    sw = diff_pct(a, b)
    ck(sw > 5.0,
       "Ctrl+Alt+Right switches to another workspace (%.1f%% of the screen changed)" % sw)

    # The caret of the terminal blinks, so an exact comparison fails.
    back = diff_pct(a, c, windows_only=True)
    ck(back < 0.1,
       "Ctrl+Alt+Left restores workspace 1's windows (%.3f%% of the window area differs, <0.1%% required)" % back)

    marks_a, marks_b, marks_c, marks_d = map(marks, (a, b, c, d))
    ck(marks_b < marks_a,
       "the other workspace has fewer running programs in the dock (%d vs %d marked pixels)" % (marks_b, marks_a))
    ck(marks_d < marks_c,
       "Alt+F4 closed the focused window (%d -> %d marked pixels)" % (marks_c, marks_d))

    print("%d checks, %d failures" % (checks, len(fails)))
    return 1 if fails else 0


if __name__ == "__main__":
    sys.exit(main())
