"""Synthetic guards for the RMUX extension recipe; no native credit."""
import copy
import hashlib
import unittest

import options_bank_linux_clipboard as clipboard


def fixture():
    record = dict(domain='rmux', option_id='named:application-clipboard',
                  binary={'path': '/fixture/rmux'}, endpoint={'path': '/private/socket'},
                  commands=[], cases=[], closure={'status': 'PASS'})
    def add(role, argv, stdout, error=False):
        command = dict(role=role, argv=['/fixture/rmux', '-N', '-S', '/private/socket', *argv],
                       exit_code=1 if error else 0, stdout=stdout or '', stderr='invalid' if error else '')
        for channel in ('stdout', 'stderr'):
            command[channel + '_sha256'] = hashlib.sha256(command[channel].encode()).hexdigest()
        record['commands'].append(command)
    for step in clipboard.mutation_plan():
        add(*step)
    for case in clipboard.CASES:
        label, _, _, writes, buffer = case
        for role, argv, stdout, error in clipboard.case_plan(case):
            add(label + '-' + role, argv, stdout, error)
        payload, _, argv = clipboard.consumer(case)
        add(label + '-osc52', argv, '')
        add(label + '-parsed', ['display-message', '-p', '-t', 'bank:effect', '#{pane_title}'], 'seen-' + label + '\n')
        add(label + '-buffers', *clipboard.buffer_command(case))
        observed = payload if writes else 'SEED-' + label
        record['cases'].append(dict(name=label, seed='SEED-' + label, clipboard=observed,
            reads=[dict(argv=['/usr/bin/wl-paste', '--no-newline'], exit_code=0, stdout=observed, stderr='')]))
    return record


class ClipboardRecipe(unittest.TestCase):
    def test_complete_recipe_and_each_neighbor_rejection(self):
        record = fixture()
        self.assertEqual(clipboard.verify(record)['scenarios'], 5)
        for defect in ('domain', 'omission', 'off-writes', 'external-writes', 'disabled-writes',
                       'reset-no-write', 'failed-reader', 'fake-reader', 'reset-missing',
                       'invalid-accepted', 'buffer-mutated', 'wrong-socket', 'digest', 'cleanup'):
            broken = copy.deepcopy(record)
            if defect == 'domain':
                broken['domain'] = 'tmux153'
            elif defect == 'omission':
                broken['cases'].pop()
            elif defect.endswith('-writes'):
                label = defect.removesuffix('-writes')
                next(x for x in broken['cases'] if x['name'] == label)['clipboard'] = 'leaked'
            elif defect == 'reset-no-write':
                broken['cases'][-1]['clipboard'] = 'SEED-reset'
            elif defect in ('failed-reader', 'fake-reader'):
                reader = broken['cases'][0]['reads'][0]
                reader['exit_code' if defect == 'failed-reader' else 'stdout'] = 1 if defect == 'failed-reader' else 'forged'
            elif defect == 'reset-missing':
                next(x for x in broken['commands'] if x['role'] == 'reset-mode')['argv'][-3:] = ['-s', 'application-clipboard', 'auto']
            elif defect == 'invalid-accepted':
                next(x for x in broken['commands'] if x['role'] == 'invalid-on')['exit_code'] = 0
            elif defect == 'buffer-mutated':
                command = next(x for x in broken['commands'] if x['role'] == 'off-buffers')
                command['stdout'] = ''
                command['stdout_sha256'] = hashlib.sha256(b'').hexdigest()
            elif defect == 'wrong-socket':
                broken['commands'][0]['argv'][3] = '/foreign'
            elif defect == 'digest':
                broken['commands'][0]['stdout_sha256'] = '0' * 64
            else:
                broken['closure']['status'] = 'FAIL'
            with self.subTest(defect=defect), self.assertRaises((RuntimeError, KeyError)):
                clipboard.verify(broken)


if __name__ == '__main__':
    unittest.main()
