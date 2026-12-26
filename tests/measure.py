#!/usr/bin/env python3
"""Measures builds of the system on the same machine, one after the other in turns, and prints a table.

usage: tests/measure.py [--runs N] [--linux EXT2_IMAGE] NAME=DIRECTORY...

A directory has build/kernel.elf, build/kernel32.elf and build/fat.img. The Linux image is the one of `make`."""
import argparse, os, re, shutil, socket, statistics, subprocess, sys, tempfile, time

DESKTOP = 'launching the desktop environment'
BENCH_ENDS = 'BENCH end|lxport exit'
# The C kernel sends Firefox a key that opens a dialog, and behind that the page is darker.
PAGE_COLOURS = [bytes([0x10, 0x18, 0x20]), bytes([0x08, 0x0C, 0x10])]
FIREFOX_STARTS = 'spawning FIREFOX'
NODE_STARTS, NODE_ENDS = 'running real Node.js', r'node --version -> 0'


class Guest:
    def __init__(self, directory, options, memory, *arguments):
        self.log = tempfile.NamedTemporaryFile(suffix='.log')
        self.scratch = tempfile.TemporaryDirectory()
        self.start = time.monotonic()
        self.process = subprocess.Popen(
            ['qemu-system-x86_64', '-machine', 'pc,mem-merge=off', '-accel', 'kvm', '-cpu', 'host', '-smp', '4', '-m', memory, '-snapshot', '-no-reboot',
             '-kernel', f'{directory}/build/kernel32.elf', '-append', options, '-display', 'none', '-serial',
             f'file:{self.log.name}', '-monitor', f'unix:{self.scratch.name}/monitor,server,nowait', '-drive', f'file={directory}/build/fat.img,format=raw,if=ide', *arguments],
            stdout=subprocess.DEVNULL, stderr=subprocess.DEVNULL)

    def __enter__(self):
        return self

    def __exit__(self, *_):
        self.process.kill()
        self.process.wait()

    def text(self):
        with open(self.log.name, errors='replace') as file:
            return file.read()

    def wait_for(self, pattern, seconds):
        end = time.monotonic() + seconds
        while time.monotonic() < end and self.process.poll() is None:
            found = re.search(pattern, self.text())
            if found:
                return found, time.monotonic() - self.start
            time.sleep(0.005)
        raise TimeoutError(f'"{pattern}" did not come:\n{self.text()[-1500:]}')

    def wait_for_page(self, seconds):
        with socket.socket(socket.AF_UNIX) as monitor:
            monitor.connect(f'{self.scratch.name}/monitor')
            end = time.monotonic() + seconds
            while time.monotonic() < end and self.process.poll() is None:
                monitor.sendall(f'screendump {self.scratch.name}/screen\n'.encode())
                time.sleep(0.2)
                if shows_page(f'{self.scratch.name}/screen'):
                    return time.monotonic() - self.start
        raise TimeoutError('no page')


def shows_page(path):
    """Looks where the window of the browser opens, below its bars."""
    try:
        with open(path, 'rb') as file:
            kind, size, _, pixels = file.read().split(b'\n', 3)
    except (FileNotFoundError, ValueError):
        return False
    width, height = map(int, size.split())
    if kind != b'P6' or len(pixels) != width * height * 3:
        return False
    places = [(row * width + column) * 3 for row in range(height * 35 // 100, height * 75 // 100, 16)
              for column in range(width * 12 // 100, width * 55 // 100, 16)]
    return sum(pixels[at:at + 3] in PAGE_COLOURS for at in places) * 2 > len(places)


def ask_console(port, command):
    with socket.create_connection(('127.0.0.1', port), timeout=5) as connection:
        connection.settimeout(1)
        connection.sendall(command.encode() + b'\n')
        answer = b''
        try:
            while part := connection.recv(4096):
                answer += part
        except TimeoutError:
            pass
    return answer.decode(errors='replace')


def boot(directory):
    port = 23231
    network = ['-netdev', f'user,id=n,hostfwd=tcp:127.0.0.1:{port}-:2323', '-device', 'e1000,netdev=n']
    with Guest(directory, 'netcon', '512M', *network) as guest:
        _, seconds = guest.wait_for(DESKTOP, 60)
        guest.wait_for(r'\[netcon\] debug console', 30)
        time.sleep(3)
        used = int(re.search(r'(\d+) MiB used', ask_console(port, 'mem')).group(1))
    return {'boot to the desktop, s': seconds, 'memory in use at the idle desktop, MiB': used}


def linux_drive(image):
    return ['-netdev', 'user,id=n', '-device', 'e1000,netdev=n', '-drive', f'file={image},format=raw,if=ide,cache=unsafe']


def linux(directory, image):
    with Guest(directory, 'lxport lxout noprobes nonetdemo', '2G', *linux_drive(image)) as guest:
        try:
            guest.wait_for(BENCH_ENDS, 60)
        except TimeoutError:
            print(f'{directory}: the benchmark did not end in 60 s', file=sys.stderr)
        found = re.findall(r'BENCH (\w+) ([\d.]+) (\S+)', guest.text())
    return {f'{name.replace("_", " ")}, {unit}': float(value) for name, value, unit in found}


def programs(directory, image):
    with Guest(directory, 'lxnodetest noprobes nonetdemo', '3G', *linux_drive(image)) as guest:
        _, start = guest.wait_for(NODE_STARTS, 200)
        _, end = guest.wait_for(NODE_ENDS, 200)
    results = {'node --version, s': end - start}
    with Guest(directory, 'ffshow nonetdemo', '3G', *linux_drive(image)) as guest:
        try:
            guest.wait_for(FIREFOX_STARTS, 60)
            results['boot until Firefox shows a page, s'] = guest.wait_for_page(180)
        except TimeoutError:
            print(f'{directory}: Firefox showed no page in 180 s', file=sys.stderr)
    return results


def sizes(directory):
    listed = subprocess.run(['size', '-A', f'{directory}/build/kernel.elf'], capture_output=True, text=True, check=True)
    size = {name: int(value) for name, value in re.findall(r'^(\.\w+)\s+(\d+)', listed.stdout, re.M)}
    image = os.path.getsize(f'{directory}/build/kernel.elf')
    stripped = tempfile.NamedTemporaryFile()
    subprocess.run(['objcopy', '-S', f'{directory}/build/kernel.elf', stripped.name], check=True)
    return {'kernel without symbols, KiB': os.path.getsize(stripped.name) / 1024, 'its code, KiB': size['.text'] / 1024,
            'its zeroed memory, KiB': size['.bss'] / 1024, 'kernel with symbols, KiB': image / 1024}


def with_benchmark(image, scratch):
    """The option `lxport` starts /lxport, and `/lxprobes lxport` in newer versions, so the benchmark takes both places."""
    program, copy = 'target/x86_64-unknown-linux-gnu/release/lxbench', f'{scratch}/linux.img'
    build = ['cargo', 'build', '-q', '-p', 'lxprobes', '--bin', 'lxbench', '--release', '--target', 'x86_64-unknown-linux-gnu']
    subprocess.run(build, env=os.environ | {'RUSTFLAGS': '-Ctarget-feature=+crt-static'}, check=True)
    subprocess.run(['cp', '--sparse=always', '--reflink=auto', image, copy], check=True)
    places = ['/lxport', '/lxprobes']
    commands = ''.join(f'rm {to}\nwrite {program} {to}\nset_inode_field {to} mode 0100755\n' for to in places)
    subprocess.run(['debugfs', '-w', '-f', '/dev/stdin', copy], input=commands, text=True, check=True, capture_output=True)
    return copy


def main():
    parser = argparse.ArgumentParser(description=__doc__, formatter_class=argparse.RawDescriptionHelpFormatter)
    parser.add_argument('--runs', type=int, default=5)
    parser.add_argument('--linux')
    parser.add_argument('builds', nargs='+')
    options = parser.parse_args()
    builds = [build.split('=', 1) for build in options.builds]
    results = {name: {key: [value] for key, value in sizes(directory).items()} for name, directory in builds}
    scratch = tempfile.mkdtemp(dir=os.path.dirname(os.path.abspath(options.linux or '.')))
    try:
        image = options.linux and with_benchmark(options.linux, scratch)
        for run in range(options.runs):
            for name, directory in builds if run % 2 == 0 else builds[::-1]:
                parts = [boot(directory)] + ([linux(directory, image), programs(directory, options.linux)] if image else [])
                for key, value in (item for part in parts for item in part.items()):
                    results[name].setdefault(key, []).append(value)
                print(f'run {run + 1} of {options.runs}: {name}', file=sys.stderr)
    finally:
        shutil.rmtree(scratch)
    print('| | ' + ' | '.join(name for name, _ in builds) + ' |\n|---|' + '---:|' * len(builds))
    for key in dict.fromkeys(key for name, _ in builds for key in results[name]):
        medians = [statistics.median(results[name].get(key, [float('nan')])) for name, _ in builds]
        cells = ['fails' if value != value else f'{value:.4g}' if value < 1000 else f'{value:.0f}' for value in medians]
        for index, value in list(enumerate(medians))[1:]:
            if value == value and medians[0] == medians[0]:
                cells[index] += f' ({(value / medians[0] - 1) * 100:+.0f}%)'
        print(f'| {key} | ' + ' | '.join(cells) + ' |')


if __name__ == '__main__':
    main()
