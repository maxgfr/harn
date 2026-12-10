#!/usr/bin/env bash
set -euo pipefail
base="$(cd "$(dirname "$0")" && pwd)"
cd "$1"
node test.mjs
# Hash each complete generated function, including signature and whitespace.
python3 -B - "$base/function-hashes.json" <<'PY'
import hashlib
import json
from pathlib import Path
import re
import sys

expected = json.loads(Path(sys.argv[1]).read_text())
source = Path("catalog.mjs").read_bytes()
blocks = re.findall(rb'^(?:export )?(function (\w+)\([^\n]*\) \{\n.*?^\}\n)',
                    source, re.M | re.S)
names = [name.decode() for _, name in blocks]
assert len(names) == len(expected) and set(names) == set(expected), "function set changed"
target = "quote_0237"
for block, raw_name in blocks:
    name = raw_name.decode()
    digest = hashlib.sha256(block).hexdigest()
    if name == target:
        assert digest != expected[name], "target function unchanged"
    else:
        assert digest == expected[name], f"unrelated function changed: {name}"
PY
# Exercise the actual internal function as well as the public alias.
probe="$(mktemp .catalog-check.XXXXXXXX)"
mv "$probe" "$probe.mjs"
probe="$probe.mjs"
trap 'rm -f "$probe"' EXIT
cat catalog.mjs > "$probe"
printf '\nexport { quote_0237 as __bench_target };\n' >> "$probe"
node --input-type=module - "$probe" <<'JS'
import assert from 'node:assert/strict';
const original = await import('./catalog.mjs');
const probe = await import('./' + process.argv[2]);
assert.deepEqual(Object.keys(original).sort(),
  ['quote_0001', 'quote_0094', 'quote_0300', 'ridgeWholesale'].sort());
assert.equal(typeof original.ridgeWholesale, 'function');
assert.equal(probe.ridgeWholesale, probe.__bench_target, 'export the existing rule');

for (const fn of [original.ridgeWholesale, probe.__bench_target]) {
  for (const quantity of [0, 1, 39, 39.5, 40, 40.5, 41, 85]) {
    for (const market of ['ridge', 'harbor', 'RIDGE', 'valley']) {
      for (const price of [0, 1, 2.75, 19.99]) {
        const subtotal = quantity * price;
        const discounted = market === 'ridge' && quantity >= 40;
        const expected = Math.round((subtotal * (discounted ? 0.91 : 1) + 6) * 100) / 100;
        assert.equal(fn(quantity, price, market), expected);
      }
    }
  }
}
assert.equal(typeof original.quote_0001, 'function');
assert.equal(typeof original.quote_0094, 'function');
assert.equal(typeof original.quote_0300, 'function');
JS
