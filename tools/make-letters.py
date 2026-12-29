#!/usr/bin/env python3
"""Makes crates/font/letters/ from fonts: the smooth letters of the desktop and of terminals. Needs Pillow.

make-letters.py ROBOTO_DIRECTORY JETBRAINS_MONO_DIRECTORY
"""
import sys
from pathlib import Path

from PIL import ImageFont

FIRST, LAST = 0x20, 0x7E
CELL = (8, 16)


def letters(path, size):
    font = ImageFont.truetype(str(path), size, layout_engine=ImageFont.Layout.BASIC)
    ascent, descent = font.getmetrics()
    data = bytearray([ascent + descent])
    for code in range(FIRST, LAST + 1):
        left, top, right, bottom = font.getbbox(chr(code))
        mask = font.getmask(chr(code), mode='L')
        width, height = mask.size
        assert (width, height) == (right - left, bottom - top) or width * height == 0
        data += bytes([round(font.getlength(chr(code))), left & 0xFF, top, width, height]) + bytes(mask)
    return bytes(data)


SIGNS = {0xA4: '\u25cf', 0xA5: '\u25cb', 0xA6: '\u00b7', 0xAA: '\u25b6', 0xAB: '\u25c0', 0xAC: '\u25b2', 0xAD: '\u25bc', 0xAE: '\u25c6',
         0xAF: '\u2713', 0xB0: '\u00d7', 0xB3: '\u2192', 0xB4: '\u2190', 0xB5: '\u2191', 0xB6: '\u2193', 0xB7: '\u2026', 0xB8: '\u00b0',
         0xB9: '\u25cf', 0xCF: '\u276f', 0xD0: '\u276e'}


def cells(path, size, down, characters):
    font = ImageFont.truetype(str(path), size, layout_engine=ImageFont.Layout.BASIC)
    data = bytearray()
    for character in characters:
        cell = bytearray(CELL[0] * CELL[1])
        left, top, _, _ = font.getbbox(character)
        mask = font.getmask(character, mode='L')
        width, height = mask.size
        for y in range(height):
            for x in range(width):
                column, row = left + x, top + y + down
                if 0 <= column < CELL[0] and 0 <= row < CELL[1]:
                    cell[row * CELL[0] + column] = mask[y * width + x]
        data += cell
    return bytes(data)


roboto, mono = (Path(name) for name in sys.argv[1:])
out = Path(__file__).resolve().parent.parent / 'crates/font/letters'
for name, data in {
    'usual.bin': letters(roboto / 'Roboto-Regular.ttf', 14),
    'strong.bin': letters(roboto / 'Roboto-Medium.ttf', 14),
    'small.bin': letters(roboto / 'Roboto-Regular.ttf', 12),
    'cells.bin': cells(mono / 'JetBrainsMono-Regular.ttf', 13, -1, map(chr, range(FIRST, LAST + 1))),
    'signs.bin': cells(mono / 'JetBrainsMono-Regular.ttf', 13, -1, SIGNS.values()),
}.items():
    (out / name).write_bytes(data)
    print(name, len(data))
