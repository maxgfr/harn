#!/usr/bin/env bash
set -euo pipefail
cd "$1"
python3 -B - <<'PY'
from durations import parse_duration
valid = {
    "1h30m": 5400, "45s": 45, "2d": 172800,
    "1h 5m 10s": 3910, " 2d\t3h\n4s ": 183604,
    "000m0s": 0, "90m": 5400, "0s": 0,
}
for value, expected in valid.items():
    actual = parse_duration(value)
    assert type(actual) is int and actual == expected, (value, actual)
for value in ("", "  ", "1m2h", "1h2h", "-1s", "1.5h", "3w", "1 h", "2s!", "１２s", "2"):
    try:
        parse_duration(value)
    except ValueError:
        pass
    else:
        raise AssertionError(f"accepted invalid duration: {value!r}")
PY
