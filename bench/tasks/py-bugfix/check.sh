#!/usr/bin/env bash
set -euo pipefail
cd "$1"
python3 -B -m unittest discover
python3 -B - <<'PY'
from pagination import paginate
for n in range(20):
    for size in (1, 2, 3, 5, 8):
        data = list(range(n))
        pages = (n + size - 1) // size
        for number in range(1, pages + 3):
            p = paginate(data, number, size)
            start = (number - 1) * size
            assert p.items == data[start:start + size], (n, size, number, p)
            assert (p.total_items, p.total_pages, p.number, p.page_size) == (n, pages, number, size)
            assert p.has_next == (number < pages)
            assert p.has_previous == (number > 1 and pages > 0)
for number, size in ((0, 1), (1, 0), (-2, 4), (2, -1)):
    try:
        paginate([], number, size)
    except ValueError:
        pass
    else:
        raise AssertionError("expected ValueError")
PY
