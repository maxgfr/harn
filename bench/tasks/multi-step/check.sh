#!/usr/bin/env bash
set -euo pipefail
cd "$1"
python3 -B -m unittest discover
python3 -B - <<'PY'
import ast
from pathlib import Path
import subprocess
import sys
import tempfile

assert "--top" in Path("README.md").read_text()
new_test = False
original_names = {"test_default_count", "test_empty_file"}
# Discoverable test modules only; a new method, not a renamed CLI function.
for path in Path(".").rglob("test*.py"):
    tree = ast.parse(path.read_text())
    for node in ast.walk(tree):
        if (isinstance(node, (ast.FunctionDef, ast.AsyncFunctionDef))
                and node.name.startswith("test") and node.name not in original_names):
            if any(isinstance(item, ast.Constant) and isinstance(item.value, str)
                   and "--top" in item.value for item in ast.walk(node)):
                new_test = True
assert new_test, "no test method references --top"

def run(text, *options):
    with tempfile.TemporaryDirectory(dir=".") as directory:
        path = Path(directory) / "input.txt"
        path.write_text(text, encoding="utf-8")
        return subprocess.run([sys.executable, "-B", "wc.py", str(path), *options],
                              text=True, capture_output=True)

for text, opts, expected in [
    ("B b A a c 12", ("--top", "2"), "a 2\nb 2\n"),
    ("Car car CAR bike bike train", ("--top", "1"), "car 3\n"),
    ("Z a 9", ("--top", "9"), "9 1\na 1\nz 1\n"),
    ("", ("--top", "3"), ""),
    ("One, TWO two. 123", (), "4\n"),
    ("", (), "0\n"),
]:
    result = run(text, *opts)
    assert result.returncode == 0 and result.stdout == expected, (opts, result)
for invalid in ("0", "-2", "1.5", "abc"):
    result = run("word", "--top", invalid)
    assert result.returncode == 2 and "error" in result.stderr.lower(), result
PY
