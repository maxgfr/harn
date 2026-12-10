#!/usr/bin/env bash
set -euo pipefail
python3 -B - "$2" <<'PY'
from pathlib import Path
import re
import sys

answer = Path(sys.argv[1]).read_text().strip()
assert len(answer.splitlines()) == 1, "answer must be one line"
numbers = re.findall(r'(?<![\w.])[-+]?\d+(?:\.\d+)?', answer)
# The stated answer is the first number; later numbers may describe overridden sources.
assert numbers and float(numbers[0]) == 27.0, "incorrect timeout"
assert re.search(r'\bSYNC_WAIT\b', answer), "identify the winning environment variable"
# Reject answers that merely name the alias while asserting another source wins.
assert not re.search(r'\b(?:config(?:uration)?(?: file)?|default|MIRROR_TIMEOUT|CLI(?: flag)?)\s+(?:wins|takes precedence|overrides)\b', answer, re.I)
PY
