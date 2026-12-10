#!/usr/bin/env bash
set -euo pipefail
cd "$(dirname "$0")"
reps=1
configs=harn-sol,harn-claude,harn-local,codex-sol,claude-sonnet
tasks=py-bugfix,py-feature,js-refactor,rust-fix,repo-qa,multi-step
parallel=false
usage() {
  echo "Usage: $0 [--reps N] [--configs a,b] [--tasks x,y] [--parallel]"
}
while (( $# )); do
  case "$1" in
    --reps|--configs|--tasks)
      if (( $# < 2 )); then usage >&2; exit 2; fi
      case "$1" in
        --reps) reps="$2";;
        --configs) configs="$2";;
        --tasks) tasks="$2";;
      esac
      shift 2;;
    --parallel) parallel=true; shift;;
    -h|--help) usage; exit 0;;
    *) usage >&2; exit 2;;
  esac
done
if [[ ! "$reps" =~ ^[1-9][0-9]*$ || -z "$configs" || -z "$tasks" ]]; then
  usage >&2; exit 2
fi
IFS=, read -r -a config_list <<< "$configs"
IFS=, read -r -a task_list <<< "$tasks"
# Validate everything before consuming any subscriptions.
for config in "${config_list[@]}"; do
  case "$config" in harn-sol|harn-sol-freehand|harn-claude|harn-local|codex-sol|claude-sonnet) ;; *) echo "Unknown config: $config" >&2; exit 2;; esac
done
for task in "${task_list[@]}"; do
  case "$task" in
    py-bugfix|py-feature|js-refactor|rust-fix|repo-qa|multi-step|misdirected-bug|config-precedence|thread-race|rust-trait-feature|big-file-edit) ;;
    *) echo "Unknown task: $task" >&2; exit 2;;
  esac
done
run_config() {
  local config="$1" task rep
  for task in "${task_list[@]}"; do
    for ((rep=1; rep<=reps; rep++)); do
      ./run.sh "$config" "$task" "$rep" || return $?
    done
  done
}
if "$parallel"; then
  pids=()
  for config in "${config_list[@]}"; do
    run_config "$config" &
    pids+=("$!")
  done
  status=0
  for pid in "${pids[@]}"; do
    wait "$pid" || status=1
  done
  exit "$status"
else
  for config in "${config_list[@]}"; do
    run_config "$config"
  done
fi
