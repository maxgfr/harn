#!/usr/bin/env bash
set -euo pipefail
cd "$(dirname "$0")"
if [[ "${1:-}" == --harn-only ]]; then
  exec python3 -B scripts/footprint.py "$@"
fi
mkdir -p pi/.tmp
export TMPDIR="$PWD/pi/.tmp"
if [[ ! -x pi/node_modules/.bin/pi ]]; then
  npm install --prefix ./pi --cache "$PWD/pi/.npm-cache" --no-audit --no-fund --no-update-notifier @earendil-works/pi-coding-agent@1.8.0
fi
exec python3 -B scripts/footprint.py "$@"
