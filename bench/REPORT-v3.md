# Coding agent benchmark

## CLI footprint

| Tool | Version | Installed MiB | Median ms | P90 ms | Peak RSS MiB |
|---|---|---:|---:|---:|---:|
| harn | harn 0.0.0 | 4.05 | 4.3 | 4.7 | 6.05 |
| codex | codex-cli 0.175.0 | 387.30 | 10.5 | 11.1 | 18.08 |
| claude | 2.1.340 (Claude Code) | 295.29 | 11.0 | 11.7 | 24.56 |
| opencode | opencode v2.5.0 | 226.08 | 38.1 | 39.4 | 85.77 |
| pi | 1.8.0 | 119.71 | 110.4 | 213.6 | 119.25 |

Installed size is the apparent file size of the resolved executable and bundled artifacts (or Pi's complete dependency tree). Timing is 20 `--version` launches after 3 warmups; P90 is nearest-rank and RSS is the maximum observed. These are startup measurements, not inference measurements.

## Benchmark results

| Config | Pass rate | Median wall (s) | Median input | Median cached | Median output | Median turns | Median tool calls | Total known USD |
|---|---:|---:|---:|---:|---:|---:|---:|---:|
| harn-sol | 30/30 (100%) | 34.822 | 21,170 | 9,600 | 1,007.5 | 6 | 7 | — |
| harn-claude | 30/30 (100%) | 10.296 | 72,531 | 62,510.5 | 1,149 | 1 | 4 | $1.8500 (30/30 known) |
| harn-local | — | — | — | — | — | — | — | — |
| codex-sol | 30/30 (100%) | 32.376 | 78,519.5 | 70,208 | 962.5 | 1 | 4 | — |
| claude-sonnet | 30/30 (100%) | 9.828 | 81,883 | 71,744 | 921.5 | 4 | 3.5 | $1.8617 (30/30 known) |

Completed runs: **132**. The scored summary excludes the ambiguous repo-qa task. Other attempts, including failures and timeouts, contribute to medians when the metric is available. Missing metrics are omitted from medians. Input includes cache reads and writes; cached is the read subset. Turns and tool-call definitions differ by CLI; costs are reported, not estimated.

## Per-task pass matrix

| Config | py-bugfix | py-feature | js-refactor | rust-fix | repo-qa | multi-step | misdirected-bug | config-precedence | thread-race | rust-trait-feature | big-file-edit |
|---|---:|---:|---:|---:|---:|---:|---:|---:|---:|---:|---:|
| harn-sol | 3/3 (100%) | 3/3 (100%) | 3/3 (100%) | 3/3 (100%) | 0/3 (0%) | 3/3 (100%) | 3/3 (100%) | 3/3 (100%) | 3/3 (100%) | 3/3 (100%) | 3/3 (100%) |
| harn-claude | 3/3 (100%) | 3/3 (100%) | 3/3 (100%) | 3/3 (100%) | 0/3 (0%) | 3/3 (100%) | 3/3 (100%) | 3/3 (100%) | 3/3 (100%) | 3/3 (100%) | 3/3 (100%) |
| harn-local | — | — | — | — | — | — | — | — | — | — | — |
| codex-sol | 3/3 (100%) | 3/3 (100%) | 3/3 (100%) | 3/3 (100%) | 0/3 (0%) | 3/3 (100%) | 3/3 (100%) | 3/3 (100%) | 3/3 (100%) | 3/3 (100%) | 3/3 (100%) |
| claude-sonnet | 3/3 (100%) | 3/3 (100%) | 3/3 (100%) | 3/3 (100%) | 0/3 (0%) | 3/3 (100%) | 3/3 (100%) | 3/3 (100%) | 3/3 (100%) | 3/3 (100%) | 3/3 (100%) |

## Baseline prompt overhead

| Config | First-turn input (incl. cached) | Wall (s) | Status |
|---|---:|---:|---|
| harn-sol | 1,600 | 4.11 | Exit 0 |
| harn-claude | 17,589 | 1.461 | Exit 0 |
| harn-local | 1,867 | 1.124 | Exit 0 |
| codex-sol | 16,164 | 4.19 | Exit 0 |
| claude-sonnet | 17,593 | 1.175 | Exit 0 |

Prompt: `Reply with exactly: ok` in an empty directory. Codex and wrapped Claude expose aggregate rather than inner-turn usage; for these configs the first-turn value is only inferred for a trivial run without observed tool calls.

## Input accounting on the scored tasks

| Config | Total input | Uncached | Cache reads | Cache share | Weighted input |
|---|---:|---:|---:|---:|---:|
| harn-sol | 589,769 | 293,833 | 295,936 | 50.2% | 323,426.6 |
| codex-sol | 2,542,821 | 176,997 | 2,365,824 | 93.0% | 413,579.4 |

Weighted input counts each uncached token at one unit and each cache read at 0.1 units. It excludes output and subscription charges.
