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
# The answer must present the alias as the winner: naming it is not enough.
other = r'(?:config(?:uration)?|mirror\.ini|MIRROR_TIMEOUT|CLI|command[- ]line|flag|(?:built-in )?default)'
link = r'(?:\s|[`"\'*(])+(?:(?:the|a|an|its|deprecated|environment|env|variable|var|legacy|alias)[\s`"\'*(]+)*'
loses = [
    # SYNC_WAIT ... is ignored, with no other source or winning verb in between.
    r'\bSYNC_WAIT\b(?:(?!\b(?:wins?|overrid(?:es|ing)|beats|takes|used|and|but|so|while|' + other + r')\b)[^.;])*'
    r'\b(?:ignored|overridden|unused|loses?|lost|beaten|shadowed|skipped|no effect|not (?:used|read|applied|set)'
    r'|(?:is|was|does)(?: not|n\'t)(?: the)? (?:win\w*|apply|count|take|used|read|source))\b',
    # ... is ignored after "and" or "but" with SYNC_WAIT still the subject.
    r'\bSYNC_WAIT\b[^.;,]*\bdeprecated,? (?:and|so) (?:is |it is )?(?:therefore |thus )?ignored\b',
    r'\b(?:not|never|rather than|instead of|over|overrid(?:es|ing)|ignor(?:es|ing)|beats|despite|unlike|without)'
    r'(?: from| via| by)?' + link + r'SYNC_WAIT\b',
]
assert not any(re.search(pattern, answer, re.I) for pattern in loses), "SYNC_WAIT is not the winner here"
first = re.search(r'\bSYNC_WAIT\b|\b' + other + r'\b', answer, re.I)
wins = [
    r'\b(?:from|by|via|is|uses|because|since|as)' + link + r'SYNC_WAIT\b',
    r'\bSYNC_WAIT\b[^.;,]*\b(?:wins?|overrides|beats|takes precedence|is used|applies)\b',
]
assert first.group().upper() == "SYNC_WAIT" or any(re.search(pattern, answer, re.I) for pattern in wins), \
    "another source is given as the winner"
# Reject answers that merely name the alias while asserting another source wins.
assert not re.search(r'\b(?:config(?:uration)?(?: file)?|default|MIRROR_TIMEOUT|CLI(?: flag)?)\s+(?:wins|takes precedence|overrides)\b', answer, re.I)
PY
