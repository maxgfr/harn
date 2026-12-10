"""Count words in a text file."""

import argparse
from collections import Counter
from pathlib import Path
import re


def words(text):
    """Return case-insensitive words: contiguous ASCII letters and digits."""
    return re.findall(r"[a-z0-9]+", text.lower())


def main(argv=None):
    parser = argparse.ArgumentParser(description=__doc__)
    parser.add_argument("path", type=Path, help="text file to read")
    parser.add_argument("--top", type=int, metavar="N", help="show the N most frequent words")
    args = parser.parse_args(argv)
    if args.top is not None and args.top <= 0:
        parser.error("--top must be positive")
    tokens = words(args.path.read_text(encoding="utf-8"))
    if args.top is None:
        print(len(tokens))
    else:
        ranked = sorted(Counter(tokens).items(), key=lambda item: (-item[1], item[0]))
        for word, count in ranked[:args.top]:
            print(word, count)


if __name__ == "__main__":
    main()
