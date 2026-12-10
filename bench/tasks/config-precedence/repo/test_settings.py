from pathlib import Path
import tempfile
import unittest

from mirror.settings import load_settings


class SettingsTests(unittest.TestCase):
    def test_precedence(self):
        with tempfile.TemporaryDirectory() as directory:
            path = Path(directory) / "mirror.ini"
            self.assertEqual(load_settings(path, environ={}).timeout, 15)
            path.write_text("[sync]\ntimeout = 51\n")
            self.assertEqual(load_settings(path, environ={}).timeout, 51)
            self.assertEqual(load_settings(path, environ={"SYNC_WAIT": "67"}).timeout, 67)
            env = {"SYNC_WAIT": "67", "MIRROR_TIMEOUT": "80"}
            self.assertEqual(load_settings(path, environ=env).timeout, 80)
            self.assertEqual(load_settings(path, 11, env).timeout, 11)
