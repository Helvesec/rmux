"""Run default Rust unit/integration tests, excluding explicitly ignored entrypoints.

Ignored oracles have separate exact scenarios. List and execute the same default
population; refuse filters that would also remove an ordinary test.
"""
from collections import Counter
from pathlib import Path
import re
import shutil
import subprocess
import sys


def listing(prefix, flags):
    result = subprocess.run([*prefix, *flags, '--list'], capture_output=True, text=True)
    sys.stderr.write(result.stderr)
    if result.returncode:
        raise ValueError('qualification libtest listing failed')
    return Counter(re.findall(r'^(.+): test$', result.stdout, re.MULTILINE))


def default_selection(prefix, flags):
    if any(flag in flags for flag in ('--ignored', '--include-ignored', '--list')):
        raise ValueError('default qualification requires the ordinary test selection')
    if '--show-output' not in flags:
        flags = [*flags, '--show-output']
    complete = listing(prefix, flags)
    ignored = listing(prefix, [*flags, '--ignored'])
    if ignored - complete:
        raise ValueError('ignored population is outside the complete selection')
    expected = complete - ignored
    selected = [*flags, *(arg for name in sorted(ignored) for arg in ('--skip', name))]
    # --skip matches substrings across every binary. A collision with an
    # ordinary test must fail closed rather than silently narrow coverage.
    if listing(prefix, selected) != expected:
        raise ValueError('ignored test filter also removes an ordinary test')
    return selected, expected


def reject_skips(text):
    if re.search(r'(?im)^\s*skip(?:ped|ping)?\b|\bskipped=[1-9]|\b[1-9][0-9]* ignored\b', text):
        raise ValueError('skip is not qualification PASS')


def qualification_output(text):
    """Read only outer libtest reports; parent-owned subprocesses stay in raw logs.

    --show-output ends each outer report with the harness's actual success
    names. Nested children may interleave with a parent's progress line, so
    progress-line regexes alone cannot account for the executed population.
    """
    depth, frame, reports = 0, [], []
    captured = child_started = False
    for line in text.splitlines():
        # Between the two successes headers, --show-output replays captured
        # stdout. A panic diagnostic can quote a child with multiple summaries.
        # These are not live harnesses. Still reject explicit skip diagnostics.
        if depth == 1 and line == 'successes:':
            captured = False
        elif depth == 1 and re.fullmatch(r'---- .+ stdout ----', line) and 'successes:' in frame:
            captured = True
            child_started = False
        running = re.fullmatch(r'running \d+ tests?', line)
        summary = re.match(
            r'test result: (ok|FAILED)\. (\d+) passed; (\d+) failed; (\d+) ignored;', line)
        if captured:
            if running:
                child_started = True
            reject_skips(line[summary.end():] if child_started and summary else line)
            continue
        reject_skips(line)
        if running:
            if depth == 0:
                frame = []
            depth += 1
        if depth:
            frame.append(line)
        if summary:
            if not depth:
                raise ValueError('unmatched libtest result')
            depth -= 1
            if depth:
                continue
            status, passed, failed, ignored = summary.groups()
            passed = int(passed)
            headers = [i for i, row in enumerate(frame[:-1]) if row == 'successes:']
            names = []
            if passed:
                if not headers:
                    raise ValueError('libtest success inventory requires --show-output')
                for row in frame[headers[-1] + 1:-1]:
                    if row:
                        if not row.startswith('    ') or not row.strip():
                            raise ValueError('malformed libtest success inventory')
                        names.append(row[4:])
            if len(names) != passed:
                raise ValueError('libtest success inventory differs from passed count')
            reports.extend('test ' + name + ' ... ok' for name in names)
            reports.append(f'test result: {status}. {passed} passed; {failed} failed; {ignored} ignored;')
    if depth or not reports:
        raise ValueError('incomplete outer libtest reports')
    return '\n'.join(reports)


def main(argv=None):
    args = list(sys.argv[1:] if argv is None else argv)
    try:
        separator = args.index('--')
        program, flags = args[:separator], args[separator + 1:]
        if not program:
            raise ValueError('qualification test command required')
        # Cargo forwards libtest arguments after --; direct libtest fixtures
        # take those arguments directly and exercise the same selection code.
        cargo = Path(program[0]).stem in ('cargo', 'cargo.exe')
        if cargo and program[1:2] != ['test']:
            raise ValueError('qualification requires cargo test')
        if not cargo and len(program) != 1:
            raise ValueError('qualification requires Cargo or one native libtest')
        executable = shutil.which(program[0])
        if not executable:
            raise ValueError('qualification test executable unavailable')
        # Keep the Cargo proxy name: rustup dispatch depends on argv[0].
        program[0] = str(Path(executable).absolute())
        prefix = [*program, *(['--'] if cargo else [])]
        list_only = flags[-1:] == ['--list']
        if list_only:
            flags.pop()
        selected, population = default_selection(prefix, flags)
        if list_only:
            for name, count in sorted(population.items()):
                for _ in range(count):
                    print(name + ': test')
            print(f'\n{sum(population.values())} tests, 0 benchmarks')
            return 0
        result = subprocess.call([*prefix, *selected])
        return result if result >= 0 else 128 - result
    except (OSError, ValueError) as error:
        print('qualification tests: ' + str(error), file=sys.stderr)
        return 2


if __name__ == '__main__':
    raise SystemExit(main())
