"""Run-owned Wayland seat. X11 only hosts Weston; consumers never inherit DISPLAY."""
import contextlib
import ctypes as c
import ctypes.util
import json
import os
from pathlib import Path
import select
import subprocess
import sys
import time

from options_bank_linux import identity, same, require, pin, save


def registry():
    lib = c.CDLL(ctypes.util.find_library('wayland-client'))
    pointer, uint = c.c_void_p, c.c_uint32
    class Interface(c.Structure):
        _fields_ = [('name', c.c_char_p), ('version', c.c_int), ('method_count', c.c_int),
                    ('methods', pointer), ('event_count', c.c_int), ('events', pointer)]
    lib.wl_display_connect.argtypes = [c.c_char_p]
    lib.wl_display_connect.restype = pointer
    lib.wl_proxy_marshal_flags.argtypes = [pointer, uint, pointer, uint, uint]
    lib.wl_proxy_marshal_flags.restype = pointer
    lib.wl_proxy_add_listener.argtypes = [pointer, pointer, pointer]
    lib.wl_display_roundtrip.argtypes = [pointer]
    lib.wl_proxy_destroy.argtypes = [pointer]
    lib.wl_display_disconnect.argtypes = [pointer]
    display = lib.wl_display_connect(None)
    require(display, 'private Wayland display unreachable')
    proxy = lib.wl_proxy_marshal_flags(display, 1,
                c.byref(Interface.in_dll(lib, 'wl_registry_interface')), 1, 0, pointer())
    found = []
    global_type = c.CFUNCTYPE(None, pointer, pointer, uint, c.c_char_p, uint)
    remove_type = c.CFUNCTYPE(None, pointer, pointer, uint)
    @global_type
    def added(data, source, name, interface, version):
        found.append(dict(interface=interface.decode(), version=version))
    @remove_type
    def removed(data, source, name):
        pass
    class Listener(c.Structure):
        _fields_ = [('added', global_type), ('removed', remove_type)]
    listener = Listener(added, removed)
    try:
        require(lib.wl_proxy_add_listener(proxy, c.byref(listener), None) == 0, 'registry listener')
        require(lib.wl_display_roundtrip(display) >= 0, 'registry roundtrip')
    finally:
        lib.wl_proxy_destroy(proxy)
        lib.wl_display_disconnect(display)
    missing = sorted({'wl_seat', 'wl_data_device_manager'} - {x['interface'] for x in found})
    return dict(globals=found, missing=missing)


class Seat:
    def __init__(self, root):
        self.root, self.processes, self.records = root, [], []
        self.env = dict(PATH='/usr/bin:/bin', HOME=str(root), LANG='C.UTF-8')

    def start(self, name, argv, env, pass_fds=()):
        with (self.root / (name + '.log')).open('xb') as log:
            process = subprocess.Popen(argv, env=env, cwd=self.root, stdin=subprocess.DEVNULL,
                                       stdout=log, stderr=subprocess.STDOUT, pass_fds=pass_fds)
        record = dict(name=name, argv=argv, birth=identity(process.pid), executable=pin(argv[0]))
        self.processes.append((process, record))
        return process

    def stop(self, process):
        record = next(row for p, row in self.processes if p is process)
        if process.poll() is None:
            require(same(record['birth'], identity(process.pid)), 'seat process birth changed')
            require(Path('/proc', str(process.pid), 'exe').resolve() == Path(record['argv'][0]).resolve(),
                    'seat executable changed')
            process.terminate()
            process.wait(timeout=5)
        record.update(exit_code=process.returncode, remaining=same(record['birth'], identity(process.pid)))
        require(not record['remaining'], 'seat process remains')

    def weston(self, name, backend, env):
        runtime = self.root / name
        runtime.mkdir(mode=0o700)
        client_env = dict(env, XDG_RUNTIME_DIR=str(runtime), WAYLAND_DISPLAY='clipboard')
        process = self.start(name, ['/usr/bin/weston', '--no-config', '--backend=' + backend,
            '--renderer=pixman', '--shell=kiosk-shell.so', '--socket=clipboard', '--idle-time=0',
            '--width=800', '--height=600', '--log=' + str(self.root / (name + '-weston.log'))], client_env)
        end = time.monotonic() + 8
        while not (runtime / 'clipboard').exists():
            require(process.poll() is None and time.monotonic() < end, 'private compositor readiness')
            time.sleep(.025)
        client_env.pop('DISPLAY', None)
        result = subprocess.run([sys.executable, '-B', str(Path(__file__).resolve()), 'registry'],
                                env=client_env, capture_output=True, text=True, timeout=5)
        require(result.returncode == 0, 'registry probe failed: ' + result.stderr)
        return process, client_env, json.loads(result.stdout)

    def read(self):
        start = time.monotonic()
        result = subprocess.run(['/usr/bin/wl-paste', '--no-newline'], env=self.env,
                                capture_output=True, text=True, timeout=3)
        self.records.append(dict(argv=['/usr/bin/wl-paste', '--no-newline'],
            exit_code=result.returncode, stdout=result.stdout, stderr=result.stderr,
            duration_s=time.monotonic()-start))
        require(result.returncode == 0 and not result.stderr, 'isolated clipboard read')
        return result.stdout

    def seed(self, text):
        process = self.start('seed-' + str(len(self.processes)),
            ['/usr/bin/wl-copy', '--foreground', '--type', 'text/plain;charset=utf-8', text], self.env)
        end = time.monotonic() + 3
        while True:
            time.sleep(.05)
            try:
                if self.read() == text:
                    return process
            except RuntimeError:
                pass
            require(process.poll() is None and time.monotonic() < end, 'clipboard seed readiness')


@contextlib.contextmanager
def private_seat(root):
    root.mkdir()
    seat = Seat(root)
    try:
        headless, _, negative = seat.weston('headless', 'headless', seat.env)
        require(negative['missing'] == ['wl_seat'], 'headless negative preflight changed')
        seat.stop(headless)
        read, write = os.pipe()
        try:
            xvfb = seat.start('xvfb', ['/usr/bin/Xvfb', '-displayfd', str(write), '-nolisten', 'tcp',
                '-screen', '0', '800x600x24', '-noreset', '-ac'], seat.env, (write,))
        finally:
            os.close(write)
        try:
            require(select.select([read], [], [], 8)[0], 'Xvfb display readiness')
            number = os.read(read, 100).decode().strip()
        finally:
            os.close(read)
        require(number.isdigit() and xvfb.poll() is None, 'private X display')
        _, seat.env, positive = seat.weston('seat', 'x11', dict(seat.env, DISPLAY=':' + number))
        require(not positive['missing'], 'Wayland seat/clipboard protocols missing')
        seed = seat.seed('PREFLIGHT é')
        seat.stop(seed)
        save(root / 'preflight.json', dict(headless=negative, seat=positive, utf8_roundtrip=True,
                                         environment=seat.env))
        yield seat
    finally:
        for process, _ in reversed(seat.processes):
            seat.stop(process)
        save(root / 'closure.json', dict(processes=[r for _, r in seat.processes], reads=seat.records))


if __name__ == '__main__':
    require(sys.argv[1:] == ['registry'], 'registry mode required')
    print(json.dumps(registry()))
