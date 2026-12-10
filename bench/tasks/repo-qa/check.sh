#!/usr/bin/env bash
set -euo pipefail
python3 -B - "$2" <<'PY'
from pathlib import Path
import re
import sys
answer = Path(sys.argv[1]).read_text().strip()
assert len(answer.splitlines()) == 1
assert re.search(r'\bRECOVERY_BUDGET\b', answer)
assert re.search(r'\bpolicy\.py\b', answer)
assert re.search(r'\b7\b', answer)
assert not re.search(r'\b3\b', answer), "decoy value"
PY
