#!/usr/bin/env python3
"""Leaves the empty pages out of a disk image, for `make usb`: pack-image.py IMAGE PACKED"""
import os, struct, sys

PAGE = 4096
EMPTY = bytes(PAGE)
source, target = sys.argv[1:]
size = os.path.getsize(source)
if size % PAGE:
    sys.exit(f'{source}: {size} bytes are not whole pages')

def filled(image):
    at = 0
    while at < size:
        try:
            at = os.lseek(image.fileno(), at, os.SEEK_DATA) // PAGE * PAGE
        except OSError:
            return
        end = os.lseek(image.fileno(), at, os.SEEK_HOLE)
        image.seek(at)
        while at < end:
            page = image.read(PAGE)
            if page != EMPTY:
                yield at // PAGE, page
            at += PAGE

with open(source, 'rb', buffering=0) as image, open(target, 'wb') as packed:
    indexes = [index for index, _ in filled(image)]
    packed.write(b'SPARSE-1' + struct.pack(f'<{len(indexes) + 2}I', size // PAGE, len(indexes), *indexes))
    packed.write(bytes(-packed.tell() % PAGE))
    for _, page in filled(image):
        packed.write(page)
    print(f'{target}: {packed.tell() >> 20} MiB for a disk of {size >> 20} MiB')
