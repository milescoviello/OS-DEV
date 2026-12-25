#!/usr/bin/env python3
"""Fails when a task's deepest known call chain needs 75% of its kernel stack or more.

Reads the disassembly of the linked kernel, so C and Rust count alike. Only direct calls are visible: the real depth
can be higher, which is what the last 25% are for. Recursion is listed and not added up.
"""
import collections, glob, os, re, subprocess, sys

os.chdir(os.path.dirname(os.path.dirname(os.path.abspath(__file__))))
KERNEL = 'build/kernel.elf'
DEFAULT_STACK = 16 << 10
LARGE_STACK = 256 << 10
LIMIT_PERCENT = 75
SAVED_BY_INTERRUPT = 22 * 8
PAGE = 0x1000

INSTRUCTION = re.compile(r'^ *([0-9a-f]+):\t(?:(?:lock|rep\w*|notrack|bnd|cs|data16) )*(\w+)\s*(.*?)\s*(?:#.*)?$')
FUNCTION = re.compile(r'^([0-9a-f]+) <(.+)>:$')
TARGET = re.compile(r'^([0-9a-f]+) <')

Call = collections.namedtuple('Call', 'depth target')


class Function:
    def __init__(self, name):
        self.name, self.code = name, []

    def measure(self):
        """Follows the branches with the depth of the stack at each instruction. Code that only a jump table reaches is
        entered with the greatest depth seen so far."""
        self.deepest, self.calls = 0, []
        index_of = {address: index for index, (address, _, _) in enumerate(self.code)}
        seen = set()
        for start in range(len(self.code)):
            if start in seen:
                continue
            work = [(start, self.deepest, 0, 0)]
            while work:
                index, depth, base, probed = work.pop()
                while index < len(self.code) and index not in seen:
                    seen.add(index)
                    _, name, operands = self.code[index]
                    target = TARGET.match(operands)
                    target = int(target.group(1), 16) if target else None
                    if name.startswith('j'):
                        inside = index_of.get(target)
                        if inside is not None:
                            work.append((inside, depth, base, probed))
                        elif target is not None:
                            self.calls.append(Call(depth, target))
                        if name == 'jmp':
                            break
                    elif name.startswith('call') and target is not None:
                        self.calls.append(Call(depth + 8, target))
                    elif name in ('ret', 'iretq', 'ud2', 'hlt'):
                        break
                    depth, base, probed = self.after(name, operands, depth, base, probed)
                    self.deepest = max(self.deepest, depth)
                    index += 1

    @staticmethod
    def after(name, operands, depth, base, probed):
        number = re.match(r'^\$(-?0x[0-9a-f]+),%rsp$', operands)
        number = int(number.group(1), 16) if number else None
        if number is not None and number >= 1 << 63:
            number -= 1 << 64
        from_base = re.match(r'^(-?0x[0-9a-f]+)?\(%rbp\),%rsp$', operands)
        ahead = re.match(r'^-(0x[0-9a-f]+)\(%rsp\),%r(?!sp)', operands)
        if name.startswith('push'):
            depth += 8
        elif name.startswith('pop'):
            depth -= 8
        elif name.startswith('sub') and number is not None:
            # A large frame is touched page by page in a loop, whose end the `lea` before it gave.
            depth += probed if number == PAGE and probed else number
            probed = 0
        elif name.startswith('add') and number is not None:
            depth -= number
        elif name.startswith('and') and number is not None:
            depth += -number - 8
        elif name.startswith('lea') and ahead:
            probed = int(ahead.group(1), 16)
        elif name.startswith('lea') and from_base:
            depth = base - int(from_base.group(1) or '0', 16)
        elif name.startswith('mov') and operands == '%rsp,%rbp':
            base = depth
        elif name.startswith('mov') and operands == '%rbp,%rsp':
            depth = base
        elif name.startswith('leave'):
            depth = base - 8
        return max(depth, 0), base, probed


def read_kernel(path=KERNEL):
    functions, current = {}, None
    listing = subprocess.run(['objdump', '-d', '--no-show-raw-insn', path], capture_output=True, text=True, check=True)
    for line in listing.stdout.splitlines():
        if header := FUNCTION.match(line):
            current = functions.setdefault(int(header.group(1), 16), Function(header.group(2)))
        elif current and (found := INSTRUCTION.match(line)):
            current.code.append((int(found.group(1), 16), found.group(2), found.group(3)))
    names = subprocess.run(['c++filt', '-s', 'rust'], input='\n'.join(f.name for f in functions.values()),
                           capture_output=True, text=True, check=True).stdout.splitlines()
    for function, name in zip(functions.values(), names):
        function.name = re.sub(r'::h[0-9a-f]{16}$', '', name)
        function.measure()
    return functions


def deepest_chain(address, functions, known, running, recursive):
    if address in running:
        recursive.add(functions[address].name)
        return 0, []
    if address not in known:
        function = functions[address]
        best, path = function.deepest, []
        running.add(address)
        for depth, target in function.calls:
            if target in functions:
                need, below = deepest_chain(target, functions, known, running, recursive)
                if depth + need > best:
                    best, path = depth + need, below
        running.discard(address)
        known[address] = best, [f'{function.name} ({function.deepest})'] + path
    return known[address]


def value(expression, source):
    """A size as it stands in a call: numbers, or a constant of the same file."""
    def constant(match):
        name = match.group(1)
        found = re.search(rf'const {name}: [^=]*= ([^;]+);|#define {name}\s+([^\n]+)', source)
        return f'({found.group(1) or found.group(2)})' if found else match.group(0)
    text = re.sub(r'\b(?:Self::)?([A-Z][A-Z_]+)\b', constant, expression)
    return int(eval(text)) if re.fullmatch(r'[\d\s*()<x_]+', text) else None


def calls_in_sources(*names):
    """Every call of these functions as (path, source, name, arguments)."""
    opening = re.compile(rf'(?<![\w])({"|".join(names)})\(')
    for path in glob.glob('kernel/*.c') + glob.glob('kernel/src/**/*.rs', recursive=True):
        source = open(path, errors='replace').read()
        for match in opening.finditer(source):
            nesting, arguments = 0, ['']
            for character in source[match.end():]:
                nesting += (character in '([{') - (character in ')]}')
                if nesting < 0:
                    break
                if character == ',' and nesting == 0:
                    arguments.append('')
                else:
                    arguments[-1] += character
            yield path, source, match.group(1), [argument.strip() for argument in arguments]


def function_name(argument):
    found = re.fullmatch(r'(?:Some\()?&?([\w:]+)\)?', argument)
    return found.group(1) if found else None


def find(name, path, functions):
    """The function that a source file means by `name`. Rust names carry their module."""
    last = name.split('::')[-1]
    if path.endswith('.c'):
        return [address for address, f in functions.items() if f.name.split('.')[0] == last]
    module = re.sub(r'(/mod)?\.rs$', '', path.removeprefix('kernel/src/')).replace('/', '::')
    return [address for address, f in functions.items()
            if f.name.split('::')[-1].rstrip('>') == last and (module in f.name or f.name == last)]


def follow_table(functions, entry, module):
    """System calls are run through a table, which the disassembly does not show as calls."""
    is_call = re.compile(rf'{module}::\w+::CALLS::{{closure#\d+}}(?: as .*)?>*(?:::call_once)?>*$')
    without_hashes = lambda name: re.sub(r'\[[0-9a-f]{16}\]', '', name)
    found = [address for address, f in functions.items() if is_call.search(without_hashes(f.name))]
    if len(found) < 100:
        sys.exit(f'FAIL: only {len(found)} of the calls in {module} found')
    functions[entry].calls += [Call(functions[entry].deepest + 8, address) for address in found]


def main():
    functions = read_kernel()
    known, recursive = {}, set()
    need = lambda address: deepest_chain(address, functions, known, set(), recursive)
    by_name = {f.name: address for address, f in functions.items()}
    interrupt = next(address for name, address in by_name.items() if name.endswith('cpu::interrupt::dispatch'))
    linux = next(address for name, address in by_name.items() if name.endswith('linux_calls::handle'))
    follow_table(functions, linux, 'linux_calls')
    follow_table(functions, interrupt, 'native_calls')

    stacks = {interrupt: LARGE_STACK, by_name['kmain']: LARGE_STACK, linux: LARGE_STACK}
    missing = []
    for path, source, creator, arguments in calls_in_sources('task_create_stack', 'task_create'):
        name = function_name(arguments[0])
        size = value(arguments[-1], source) if creator == 'task_create_stack' else DEFAULT_STACK
        if name is None or name in ('entry', 'void') or size is None:
            continue
        found = find(name, path, functions)
        missing += [] if found else [f'{name} in {path}']
        for address in found:
            stacks[address] = min(size, stacks.get(address, size))

    for path, source, _, arguments in calls_in_sources('create'):
        name = function_name(arguments[0])
        plan = re.search(r'stack_size: (\w+)', arguments[-1])
        found = find(name, path, functions) if name and 'Plan' in arguments[-1] else []
        for address in found:
            stacks[address] = value(plan.group(1), source) if plan else DEFAULT_STACK

    handlers = set()
    for path, _, _, arguments in calls_in_sources('irq_install_handler', 'install_line', 'connect', 'msi_alloc_vector'):
        name = function_name(arguments[-1])
        handlers.update(find(name, path, functions) if name else [])
    saved = SAVED_BY_INTERRUPT + functions[interrupt].deepest
    handler = max(handlers, key=lambda address: need(address)[0])
    on_top = saved + need(handler)[0]

    print(f'-- {len(functions)} functions, {sum(len(f.calls) for f in functions.values())} direct calls')
    shown = lambda address: re.sub(r'\[[0-9a-f]{16}\]', '', functions[address].name)
    print(f'-- {len(handlers)} interrupt handlers; the deepest is {shown(handler)}: {on_top} bytes with its entry')
    failed = []
    rows = [(need(address)[0] + (0 if address == interrupt else on_top), size, address) for address, size in stacks.items()]
    for total, size, address in sorted(rows, reverse=True):
        percent = 100 * total // size
        is_bad = percent >= LIMIT_PERCENT
        print(f'   {"FAIL" if is_bad else "ok  "} {shown(address):<60} {total:>7} of {size:>7} bytes ({percent:>3}%)')
        failed += [address] if is_bad else []
    print(f'-- recursive, not added up: {", ".join(sorted(recursive)) or "none"}')
    for address in failed:
        print(f'FAIL: deepest known chain of {shown(address)}:')
        print('\n'.join(f'        {step}' for step in need(address)[1]))
    for name in missing:
        print(f'FAIL: no function in the kernel for the task {name}')
    if len(stacks) < 10 or len(handlers) < 5:
        print('FAIL: fewer tasks or handlers found than the kernel has')
        return 1
    if failed or missing:
        return 1
    print('ok: every task fits its stack on every chain visible here')
    return 0


if __name__ == '__main__':
    sys.exit(main())
