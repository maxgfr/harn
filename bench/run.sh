#!/usr/bin/env bash
set -euo pipefail
cd "$(dirname "$0")"
if [[ $# != 3 ]]; then
  echo "Usage: $0 <config> <task> <rep>" >&2
  exit 2
fi
exec python3 -B scripts/runner.py run "$@"
