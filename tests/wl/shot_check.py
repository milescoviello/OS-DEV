#!/usr/bin/env python3
"""Checks that a client's surface with its child is on the screen, dot for dot, except for the round corners below it.

The colors of the two are in nothing else on the desktop.
"""
import sys

PARENT, CHILD = b'\x33\x66\xcc', b'\x22\xdd\x55'
SIZE, CHILD_SIZE, CHILD_AT = (64, 32), (16, 8), (8, 4)
CORNER = 12


def places(pixels, width, color):
    found, at = set(), pixels.find(color)
    while at >= 0:
        if at % 3 == 0:
            found.add((at // 3 % width, at // 3 // width))
        at = pixels.find(color, at + 1)
    return found


def box(found):
    columns, rows = zip(*found)
    return min(columns), min(rows), max(columns) - min(columns) + 1, max(rows) - min(rows) + 1


def is_in_corner(x, y):
    beside = min(x, SIZE[0] - 1 - x)
    return y >= SIZE[1] - CORNER and beside < CORNER


def check(path):
    kind, size, _, pixels = open(path, 'rb').read().split(b'\n', 3)
    if kind != b'P6':
        return 'not a P6 picture'
    parent, child = (places(pixels, int(size.split()[0]), color) for color in (PARENT, CHILD))
    if not parent or not child:
        return f'{len(parent)} pixels of the surface and {len(child)} of its child are on the screen'
    left, top, *parent_size = box(parent)
    child_left, child_top, *child_size = box(child)
    if tuple(parent_size) != SIZE:
        return f'the surface is {parent_size}, so it is scaled or cut'
    if tuple(child_size) != CHILD_SIZE or len(child) != CHILD_SIZE[0] * CHILD_SIZE[1]:
        return f'the child is {child_size} with {len(child)} pixels'
    if (child_left - left, child_top - top) != CHILD_AT:
        return f'the child is at {child_left - left},{child_top - top} in the surface'
    whole = {(left + x, top + y) for x in range(SIZE[0]) for y in range(SIZE[1])}
    holes = [(x - left, y - top) for x, y in whole - parent - child if not is_in_corner(x - left, y - top)]
    if holes:
        return f'{len(holes)} pixels are missing, like the one at {min(holes)}'
    print(f'  ok: the surface is at {left},{top} with its child in it, and no pixel is missing')
    return None


failure = check(sys.argv[1])
if failure:
    sys.exit(f'  FAIL: {failure}')
