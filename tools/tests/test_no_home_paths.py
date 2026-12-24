"""Committed files never name a machine's home directory.

Receipts, logs and captures record absolute paths such as `/Users/<name>/...`; a
committed copy publishes that account name. Tracked files use repo-relative or
`~` paths instead, including inside `.gz` packets.
"""
import gzip
from pathlib import Path
import re
import subprocess
import unittest

ROOT = Path(__file__).resolve().parents[2]
# The pattern tests below spell out sample home paths.
THIS_FILE = Path(__file__).resolve().relative_to(ROOT).as_posix()
_NAME = rb'[^/\\\s"\'`<>:;,()\[\]{}|*$%]+'
HOME_PATH = re.compile(
    rb'(?:/Users|/home)/(?!(?:runner|Shared)(?!' + _NAME + rb'))' + _NAME
    + rb'|(?i:\b[a-z]:[\\/]+users[\\/]+)(?!(?i:public|default)\b)' + _NAME)


def contents(path):
    data = path.read_bytes()
    if path.suffix == '.gz':
        try:
            return gzip.decompress(data)
        except (OSError, EOFError):
            pass
    return data


def names_home(data):
    return (b'sers' in data or b'SERS' in data or b'/home/' in data) and HOME_PATH.search(data)


class NoHomePathTests(unittest.TestCase):
    def test_tracked_files_name_no_home_directory(self):
        try:
            listed = subprocess.run(['git', 'ls-files', '-z'], cwd=ROOT, capture_output=True,
                                    check=True).stdout
        except (OSError, subprocess.CalledProcessError):
            self.skipTest('not a Git checkout')
        found = []
        for name in filter(None, listed.decode().split('\0')):
            path = ROOT / name
            if name == THIS_FILE or not path.is_file():
                continue
            if match := names_home(contents(path)):
                found.append(f'{name}: {match.group().decode(errors="replace")}')
        self.assertEqual(found, [], 'write repo-relative or ~ paths instead')

    def test_pattern_finds_home_directories_and_skips_placeholders(self):
        for text in (b'/Users/someone/x', b'"/Users/someone"', b'HOME=/home/someone:',
                     b'/home/\xc3\xa9mile/', b'C:\\Users\\someone\\x', b'c:/users/someone'):
            self.assertTrue(names_home(text), text)
        for text in (b'~/Documents/x', b'/Users/<you>/x', b'/home/runner/work', b'/Users/Shared/x',
                     b'C:\\Users\\Public\\x', b'/Users/', b'$HOME/x'):
            self.assertFalse(names_home(text), text)


if __name__ == '__main__':
    unittest.main()
