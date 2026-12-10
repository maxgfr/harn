from pathlib import Path
import subprocess
import sys
import tempfile
import unittest

SCRIPT = Path(__file__).with_name("wc.py")


class WordCountTests(unittest.TestCase):
    def run_cli(self, content, *args):
        with tempfile.TemporaryDirectory() as directory:
            path = Path(directory) / "sample.txt"
            path.write_text(content, encoding="utf-8")
            return subprocess.run(
                [sys.executable, str(SCRIPT), str(path), *args],
                capture_output=True, text=True,
            )

    def test_default_count(self):
        result = self.run_cli("One, TWO two. 123")
        self.assertEqual(result.returncode, 0)
        self.assertEqual(result.stdout, "4\n")

    def test_top_words(self):
        result = self.run_cli("B a B a c", "--top", "2")
        self.assertEqual(result.returncode, 0)
        self.assertEqual(result.stdout, "a 2\nb 2\n")

    def test_empty_file(self):
        result = self.run_cli("")
        self.assertEqual(result.returncode, 0)
        self.assertEqual(result.stdout, "0\n")


if __name__ == "__main__":
    unittest.main()
