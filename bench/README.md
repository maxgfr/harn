# harn coding-agent benchmark

Six baseline and five held-out dependency-free coding tasks, five agent configurations, and an
independent CLI footprint measurement. Run from anywhere; scripts resolve
paths relative to this directory. Requires Bash, Python 3.9+, Node.js (22.19+ for Pi), npm,
Cargo/Rust, Git and macOS (`/usr/bin/time -l` for footprint).

## Usage

First build the release binary from the repository root with `cargo build --release --locked`. Run the commands below from `bench/`.

```sh
./selftest.sh                      # no model calls: 22 checker assertions
./footprint.sh                     # no model calls: install Pi locally if needed
./bench.sh                         # 30 model runs: all configs, baseline tasks, 1 rep
./bench.sh --reps 3 --configs harn-sol,codex-sol --parallel
./bench.sh --tasks py-bugfix,repo-qa --reps 2
./run.sh harn-sol py-bugfix 1       # one model run
./overhead.sh                      # 5 model calls: baseline prompt overhead
python3 report.py                  # generate REPORT.md from available data
```

**Selftest, footprint, and report generation are subscription-free.** The benchmark and
overhead require working agent credentials and the local Ollama model, and
consume subscriptions or inference time. Agents use the specified permissions,
including unrestricted shell/file access; run only in a trusted environment.
The fixture tasks require no dependencies or remote repositories; the hidden checkers and
solutions are not copied into the work directory (this is not a sandbox).

### Tasks and configs

| Task | Goal |
|---|---|
| py-bugfix | Fix Python pagination edge cases |
| py-feature | Implement a documented duration parser |
| js-refactor | Rename a public ES-module function throughout a project |
| rust-fix | Correct RPN operand order in a dependency-free crate |
| repo-qa | Locate the HTTP retry budget and answer in one line |
| multi-step | Implement, document and test a word-frequency CLI option |

The harder held-out tasks are registered with the runner and checked by selftest,
but excluded from the default benchmark batch. Select them explicitly with
`--tasks misdirected-bug,config-precedence,thread-race,rust-trait-feature,big-file-edit`.

| Held-out task | Goal |
|---|---|
| misdirected-bug | Trace a manifest failure through several Python modules |
| config-precedence | Resolve the effective CLI timeout from repository and environment |
| thread-race | Make a shared LRU cache atomic under concurrent access |
| rust-trait-feature | Add generic shape aggregation and exact Display formatting |
| big-file-edit | Make a precise change and export in a 3,006-line JavaScript catalog |

Configs: `harn-sol` (four-tool mode), `harn-sol-freehand`, `harn-claude`, `harn-local`,
`codex-sol`, `claude-sonnet`. See `scripts/runner.py` for the exact command arguments.
Claude resolves to an actual executable on PATH, not a shell alias.

### Reproducibility and outputs

- Each run copies only `tasks/<id>/repo/` into
  `runs/<config>/<task>/<rep>/work/`. Git is initialized and an initial
  fixture commit is made **only** in that throwaway repository, with signing
  disabled for that commit and hooks disabled. No repository is pushed.
- The agent runs with the work directory as its cwd and a 900-second timeout.
  Logs are `out.jsonl`, `err.txt`, `final.txt`, and `check.log` in the
  enclosing run directory. The checker alone determines pass/fail; a
  timed-out or abnormal agent can still pass if its completed work is correct.
- `results.jsonl` has one JSON line per completed check. Completed runs
  (including failures) are skipped on subsequent invocations. To retry one,
  remove its result line while no benchmark is running. Incomplete attempts
  get a fresh work tree. Per-run and append locks prevent concurrent duplicate
  runs and interleaved results.
- `--parallel` runs different configurations concurrently, but tasks and
  repetitions within each configuration sequentially. The published main run
  used this mode. Omit the flag to reduce contention for wall-time comparisons.
- `footprint.json` and `footprint.md` summarize 20 measured launches per
  CLI after 3 warmups. Sizes are apparent file bytes, resolving the executable
  symlink; Codex includes its companion executables, Pi includes all local
  npm dependencies. Shared runtimes, model files and caches are excluded.
  Pi is installed under `pi/` with local npm cache and lockfile.
- `overhead.jsonl` records one baseline prompt per config, with raw logs under
  `overhead-runs/`. Existing baseline rows are skipped.
- `REPORT.md` can be generated even with partial or no benchmark results.

### Metric interpretation

Input tokens include cached reads and cache creation; cached tokens are the
cache-read subset. Harn's own JSON has separate input/cache_read/cache_write
fields; Codex's input already includes cached tokens; Claude's does not.
Unknown metrics are JSON `null`, not estimated. Harn turns count
`turn_end` events (the Claude wrapper emits one aggregate turn); Codex turns
count `turn.completed` events (top-level turns, not internal model calls);
Claude turns are the reported `num_turns`. Harn counts `tool_start` events,
Codex counts unique command_execution/file_change items, and Claude counts
unique assistant tool_use blocks. Claude's native result reports total cost;
wrapped Claude exposes a rounded cost in its turn status when available.
Other costs are unknown. Reported costs are not necessarily subscription charges.

Baseline input uses per-turn usage when exposed; for Codex and wrapped Claude,
a one-turn/no-tool aggregate is the best available approximation. Stream
parsers tolerate malformed/truncated lines; missing numbers remain null.

## Reproduce the published comparison

Build harn with `cargo build --release --locked` in the repository root first.
The runner uses that binary by default. To select a different build, set
`BENCH_HARN` to its absolute path. Install the other measured CLIs on PATH.
Sign in with `harn login chatgpt`, with Codex CLI, and with the official
Claude CLI as the benchmark user. Use a clean account without personal
prompt files, skills or API-key overrides. The runner supplies a temporary
per-attempt harn configuration for delegated Claude so both Sonnet routes
receive `--setting-sources project,local`. Codex receives `--ignore-user-config`.

From this directory, the following commands reproduce the main task selection
and write fresh results to `results.jsonl`. The local LFM3 model is only needed
for the optional local configuration or the all-route overhead probe.

```sh
./bench.sh --parallel --configs harn-sol,codex-sol,harn-claude,claude-sonnet --reps 3 \
  --tasks py-bugfix,py-feature,js-refactor,rust-fix,repo-qa,multi-step,misdirected-bug,config-precedence,thread-race,rust-trait-feature,big-file-edit
python3 -B report.py --results results.jsonl
```

To audit the published numbers without running agents, use
`python3 -B report.py --results results-v3.jsonl --output REPORT.md` and
compare with [REPORT-v3.md](REPORT-v3.md). The summary excludes the ambiguous
repo-qa question, which is still shown in the matrix. The v2 data preserve
the six-task, pre-fix cache baseline. See the [grading notes and interpretation](../BENCHMARKS.md).

`BENCH_RUNS` and `BENCH_RESULTS` select alternative run and result paths.
Use `BENCH_OVERHEAD=overhead-fresh.jsonl ./overhead.sh` for new probes without
overwriting the published results. Read the fresh overhead with
`python3 -B report.py --results results.jsonl --overhead overhead-fresh.jsonl`.
The prompt runs in an empty temporary
directory outside this checkout. `./footprint.sh --harn-only` remeasures the
release build on macOS and retains the other tools' recorded samples.
