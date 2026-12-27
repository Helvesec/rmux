"""RMUX-only named extension recipe; never compare this option with tmux."""
import base64
import copy
import hashlib
import json
from pathlib import Path
import shlex
import sys
import time

import options_bank as bank
import options_bank_linux as native
from options_bank_linux_clipboard_seat import private_seat

OPTION = 'application-clipboard'
CASES = (
    ('auto', 'auto', 'on', True, True),
    ('off', 'off', 'on', False, True),
    ('external', 'auto', 'external', False, False),
    ('disabled', 'auto', 'off', False, False),
    ('reset', None, 'on', True, True),
)


def mutation_plan():
    plan = [('default', ['show-options', '-sv', OPTION], 'auto\n', False)]
    for value in ('on', 'invalid', '1'):
        plan += [('invalid-' + value, ['set-option', '-s', OPTION, value], None, True),
                 ('unchanged-' + value, ['show-options', '-sv', OPTION], 'auto\n', False)]
    return plan


def case_plan(case):
    label, mode, neighbour, _, _ = case
    mode_argv = ['set-option', '-s', OPTION, mode] if mode else ['set-option', '-su', OPTION]
    # Reset is measured after an explicit off mutation, not an already-auto value.
    plan = [('prepare-off', ['set-option', '-s', OPTION, 'off'], '', False)] if mode is None else []
    return plan + [('mode', mode_argv, '', False),
        ('value', ['show-options', '-sv', OPTION], (mode or 'auto') + '\n', False),
        ('neighbour', ['set-option', '-s', 'set-clipboard', neighbour], '', False)]


def consumer(case):
    label = case[0]
    payload = 'EXT-' + label + ' é'
    encoded = base64.b64encode(payload.encode()).decode()
    code = ('import os,time; os.write(1,' + repr(
        ('\x1b]52;c;' + encoded + '\x07\x1b]2;seen-' + label + '\x07').encode()) + '); time.sleep(240)')
    return payload, code, ['new-window', '-d', '-t', 'bank:', '-n', 'effect',
                           'exec ' + shlex.join(['/usr/bin/python3', '-c', code])]


def buffer_command(case):
    payload, _, _ = consumer(case)
    return (['save-buffer', '-'], payload) if case[4] else (['list-buffers', '-F', '#{buffer_sample}'], '')


def verify(record):
    native.require(record['domain'] == 'rmux' and record['option_id'] == 'named:' + OPTION,
                   'extension domain/identity')
    native.require(record['cases'] and [x['name'] for x in record['cases']] == [x[0] for x in CASES],
                   'extension scenario population')
    commands = {x['role']: x for x in record['commands']}
    native.require(len(commands) == len(record['commands']), 'duplicate extension command')
    def command(role, argv, stdout=None, error=False):
        observed = commands[role]
        native.require(observed['argv'] == [record['binary']['path'], '-N', '-S',
                       record['endpoint']['path'], *argv], 'extension command binding: ' + role)
        native.require(type(observed['exit_code']) is int and
                       (observed['exit_code'] != 0 if error else observed['exit_code'] == 0), 'extension exit: ' + role)
        for channel in ('stdout', 'stderr'):
            native.require(hashlib.sha256(observed[channel].encode()).hexdigest() == observed[channel + '_sha256'],
                           'extension output digest')
        if stdout is not None:
            native.require(observed['stdout'] == stdout, 'extension value/effect: ' + role)
        if not error:
            native.require(observed['stderr'] == '', 'extension unexpected stderr')
    for role, argv, stdout, error in mutation_plan():
        command(role, argv, stdout, error)
    for spec, observed in zip(CASES, record['cases']):
        label, _, _, writes, buffer = spec
        for role, argv, stdout, error in case_plan(spec):
            command(label + '-' + role, argv, stdout, error)
        payload, _, argv = consumer(spec)
        command(label + '-osc52', argv, '')
        command(label + '-parsed', ['display-message', '-p', '-t', 'bank:effect', '#{pane_title}'], 'seen-' + label + '\n')
        command(label + '-buffers', *buffer_command(spec))
        native.require(observed['seed'] == 'SEED-' + label and observed['clipboard'] ==
                       (payload if writes else observed['seed']), 'extension native clipboard effect: ' + label)
        native.require(observed['reads'] and all(x['exit_code'] == 0 and x['stderr'] == ''
                       and x['argv'] == ['/usr/bin/wl-paste', '--no-newline'] for x in observed['reads'])
                       and observed['reads'][-1]['stdout'] == observed['clipboard'], 'extension clipboard reader')
    native.require(record['closure']['status'] == 'PASS', 'extension native closure')
    return {'domain': 'rmux', 'option_id': 'named:' + OPTION, 'scenarios': len(CASES), 'status': 'PASS'}


def execute(contract, output):
    native.require(sys.platform == 'linux', 'extension requires native Linux seat')
    registry = bank.load(contract['registry']['path'])
    bank.inventory_gate(registry, contract)
    native.require(bank.option_domains(registry)['rmux'] == [OPTION], 'extension population')
    for reference in (*contract['artifacts'], contract['registry'], contract['native_binaries']['candidate'], contract['python']):
        bank.authenticate(reference)
    output.mkdir()
    runner = None
    with private_seat(output / 'seat') as seat:
        root = output / 'native'
        root.mkdir()
        local = copy.deepcopy(contract)
        local['default_recipe']['kind'] = 'rmux-application-clipboard-v1'
        runner = native.Run(local, 'candidate', root)
        runner.env.update(seat.env)
        runner.record.update(environment=dict(runner.env), domain='rmux', option_id='named:' + OPTION, cases=[])
        def command(role, argv, stdout=None, error=False):
            out, _ = runner.command(role, argv, check=not error)
            observed = runner.record['commands'][-1]
            native.require((observed['exit_code'] != 0 if error else observed['exit_code'] == 0), 'extension command exit')
            if stdout is not None:
                native.require(out == stdout, 'extension value/effect: ' + role)
            return out
        try:
            runner.start_server()
            runner.start_pane()
            for step in mutation_plan():
                command(*step)
            for case in CASES:
                label, _, _, writes, _ = case
                for role, argv, stdout, error in case_plan(case):
                    command(label + '-' + role, argv, stdout, error)
                names = command(label + '-buffer-inventory', ['list-buffers', '-F', '#{buffer_name}'])
                for index, name in enumerate(names.splitlines()):
                    command(label + '-clear-' + str(index), ['delete-buffer', '-b', name], '')
                seed = seat.seed('SEED-' + label)
                payload, code, argv = consumer(case)
                command(label + '-osc52', argv, '')
                pid = int(command(label + '-pid', ['display-message', '-p', '-t', 'bank:effect', '#{pane_pid}']).strip())
                runner.hold('consumer-' + label, pid, bank.sha('/usr/bin/python3'))
                native.require(runner.record['processes']['consumer-' + label]['argv'] == ['/usr/bin/python3', '-c', code],
                               'OSC52 producer identity')
                runner.wait(lambda: command(label + '-title-poll-' + str(len(runner.record['commands'])),
                    ['display-message', '-p', '-t', 'bank:effect', '#{pane_title}']) == 'seen-' + label + '\n')
                command(label + '-parsed', ['display-message', '-p', '-t', 'bank:effect', '#{pane_title}'], 'seen-' + label + '\n')
                read_begin = len(seat.records)
                if writes:
                    runner.wait(lambda: seat.read() == payload)
                else:
                    time.sleep(.4)
                clipboard = seat.read()
                command(label + '-buffers', buffer_command(case)[0])
                runner.record['cases'].append(dict(name=label, seed='SEED-' + label,
                    clipboard=clipboard, reads=seat.records[read_begin:]))
                command(label + '-close', ['kill-window', '-t', 'bank:effect'], '')
                seat.stop(seed)
            # Replacing the selection releases the last backend's clipboard owner.
            seed = seat.seed('EXT-CLOSED')
            seat.stop(seed)
        except Exception as error:
            runner.record['error'] = str(error)
            raise
        finally:
            runner.cleanup()
            runner.record.update(ended=native.now(), elapsed_seconds=time.monotonic()-runner.start)
            bank.save(output / 'RESULT.json', runner.record)
    result = verify(runner.record)
    bank.save(output / 'ACCEPTANCE.json', result)
    return result
