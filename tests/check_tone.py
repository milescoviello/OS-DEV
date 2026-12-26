#!/usr/bin/env python3
"""Looks for the tone of the probe `lxsound` in a recording: a second of 500 Hz, the right side half as loud."""
import struct, sys, wave

with wave.open(sys.argv[1]) as recording:
    rate = recording.getframerate()
    data = recording.readframes(recording.getnframes())
samples = struct.unpack(f'<{len(data) // 2}h', data)
left, right = samples[::2], samples[1::2]
tone = [at for at in range(len(left)) if abs(left[at]) > 20 and abs(right[at] * 2 - left[at]) <= 2]
if not tone:
    sys.exit('  FAIL: the recording has no tone')
part = left[tone[0]:tone[-1] + 1]
seconds = len(part) / rate
waves = sum(before < 0 <= after for before, after in zip(part, part[1:])) / seconds
silence = max(len(gap) for gap in ''.join('.' if sample else 'x' for sample in part).split('.'))
is_right = abs(seconds - 1) < 0.01 and abs(waves - 500) < 5 and silence < 5
print(f'  {"ok" if is_right else "FAIL"}: {seconds:.3f} s of {waves:.0f} Hz, and at most {silence} silent samples in it')
sys.exit(not is_right)
