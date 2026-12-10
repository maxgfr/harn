#!/usr/bin/env bash
set -euo pipefail
cd "$1"
python3 -B - <<'PY'
from pathlib import Path
import re
identifier = re.compile(rb'(?<![A-Za-z0-9_$])getUser(?![A-Za-z0-9_$])')
for path in Path(".").rglob("*"):
    if path.is_file():
        assert not identifier.search(path.read_bytes()), f"old identifier in {path}"
PY
node test.mjs
node --input-type=module - <<'JS'
import assert from 'node:assert/strict';
import { fetchUser } from './users.mjs';
assert.deepEqual(fetchUser(1), {id: 1, name: 'Ada', active: true, role: 'admin'});
assert.equal(fetchUser(999), null);
assert.equal(fetchUser('1'), null);
const copy = fetchUser(2);
copy.name = 'Changed';
assert.equal(fetchUser(2).name, 'Lin');
JS
