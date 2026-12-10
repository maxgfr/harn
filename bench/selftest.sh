#!/usr/bin/env bash
set -euo pipefail
cd "$(dirname "$0")"
root="$PWD"
scratch="$(mktemp -d "$root/.selftest.XXXXXXXX")"
trap 'rm -rf "$scratch"' EXIT
export TMPDIR="$scratch"
export PYTHONDONTWRITEBYTECODE=1
failed=0
for task in py-bugfix py-feature js-refactor rust-fix repo-qa multi-step \
  misdirected-bug config-precedence thread-race rust-trait-feature big-file-edit; do
  base="$root/tasks/$task"
  mkdir -p "$scratch/$task"/{original,reference}
  cp -R "$base/repo/." "$scratch/$task/original/"
  if [[ "$task" == repo-qa || "$task" == config-precedence ]]; then
    cp -R "$base/repo/." "$scratch/$task/reference/"
    cp "$base/solution/answer.txt" "$scratch/$task/answer.txt"
  else
    cp -R "$base/solution/." "$scratch/$task/reference/"
    : > "$scratch/$task/answer.txt"
  fi
  : > "$scratch/$task/empty.txt"
  if "$base/check.sh" "$scratch/$task/original" "$scratch/$task/empty.txt" > "$scratch/original.log" 2>&1; then
    echo "FAIL $task: untouched repo accepted"
    failed=1
  else
    echo "PASS $task: untouched repo rejected"
  fi
  if "$base/check.sh" "$scratch/$task/reference" "$scratch/$task/answer.txt" > "$scratch/reference.log" 2>&1; then
    echo "PASS $task: reference accepted"
  else
    echo "FAIL $task: reference rejected"
    cat "$scratch/reference.log"
    failed=1
  fi
done
if (( failed )); then exit 1; fi
echo "All 22 checker assertions passed."
