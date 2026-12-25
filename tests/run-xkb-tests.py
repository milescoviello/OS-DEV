#!/usr/bin/env python3
"""Checks the keyboard layout that Wayland clients get, with the library that those clients use."""
import ctypes, ctypes.util, os, sys

os.chdir(os.path.dirname(os.path.dirname(os.path.abspath(__file__))))
name = ctypes.util.find_library('xkbcommon')
if not name:
    print('SKIP: xkb keymap test (libxkbcommon is not installed)')
    sys.exit()
os.environ['XKB_CONFIG_ROOT'] = os.path.abspath('tools/xkb')
xkb = ctypes.CDLL(name)
Text, Pointer, Number = ctypes.c_char_p, ctypes.c_void_p, ctypes.c_uint32
for function, result, arguments in [
    ('context_new', Pointer, [ctypes.c_int]),
    ('context_set_log_level', None, [Pointer, ctypes.c_int]),
    ('keymap_new_from_string', Pointer, [Pointer, Text, ctypes.c_int, ctypes.c_int]),
    ('keymap_new_from_names', Pointer, [Pointer, Text * 5, ctypes.c_int]),
    ('keymap_mod_get_index', Number, [Pointer, Text]),
    ('state_new', Pointer, [Pointer]),
    ('state_update_key', ctypes.c_int, [Pointer, Number, ctypes.c_int]),
    ('state_key_get_utf8', ctypes.c_int, [Pointer, Number, Text, ctypes.c_size_t]),
    ('state_key_get_one_sym', Number, [Pointer, Number]),
    ('state_mod_index_is_active', ctypes.c_int, [Pointer, Number, ctypes.c_int]),
]:
    entry = getattr(xkb, f'xkb_{function}')
    entry.restype, entry.argtypes = result, arguments

NO_DEFAULT_INCLUDES, CRITICAL, TEXT_V1, EFFECTIVE, INVALID = 1, 10, 1, 8, 0xFFFFFFFF
FIRST_KEY = 8
CONTROL, LEFT_SHIFT = 29, 42
failed = 0


def check(is_right, what):
    global failed
    print(f'  {"ok" if is_right else "FAIL"}: {what}')
    failed += not is_right


class Keyboard:
    def __init__(self, keymap):
        self.keymap, self.state = keymap, xkb.xkb_state_new(keymap)

    def press(self, key, is_down):
        xkb.xkb_state_update_key(self.state, key + FIRST_KEY, is_down)

    def text(self, key, held=None):
        out = ctypes.create_string_buffer(32)
        if held:
            self.press(held, True)
        xkb.xkb_state_key_get_utf8(self.state, key + FIRST_KEY, out, len(out))
        if held:
            self.press(held, False)
        return out.value.decode()

    def symbol(self, key):
        return xkb.xkb_state_key_get_one_sym(self.state, key + FIRST_KEY)


def context(flags):
    made = xkb.xkb_context_new(flags)
    xkb.xkb_context_set_log_level(made, CRITICAL)
    return made


with open('crates/wayland/src/keymap.xkb', 'rb') as file:
    keymap = xkb.xkb_keymap_new_from_string(context(NO_DEFAULT_INCLUDES), file.read(), TEXT_V1, 0)
check(keymap, 'the keymap needs no other files')
if not keymap:
    sys.exit(1)
own = Keyboard(keymap)
for key, held, text in [(30, None, 'a'), (17, None, 'w'), (44, None, 'z'), (30, LEFT_SHIFT, 'A'), (2, LEFT_SHIFT, '!'),
                        (2, None, '1'), (11, None, '0'), (57, None, ' '), (53, None, '/'), (41, None, '`')]:
    check(own.text(key, held) == text, f'key {key}{" with shift" if held else ""} is {text!r}')
for key, symbol, called in [(28, 0xFF0D, 'Return'), (1, 0xFF1B, 'Escape'), (103, 0xFF52, 'Up'),
                            (LEFT_SHIFT, 0xFFE1, 'Shift_L'), (CONTROL, 0xFFE3, 'Control_L')]:
    check(own.symbol(key) == symbol, f'key {key} is {called}')
for modifier in (b'Shift', b'Control', b'Mod1', b'Mod4'):
    check(xkb.xkb_keymap_mod_get_index(keymap, modifier) != INVALID, f'the modifier {modifier.decode()} has its name')
own.press(CONTROL, True)
control = xkb.xkb_keymap_mod_get_index(keymap, b'Control')
check(xkb.xkb_state_mod_index_is_active(own.state, control, EFFECTIVE) == 1, 'a held control key makes Control active')
check(own.symbol(30) == ord('a'), 'with control, key 30 is still a, so shortcuts work')

names = xkb.xkb_keymap_new_from_names(context(0), (Text * 5)(b'evdev', b'pc105', b'us', b'', b''), 0)
check(names, 'the rules on the disk image make a keymap')
if names:
    found = Keyboard(names)
    check(found.text(30) == 'a' and found.text(30, LEFT_SHIFT) == 'A', 'and it has the same letters')
unknown = xkb.xkb_keymap_new_from_names(context(0), (Text * 5)(b'evdev', b'pc104', b'gb', b'', b''), 0)
check(unknown, 'an unknown model and layout still make a keymap, because GTK ends without one')

print('FAIL: xkb keymap test' if failed else 'PASS: Wayland clients read the right characters from the keymap')
sys.exit(failed > 0)
