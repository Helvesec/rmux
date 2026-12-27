"""Native first-report regression; run after cargo build --locked --bin rmux.

RMUX_TEST_BINARY selects a reference binary. RMUX_TEST_AUDIT selects the trace directory.
"""
import json
import os
from pathlib import Path
import shlex
import subprocess
import sys
import tempfile
import time
import unittest

REPO = Path(__file__).resolve().parents[3]
DEFAULT_BINARY = REPO / 'target/debug' / ('rmux.exe' if os.name == 'nt' else 'rmux')
BINARY = Path(os.environ.get('RMUX_TEST_BINARY', DEFAULT_BINARY)).resolve()


class ProgramStatusFirstReport(unittest.TestCase):
    def setUp(self):
        audit = Path(os.environ.get('RMUX_TEST_AUDIT', REPO / 'target-audit/first-report'))
        audit.mkdir(parents=True, exist_ok=True)
        self.directory = Path(tempfile.mkdtemp(prefix='', dir=audit)).resolve()
        self.socket = self.directory / 's'
        if os.name == 'nt':
            sys.path.insert(0, str(REPO / 'scripts'))
            try:
                from installed_wire_endpoint import migration_endpoint
            finally:
                sys.path.pop(0)
            self.socket = migration_endpoint(self.directory, 0)
        self.trace = []
        self.env = {key: value for key, value in os.environ.items()
                    if not key.startswith('RMUX') and key not in ('TMUX', 'TMUX_PANE')}
        self.env['RMUX_DISABLE_TMUX_FALLBACK'] = '1'
        if os.name != 'nt':
            self.env['SHELL'] = '/bin/sh'
        self.log = (self.directory / 'daemon.log').open('wb')
        self.daemon = subprocess.Popen(
            [str(BINARY), '-S', str(self.socket), '-f', os.devnull, '-D'], env=self.env,
            stdin=subprocess.DEVNULL, stdout=self.log, stderr=self.log)
        self.addCleanup(self.close)
        self.wait_for(lambda: subprocess.run(
            [str(BINARY), '-S', str(self.socket), '-N', '-f', os.devnull, 'list-sessions'],
            env=self.env, stdin=subprocess.DEVNULL, capture_output=True, timeout=5
        ).returncode == 0, 'daemon ready')

    def close(self):
        if self.daemon.poll() is None:
            try:
                subprocess.run([str(BINARY), '-S', str(self.socket), '-N', '-f', os.devnull,
                                'kill-server'], env=self.env, stdin=subprocess.DEVNULL,
                               capture_output=True, timeout=5)
                self.daemon.wait(5)
            except subprocess.TimeoutExpired:
                self.daemon.kill()  # Only this test's private daemon.
                self.daemon.wait(5)
        self.log.close()
        (self.directory / 'trace.json').write_text(json.dumps(
            {'binary': str(BINARY), 'daemon_pid': self.daemon.pid,
             'daemon_exit': self.daemon.returncode, 'commands': self.trace}, indent=2))

    def cli(self, *args, expect_code=0):
        result = subprocess.run(
            [str(BINARY), '-S', str(self.socket), '-N', '-f', os.devnull, *args],
            env=self.env, stdin=subprocess.DEVNULL, capture_output=True,
            text=True, timeout=10)
        self.trace.append({'argv': args, 'code': result.returncode,
                           'stdout': result.stdout, 'stderr': result.stderr})
        self.assertEqual(result.returncode, expect_code, self.trace[-1])
        return result.stdout

    def wait_for(self, predicate, description):
        deadline = time.monotonic() + 8
        while not predicate():
            self.assertIsNone(self.daemon.poll(), 'daemon exited')
            self.assertLess(time.monotonic(), deadline, description)
            time.sleep(.02)

    def send_line(self, text):
        self.cli('send-keys', '-t', 'first:0.0', '-l', text)
        self.cli('send-keys', '-t', 'first:0.0', 'Enter')

    def test_isolated_respawn_keeps_first_question_until_answer(self):
        target = 'first:0.0'

        def display(fmt):
            return self.cli('display-message', '-p', '-t', target, fmt).strip()

        emitter = self.directory / 'direct launch.py'
        emitter.write_text(r"""
import json, os, sys
if os.name == 'nt':
    import ctypes, msvcrt
    kernel = ctypes.WinDLL('kernel32', use_last_error=True)
    output = ctypes.c_void_p(msvcrt.get_osfhandle(1))
    mode = ctypes.c_ulong()
    assert kernel.GetConsoleMode(output, ctypes.byref(mode))
    assert kernel.SetConsoleMode(output, mode.value | 5)  # Process output and VT sequences.
    read_key = msvcrt.getwch
else:
    import tty
    tty.setraw(0)
    def read_key():
        return os.read(0, 1).decode('ascii')

if sys.argv[1] == 'old':
    report = b'\x1b]7501;state=done:id=old\x07OLD-READY'
else:
    with open('received.json', 'w') as receipt:
        json.dump({'pid': os.getpid(), 'argv': sys.argv[1:]}, receipt)
    assert os.environ['ISOLATED_TEST'] == 'direct'
    assert os.path.samefile(os.getcwd(), os.path.dirname(__file__))
    report = b'\x1b]7501;state=blocked:app=test:kind=question:msg=T0s/\x07ASK-READY'
assert os.write(1, report) == len(report)
raise SystemExit(read_key() != 'y')
""")
        program = [sys.executable, '-I', str(emitter)]
        identity = self.cli(
            'new-session', '-d', '-s', 'first', '-P', '-F', '#{session_name}:#{pane_id}',
            '--', *program, 'old').strip()
        self.assertRegex(identity, r'^first:%[0-9]+$')
        self.cli('set-option', '-p', '-t', target, 'remain-on-exit', 'on')

        def screen():
            return self.cli('capture-pane', '-p', '-t', target)

        def finish():
            self.cli('send-keys', '-t', target, '-l', 'y')
            self.wait_for(lambda: display('#{pane_dead}') == '1', 'process exit')
            self.assertEqual(display('#{pane_dead_status}'), '0')

        self.wait_for(lambda: 'OLD-READY' in screen(), 'initial output')
        finish()
        self.assertEqual(display('#{pane_program_status}'), 'done')
        self.cli('move-window', '-s', 'first:0', '-t', 'first:7')
        target = 'first:7.0'
        self.assertEqual(display('#{session_name}:#{pane_id}'), identity)
        run = ['respawn-pane', '--isolated', identity, '-c', str(self.directory),
               '-e', 'ISOLATED_TEST=direct', '--']
        argv = ['two words', '-k', '$HOME', '%PATH%', 'x&y', 'a"b', '']
        self.cli(*run, *program, *argv)
        # ConPTY may publish startup bytes. Wait only for the marker following
        # the one OSC write, never for a status value or a second report.
        self.wait_for(lambda: 'ASK-READY' in screen(), 'first question output')
        for attempt in range(2):
            if attempt:
                self.cli(*run, *program, 'old', expect_code=1)
                self.assertIn('requires an exited pane', self.trace[-1]['stderr'])
            status = json.loads(display('#{pane_program_status_json}'))
            self.assertEqual(status['records'], [status['summary']])
            self.assertEqual(status['summary']['state'], 'blocked')
            self.assertEqual(status['summary']['kind'], 'question')
            self.assertEqual(status['summary']['message'], 'OK?')
            self.assertEqual(display('#{session_name}:#{pane_id}'), identity)
            received = json.loads((self.directory / 'received.json').read_text())
            self.assertEqual(received['argv'], argv)
            self.assertEqual(display('#{pane_pid}'), str(received['pid']))
            self.assertNotIn('OLD-READY', screen())
            if os.name != 'nt':
                self.assertEqual(display('#{pane_output_sequence}'), '1')
        finish()
        self.assertEqual(display('#{pane_program_status}'), '')

        # Exercise the server parser with the same ID. On Unix the one
        # executable name contains spaces and would fail as shell text.
        if os.name == 'nt':
            command = f"'{Path(sys.executable).as_posix()}' -I -c 'raise SystemExit(37)'"
        else:
            executable = self.directory / 'one word'
            executable.write_text('#!/bin/sh\nexit 37\n')
            executable.chmod(0o700)
            command = f"'{executable}'"
        source = self.directory / 'respawn.conf'
        source.write_text(f"respawn-pane --isolated {identity} -- {command}\n", encoding='utf-8')
        self.cli('source-file', str(source))
        self.wait_for(lambda: display('#{pane_dead}') == '1', 'queued process exit')
        self.assertEqual(display('#{pane_dead_status}'), '37')
        self.assertEqual(display('#{session_name}:#{pane_id}'), identity)

    @unittest.skipUnless(sys.platform == 'linux', 'Linux foreground job control')
    def test_one_shot_requests_after_split_clear_and_shell_marks(self):
        # A foreground job finishes a split ST, then asks without any C.
        # Later requests share a single write with the preceding boundary.
        emitter = self.directory / 'handoff.py'
        emitter.write_text(r"""
import os, signal, tty
tty.setraw(0)
signal.signal(signal.SIGTTOU, signal.SIG_IGN)
def step(data):
    assert os.write(1, data) == len(data)
    assert os.read(0, 1) == b'y'
step(b'\x1b]7501;state=done:id=saved\x07\x1b]7501;state=clear\x1b')
child = os.fork()
if child:
    os._exit(os.waitpid(child, 0)[1] != 0)
os.setpgid(0, 0)
os.tcsetpgrp(0, os.getpgrp())
for mark, name in [(b'\\', b'job'), (b'\x1b]133;A\x07', b'prompt'),
                   (b'\x1b]133;C\x1b\\', b'command'), (b'\x1b]133;D;0\x07', b'after')]:
    step(mark + b'\x1b]7501;state=blocked:kind=question:id=' + name + b'\x1b\\')
os.write(1, b'ACK')
os.read(0, 1)
""")
        target = 'first:0.0'
        self.cli('new-session', '-d', '-s', 'first', '--', sys.executable, '-I', str(emitter))

        def display(fmt):
            return self.cli('display-message', '-p', '-t', target, fmt).strip()

        for seq, name in enumerate(['saved', 'job', 'prompt', 'command', 'after'], 1):
            # Poll only the byte publication counter. Never retry a status.
            self.wait_for(lambda: int(display('#{pane_output_sequence}')) >= seq, name)
            count, pane_id, label, raw, batch = display(
                '#{pane_output_sequence}|#{pane_id}|#{pane_program_status_label}|'
                '#{pane_program_status_json}|#{session_program_status_json}').split('|')
            pane = json.loads(raw)
            peer, = json.loads(batch)['panes']
            self.assertEqual(int(count), seq)
            self.assertEqual([r['id'] for r in pane['records']],
                             ['saved'] if seq == 1 else ['saved', name])
            self.assertEqual(pane['summary'], peer['summary'])
            self.assertEqual(pane['summary']['id'], name)
            if seq > 1:
                self.assertEqual(pane['summary']['state'], 'blocked')
                self.assertEqual(label, f'Pane {pane_id} reported an input request (author unknown)')
                for item in pane, peer:
                    self.assertEqual(item['pane_id'], pane_id)
                    self.assertEqual(item['scope'], 'pane')
                    self.assertIs(item['author_verified'], False)
            self.cli('send-keys', '-t', target, '-l', 'y')
        self.wait_for(lambda: 'ACK' in self.cli('capture-pane', '-p', '-t', target), 'answers')

    @unittest.skipIf(os.name == 'nt', 'Unix shell foreground')
    def test_single_report_without_query_survives_foreground_and_format_reads(self):
        # The emitter writes one report, never queries and never reports again.
        emitter = self.directory / 'emitter.py'
        emitter.write_text(
            "import os, sys\n"
            "os.write(1, b'\\x1b]7501;state=blocked:app=first:msg=V0FJVElORw==\\x07'"
            " b'FIRST-WRITTEN\\n')\n"
            "sys.stdin.readline()\n")
        self.cli('new-session', '-d', '-s', 'first', '/bin/sh')
        self.send_line("stty -echo; printf '\\nSHELL-READY\\n'")
        self.wait_for(lambda: '\nSHELL-READY\n' in self.cli(
            'capture-pane', '-p', '-t', 'first:0.0'), 'shell ready')
        # Observe the shell lifetime before an ordinary external-program launch.
        self.cli('display-message', '-p', '-t', 'first:0.0',
                 '#{pane_program_status_json}')
        self.send_line(f'{shlex.quote(sys.executable)} {shlex.quote(str(emitter))}')
        self.wait_for(lambda: 'FIRST-WRITTEN' in self.cli(
            'capture-pane', '-p', '-t', 'first:0.0'), 'single report consumed')
        for _ in range(3):
            # Reading formats resamples foreground state. It must keep this
            # first report while the new program is alive and waiting on stdin.
            status, dead = self.cli(
                'display-message', '-p', '-t', 'first:0.0',
                '#{pane_program_status_json}|#{pane_dead}').strip().split('|')
            value = json.loads(status)
            self.assertEqual(dead, '0')
            self.assertEqual(len(value['records']), 1, value)
            self.assertEqual(value['summary']['state'], 'blocked', value)
            self.assertEqual(value['summary']['app'], 'first', value)
            self.assertEqual(value['summary']['message'], 'WAITING', value)
            time.sleep(.05)


if __name__ == '__main__':
    unittest.main(verbosity=2)
