"""Run with python -m unittest discover -s tests/ci -p test_bench_native_application.py."""
import unittest
from unittest.mock import patch
from pathlib import Path
import sys

sys.path.insert(0, str(Path(__file__).resolve().parents[2] / "tools"))
from bench_native_application import finish, SLICE


class FakeSession:
    def __init__(self, replies):
        self.replies = iter(replies)
        self.commands = []

    def send(self, command):
        self.commands.append(command)
        return next(self.replies)


def reply(status, ok=True):
    return {'ok': ok, 'status': status}


class BenchmarkInputTests(unittest.TestCase):
    def test_auto_key_excludes_injection_and_snapshot(self):
        session = FakeSession([reply('waiting_input'), reply('running'),
                               reply('exit'), reply('exit')])
        with patch('bench_native_application.time.perf_counter',
                   side_effect=[0, 2, 100, 103]):
            elapsed, result, keys = finish(session, 3, True)
        self.assertEqual((elapsed, result['status'], keys), (5, 'exit', 1))
        self.assertEqual(session.commands, [SLICE, 'key 13 28', SLICE, 'snapshot'])

    def test_default_does_not_inject(self):
        session = FakeSession([reply('waiting_input'), reply('waiting_input')])
        _, result, keys = finish(session, 3)
        self.assertEqual((result['status'], keys), ('waiting_input', 0))
        self.assertEqual(session.commands, [SLICE, 'snapshot'])

    def test_key_limit(self):
        session = FakeSession([reply('waiting_input'), reply('running'),
                               reply('waiting_input')])
        with self.assertRaisesRegex(RuntimeError, 'automatic key limit'):
            finish(session, 3, True)
        self.assertEqual(session.commands.count('key 13 28'), 1)

    def test_rejected_key(self):
        session = FakeSession([reply('waiting_input'), reply('waiting_input', False)])
        with self.assertRaisesRegex(RuntimeError, 'automatic key rejected'):
            finish(session, 3, True)

    def test_no_wait(self):
        session = FakeSession([reply('exit'), reply('exit')])
        _, result, keys = finish(session, 3, True)
        self.assertEqual((result['status'], keys), ('exit', 0))


if __name__ == '__main__':
    unittest.main()
