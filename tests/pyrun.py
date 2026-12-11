"""Проверки Python для tests/run.mjs: unittest по tests/test_*.py с выводом как у -v, и каждая проверка — строка JSON
в файл: имя, файл, время, итог (ok | fail | skip), первая строка ошибки.

    python tests/pyrun.py ВЫХОД.jsonl          (сам по себе не запускается: только из tests/run.mjs)
"""
import json
import os
import sys
import time
import unittest

ROOT = os.path.dirname(os.path.dirname(os.path.abspath(__file__)))


def first_line(err) -> str:
    """Первая строка ошибки: err — (тип, значение, traceback) из unittest."""
    if not err:
        return 'упала'
    value = err[1]
    text = f'{type(value).__name__}: {value}' if value is not None else str(err[0])
    return next((l for l in text.splitlines() if l.strip()), 'упала')


class Result(unittest.TextTestResult):
    def __init__(self, *args, **kwargs):
        super().__init__(*args, **kwargs)
        self.rows, self._t0 = [], {}

    def startTest(self, test):
        self._t0[test.id()] = time.perf_counter()
        super().startTest(test)

    def _row(self, test, status, err=None):
        t0 = self._t0.pop(test.id(), None)
        mod = sys.modules.get(getattr(test, '__module__', ''), None)
        src = getattr(mod, '__file__', None)
        parts = test.id().split('.')
        self.rows.append({
            'name': ' › '.join(parts[-2:]) if src else test.id(),
            'file': os.path.relpath(src, ROOT).replace('\\', '/') if src else None,
            'ms': round((time.perf_counter() - t0) * 1000) if t0 else 0,
            'status': status,
            'detail': first_line(err) if status == 'fail' else None,
        })

    def addSuccess(self, test):
        super().addSuccess(test)
        self._row(test, 'ok')

    def addFailure(self, test, err):
        super().addFailure(test, err)
        self._row(test, 'fail', err)

    def addError(self, test, err):
        super().addError(test, err)
        self._row(test, 'fail', err)

    def addSkip(self, test, reason):
        super().addSkip(test, reason)
        self._row(test, 'skip')

    def addExpectedFailure(self, test, err):
        super().addExpectedFailure(test, err)
        self._row(test, 'ok')

    def addUnexpectedSuccess(self, test):
        super().addUnexpectedSuccess(test)
        self._row(test, 'fail', (AssertionError, AssertionError('прошла, хотя ждали падения'), None))


def main() -> int:
    if os.environ.get('DEVSTAT_RUN') != 'tests':
        print('проверки запускаются только через npm test (tests/run.mjs)', file=sys.stderr)
        return 2
    tests = os.path.join(ROOT, 'tests')
    suite = unittest.defaultTestLoader.discover(tests, pattern='test_*.py', top_level_dir=tests)
    res = unittest.TextTestRunner(verbosity=2, resultclass=Result, stream=sys.stderr).run(suite)
    with open(sys.argv[1], 'w', encoding='utf-8') as f:
        for r in res.rows:
            f.write(json.dumps(r, ensure_ascii=False) + '\n')
    return 0 if res.wasSuccessful() else 1


if __name__ == '__main__':
    sys.exit(main())
