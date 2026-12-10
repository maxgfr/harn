"""Count words in a text file."""

import argparse
from pathlib import Path
import re


def words(text):
    """Return case-insensitive words: contiguous ASCII letters and digits."""
    return re.findall(r"[a-z0-9]+", text.lower())


def main(argv=None):
    parser = argparse.ArgumentParser(description=__doc__)
    parser.add_argument("path", type=Path, help="text file to read")
    args = parser.parse_args(argv)
    tokens = words(args.path.read_text(encoding="utf-8"))
    print(len(tokens))


if __name__ == "__main__":
    main()
