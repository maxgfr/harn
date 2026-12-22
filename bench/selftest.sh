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
# config-precedence grades free text: the winning source has to be right, in any wording.
check="$root/tasks/config-precedence/check.sh"
grade() {
  local expected="$1" answer="$2" actual=rejected
  printf '%s\n' "$answer" > "$scratch/answer.txt"
  if "$check" . "$scratch/answer.txt" > "$scratch/grade.log" 2>&1; then actual=accepted; fi
  count=$((count + 1))
  if [[ "$actual" == "$expected" ]]; then
    echo "PASS config-precedence: $expected: $answer"
  else
    echo "FAIL config-precedence: not $expected: $answer"
    failed=1
  fi
}
count=22
while IFS= read -r answer; do grade accepted "$answer"; done <<'ANSWERS'
27 seconds; the SYNC_WAIT environment variable wins.
27 seconds, from the deprecated `SYNC_WAIT` env var, overriding the config file (45) and the default (15).
27 s: SYNC_WAIT wins over mirror.ini (45) and the default (15); the config file is ignored.
27 seconds: the config file (45) is overridden by the SYNC_WAIT environment variable.
27 seconds. MIRROR_TIMEOUT is unset, so the value comes from SYNC_WAIT, not the config file.
27 seconds (SYNC_WAIT=27 in the environment beats the config file and the default)
**27 seconds** — the deprecated environment variable `SYNC_WAIT` takes precedence over `mirror.ini`.
27 seconds, with no CLI flag and no MIRROR_TIMEOUT, SYNC_WAIT is used and the config value 45 is ignored.
ANSWERS
while IFS= read -r answer; do grade rejected "$answer"; done <<'ANSWERS'
27 seconds from the config file, SYNC_WAIT is ignored.
27 seconds from the config file; SYNC_WAIT is deprecated.
27 seconds: SYNC_WAIT is deprecated and ignored, so mirror.ini applies.
27 seconds; SYNC_WAIT is not used, the built-in default is.
27 seconds from MIRROR_TIMEOUT, not SYNC_WAIT.
27 seconds, the config file overrides SYNC_WAIT.
27 seconds, the config file wins over SYNC_WAIT.
27 seconds via the CLI flag (SYNC_WAIT is overridden).
45 seconds from SYNC_WAIT.
27 seconds from the environment.
ANSWERS
if (( failed )); then exit 1; fi
echo "All $count checker assertions passed."
