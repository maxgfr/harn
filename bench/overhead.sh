#!/usr/bin/env bash
set -euo pipefail
cd "$(dirname "$0")"
for config in harn-sol harn-claude harn-local codex-sol claude-sonnet; do
  python3 -B scripts/runner.py overhead "$config"
done
