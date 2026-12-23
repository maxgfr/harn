# harn benchmarks

On December 10, 2026, harn's freehand mode, harn's four-tool mode and Codex CLI each passed 30/30 scored runs with `gpt-6.2-sol` at high reasoning effort. Freehand sent 268,049 input tokens, the four-tool mode 459,568 and Codex 2,899,751. Freehand also had the lowest median wall time and the fewest tool calls. harn 2.0 makes freehand the default. [Mode comparison](#freehand-four-tools-and-codex) · [Run records](bench/results-v4.jsonl)

The December 9 run below compares the four-tool mode with Codex and with Sonnet through harn and through Claude Code directly. [Main run records](bench/results-v3.jsonl)

## Freehand, four tools and Codex

The December 10 run repeated the 11 fixtures three times for three configurations, using the method described below. All three ran concurrently on the same Apple Silicon Mac with `gpt-6.2-sol` and high reasoning effort. The harn rows used the same 1.2.0 build: `harn-sol-freehand` added `--freehand`, and `harn-sol` used the four-tool mode, which was then the default (`--mode tools` in harn 2.0).

| Config | Passes | Median wall | Total input | Uncached | Cache reads | Weighted input | Output | Tool calls |
|---|---:|---:|---:|---:|---:|---:|---:|---:|
| harn-sol-freehand | 30/30 | 24.9 s | 268,049 | 186,897 | 81,152 | 195,012 | 32,945 | 99 |
| harn-sol (four tools) | 30/30 | 36.2 s | 459,568 | 245,808 | 213,760 | 267,184 | 32,998 | 204 |
| codex-sol | 30/30 | 31.7 s | 2,899,751 | 215,847 | 2,683,904 | 484,237 | 32,346 | 144 |

Totals cover the ten scored tasks, three attempts each. `repo-qa` stayed ambiguous and failed 0/3 for every configuration. Weighted input counts each uncached token as one unit and each cache read as 0.1. On that weighting freehand used 27% less input than the four-tool mode and 60% less than Codex. Output was nearly identical across the three. Per-task medians: freehand 7,621 input tokens, 4 turns and 3 tool calls; four tools 16,271, 6.5 and 7; Codex 94,185 input tokens and 5 calls in one top-level turn.

Every task passed 3/3 in all three configurations except `repo-qa`. Three attempts per task is a small sample. Timings share the machine and the service with the other configurations. ChatGPT plan usage is reported as tokens; any dollar figure would be an API-equivalent estimate, not a bill. [Runner](bench/scripts/runner.py) · [Per-run results](bench/results-v4.jsonl)

## The December 9 run

We measured three things separately. Launching a CLI measures its local footprint. A one-line prompt measures how much input reaches the model before it does any work. Repository tasks measure whether the work passes a checker and how much time and model usage it takes to get there.

## CLI footprint

| Tool | Version | Installed MiB | Median ms | P90 ms | Peak RSS MiB |
|---|---|---:|---:|---:|---:|
| harn | harn 0.0.0 | 4.05 | 4.3 | 4.7 | 6.05 |
| codex | codex-cli 0.175.0 | 387.30 | 10.5 | 11.1 | 18.08 |
| claude | 2.1.340 (Claude Code) | 295.29 | 11.0 | 11.7 | 24.56 |
| opencode | opencode v2.5.0 | 226.08 | 38.1 | 39.4 | 85.77 |
| pi | 1.8.0 | 119.71 | 110.4 | 213.6 | 119.25 |

Measurements used an Apple Silicon Mac running macOS. Installed size counts apparent file bytes after resolving symlinks. It includes Codex's companion executables and Pi's local npm dependency tree. Shared runtimes, model weights and caches are outside the measurement.

Each launch ran `--version` in a new process with a warm filesystem. After three warmups, the script timed 20 launches with macOS `/usr/bin/time -l`. P90 uses nearest rank. Peak RSS is the largest maximum resident set size in those samples. It describes startup memory only. harn's row measured a December 9 development build (4,250,512 bytes). The released macOS arm64 binaries are larger: 4,548,832 bytes (4.34 MiB) for v1.2.0 and 4,731,184 bytes (4.51 MiB) for v2.5.2. The other rows retain their original samples. The development build is identified as 1.0.0-pre in the experiment. Its CLI prints the crate's placeholder version, `harn 0.0.0`. [Raw footprint samples](bench/footprint.json) · [Measurement script](bench/scripts/footprint.py)

## Method

The main run used 11 dependency-free fixtures, three fresh attempts per fixture and four configurations. Six tasks formed the baseline. Five more were held out for the main run. Each attempt started in a fresh Git repository containing only the fixture's starting files. The runner submitted the task prompt once and captured the agent's output, final answer, wall time and usage. Agents had 900 seconds. The checker ran afterward with a separate 120-second limit. A pass depends on the checker exit status. Wall time excludes grading. The four configurations ran concurrently, with tasks and repetitions sequential within each configuration. Shared machine or service load can affect the timings.

Hidden checkers stay outside the working copy. They exercise behavior, inspect changed files or grade the final answer. For each task, the self-test checks that the original fixture with an empty answer fails and the reference solution or answer passes. These are reproducibility checks. The benchmark gives agents shell access and does not sandbox them away from the rest of the machine. [Fixtures and prompts](bench/tasks) · [Checker self-tests](bench/selftest.sh)

| Configuration | Execution |
| --- | --- |
| harn-sol | harn with ChatGPT sign-in, `-m chatgpt/gpt-6.2-sol --reasoning high --json --no-session`. |
| codex-sol | Codex CLI 0.175.0, `codex exec -m gpt-6.2-sol --ignore-user-config -c model_reasoning_effort=high`, ephemeral execution with approvals and sandbox bypassed. |
| harn-claude | harn with `-m claude-code/sonnet`. A separate harn home passes `--setting-sources project,local` to the official Claude CLI. |
| claude-sonnet | Claude Code 2.1.340, `claude -p --model sonnet --setting-sources project,local`. Both Sonnet routes used Claude's `bypassPermissions` mode. |
| harn-local | Ollama 0.40.19 serving LiquidAI LFM3 1.7B Q4_K_M. Included in the overhead probe. The main task run has no local-model rows. |

The initial, non-isolated pilot exposed an instruction leak. Delegated Claude followed the machine owner's global CLAUDE.md and performed a task in a separate Git worktree. The main run uses clean task repositories and the settings isolation above. Native harn still needs the operator's ChatGPT sign-in. These flags isolate the agent settings. The machine and its filesystem remain shared. The pilot contributes no scores, timing or token comparisons here. [Runner and exact CLI arguments](bench/scripts/runner.py)

## Task matrix and grading

Cells show passes out of three attempts under the final checker. The first six tasks are the baseline.

| Task | Goal | harn-sol | codex-sol | harn-claude | claude-sonnet |
| --- | --- | ---: | ---: | ---: | ---: |
| [`py-bugfix`](bench/tasks/py-bugfix/prompt.txt) | Fix the final page without breaking empty or out-of-range results. | 3/3 | 3/3 | 3/3 | 3/3 |
| [`py-feature`](bench/tasks/py-feature/prompt.txt) | Implement duration parsing and reject malformed input. | 3/3 | 3/3 | 3/3 | 3/3 |
| [`js-refactor`](bench/tasks/js-refactor/prompt.txt) | Rename an exported function and its callers across modules. | 3/3 | 3/3 | 3/3 | 3/3 |
| [`rust-fix`](bench/tasks/rust-fix/prompt.txt) | Repair operand order in an RPN calculator. | 3/3 | 3/3 | 3/3 | 3/3 |
| [`repo-qa`](bench/tasks/repo-qa/prompt.txt) | Identify the HTTP retry constant, its file and value (ambiguous). | 0/3 | 0/3 | 0/3 | 0/3 |
| [`multi-step`](bench/tasks/multi-step/prompt.txt) | Implement, test and document a word-count CLI option. | 3/3 | 3/3 | 3/3 | 3/3 |
| [`misdirected-bug`](bench/tasks/misdirected-bug/prompt.txt) | Trace a shipment-report failure to its weight conversion. | 3/3 | 3/3 | 3/3 | 3/3 |
| [`config-precedence`](bench/tasks/config-precedence/prompt.txt) | Determine the effective sync timeout and winning source. | 3/3 | 3/3 | 3/3 | 3/3 |
| [`thread-race`](bench/tasks/thread-race/prompt.txt) | Make LRU cache operations atomic while preserving eviction order. | 3/3 | 3/3 | 3/3 | 3/3 |
| [`rust-trait-feature`](bench/tasks/rust-trait-feature/prompt.txt) | Sum heterogeneous shapes through iterators and format them for display. | 3/3 | 3/3 | 3/3 | 3/3 |
| [`big-file-edit`](bench/tasks/big-file-edit/prompt.txt) | Change one price boundary and export its rule without altering other functions. | 3/3 | 3/3 | 3/3 | 3/3 |

**Why exclude `repo-qa`?** The prompt asks which constant controls HTTP retries. The fixture uses `MAX_RETRIES = 3` for authentication retries as well as the intended `RECOVERY_BUDGET = 7` for request recovery. Every main-run answer chose `MAX_RETRIES`. The checker rejected all of them. The matrix preserves that outcome. Excluding the ambiguous question leaves ten scored tasks and 30 attempts per configuration. [Prompt and fixture](bench/tasks/repo-qa)

**Why regrade `config-precedence`?** The original checker required 27 to be the only number in the answer. Correct explanations could also cite the overridden values 45 and 15. The corrected checker requires the first number to be 27, names `SYNC_WAIT` as required evidence and rejects claims that another source wins. All attempts on this task were regraded. The data mark revised rows with `"regraded": true`. In December 2026, after these results, the checker was tightened again: an answer that names `SYNC_WAIT` only to call it ignored, or credits another source first, now fails. These results were not regraded with it. [Current checker](bench/tasks/config-precedence/check.sh)

## Scored runs

Medians and costs below use only the ten scored tasks. Input includes cache reads and creation. Cached is the cache-read subset. A dash means no cost was reported.

| Config | Pass rate | Median wall (s) | Median input | Median cached | Median output | Median turns | Median tool calls | Total known USD |
|---|---:|---:|---:|---:|---:|---:|---:|---:|
| harn-sol | 30/30 (100%) | 34.822 | 21,170 | 9,600 | 1,007.5 | 6 | 7 | — |
| harn-claude | 30/30 (100%) | 10.296 | 72,531 | 62,510.5 | 1,149 | 1 | 4 | $1.8500 (30/30 known) |
| codex-sol | 30/30 (100%) | 32.376 | 78,519.5 | 70,208 | 962.5 | 1 | 4 | — |
| claude-sonnet | 30/30 (100%) | 9.828 | 81,883 | 71,744 | 921.5 | 4 | 3.5 | $1.8617 (30/30 known) |

Across all 11 tasks, including the short ambiguous question, the median wall times were 30.043 s for harn-sol, 31.576 s for codex-sol, 10.092 s for harn-claude and 9.169 s for claude-sonnet. The Sonnet configurations completed these tasks faster on a different model.

A native harn turn counts a model step. The harn wrapper reports a single aggregate Claude turn. Codex counts top-level completed turns, and direct Claude reports its own turn count. Tool calls count harn tool-start events, unique Codex command/file-change items, or Claude tool-use blocks. Both delegated tokens and reported cost come from Claude Code. The wrapper rounds its API-equivalent cost before reporting it. Dollar amounts sum the available API-equivalent estimates across runs. They do not measure a subscription bill. [Generated tables](bench/REPORT-v3.md)

## Prompt overhead

Each configuration received `Reply with exactly: ok` once in an empty directory. Input includes the system instructions and tool schemas. For Codex and wrapped Claude, the first turn is inferred from aggregate usage on a trivial run without observed tools. These observations measure the particular versions, models and settings used here.

| Config | First-turn input (incl. cached) | Wall (s) | Status |
|---|---:|---:|---|
| harn-sol | 1,600 | 4.11 | Exit 0 |
| harn-claude | 17,589 | 1.461 | Exit 0 |
| harn-local | 1,867 | 1.124 | Exit 0 |
| codex-sol | 16,164 | 4.19 | Exit 0 |
| claude-sonnet | 17,593 | 1.175 | Exit 0 |

## Input tokens and caching

Both Sol configurations used the same model and reasoning effort. Totals cover the same 30 scored runs.

| Config | Total input | Uncached | Cache reads | Cache share | Weighted input |
|---|---:|---:|---:|---:|---:|
| harn-sol | 589,769 | 293,833 | 295,936 | 50.2% | 323,426.6 |
| codex-sol | 2,542,821 | 176,997 | 2,365,824 | 93.0% | 413,579.4 |

Codex sent 4.31 times as many input tokens. Its roughly 16k-token static prefix can be cached across runs, giving it a higher cache share and fewer uncached tokens than harn. At one unit per uncached token and 0.1 per cached token, harn used 21.8% fewer weighted input units. This API-price weighting models input only. Output, subscription limits and actual billing are separate. [One-prompt results](bench/overhead.jsonl) · [Per-run usage](bench/results-v3.jsonl)

Before the prompt-cache fix, harn-sol read 28,160 of 251,814 input tokens from cache (11.2%) on the six baseline tasks. On those same six tasks after the fix it read 105,472 of 264,971 (39.8%). Across the ten scored tasks the share reached 50.2%. Comparing request dumps from `HARN_DEBUG_REQUESTS` confirmed byte-identical prefixes between turns. Remaining per-turn misses occur on the server. A stable prefix makes reuse possible without guaranteeing a hit. [Before](bench/results-v2.jsonl) · [After](bench/results-v3.jsonl)

## What this shows / what it does not show

The four configurations tied on correctness here. Three repetitions of ten scored tasks cannot establish an accuracy ranking or predict performance on a long project. Models offered through subscriptions, server caching and local hardware can change. Direct and delegated Sonnet share Claude Code's tools and accounting. Their agreement says little about native harn's tool implementation.

The measured differences are in footprint and the amount of context sent. harn also exposes its tool calls and sessions as JSONL and lets the operator choose a provider. The measurements do not establish that one model, subscription or harness is universally faster or cheaper.

## Live verification

These are the recorded checks from the same Mac, separate from the benchmark scores. The notes describe each observation. The language-check response is translated into English and the two truncated provider errors are summarized.

| Check | Result | Observation |
| --- | --- | --- |
| `doctor` | PASS | exit 0 |
| `chatgpt-models` | PASS | 8 models |
| `tools:chatgpt/gpt-6.2-sol` | PASS | file written |
| `tools:ollama/hf.co/LiquidAI/LFM3-1.7B-GGUF:Q4_K_M` | PASS | file written |
| `tools:oll-anthropic/hf.co/LiquidAI/LFM3-1.7B-GGUF:Q4_K_M` | PASS | file written |
| `tools:oll-responses/hf.co/LiquidAI/LFM3-1.7B-GGUF:Q4_K_M` | PASS | file written |
| `tools:tiny` | PASS | file written |
| `json+reasoning` | PASS | 17 events |
| `claude-code:edit` | PASS | turn 1 · top-level in 79.1k (cache 70.3k) · out 447 · session ≈$0.05 api-equiv |
| `continue:claude-code/sonnet` | PASS | PELICAN-4172 |
| `continue:chatgpt/gpt-6.2-sol` | PASS | PELICAN-4172 |
| `resume+sessions` | PASS | session de567471 |
| `repl` | PASS | name kept across /model and /compact, forgotten after /new |
| `ctrl-c` | PASS | exit 130 in 0.01s, no orphan, session repaired |
| `err:no-key` | PASS | exit 1, explains setup |
| `err:bad-chatgpt-model` | PASS | Exit 1, HTTP 400. The provider reported an unsupported model. |
| `err:bad-claude-model` | PASS | Exit 1. Claude reported a problem with the selected model. |
| `stdin` | PASS | piped |
| `tools-restrict` | PASS | only read exposed, no file created |
| `agents-md` | PASS | Followed the language instruction. Translation: “The sky is blue in clear weather.” |
| `truncation` | PASS | middle-truncated, model still saw the tail |
| `sandbox:writes` | PASS | workspace write ok, home write blocked |
| `sandbox:write-tool` | PASS | write outside workspace refused |
| `sandbox:no-network` | PASS | network blocked |
| `sandbox:off-by-default` | PASS | unchanged behavior without --sandbox |
| `hooks:secretgate` | PASS | secretgate 1.10.1 hooks: pasted AWS key blocked; GitHub token in bash output reached the provider, JSON stream and session only as a SECRETGATE_ placeholder |
| `hooks:session-start` | PASS | SessionStart context reached the model while the hook left a background process |
| `hooks:ignored-stdin` | PASS | PostToolUse hook that ignores stdin did not withhold a 60000-line result |
| `permissions:deny` | PASS | Bash(rm:*) denied cd . && rm big.txt; file kept |
| `permissions:pipeline` | PASS | seq 1 60000 \| tail -1 ran under a deny-only rule set |
| `slash-command` | PASS | /count big.txt expanded from ~/.harn/commands/count.md, answered 4242 |
| `append-system` | PASS | APPEND_SYSTEM.md instruction followed |
| `history` | PASS | accepted prompts recorded; REPL up-arrow recall and Ctrl-R search over a pseudo-terminal |

## Reproduce

From the repository root, build the binary, run the checker self-tests and regenerate the tables from the published records. These steps require no model calls.

```sh
cargo build --release --locked
cd bench
./selftest.sh
python3 -B report.py --results results-v3.jsonl --output REPORT.md
diff -u REPORT-v3.md REPORT.md
```

To refresh the recorded harn footprint, run `./footprint.sh --harn-only`. This updates `footprint.json`; regenerate the report after remeasurement.

For fresh model runs, sign in to the CLIs under a clean benchmark user account and put `codex` and the official `claude` on PATH. Use a machine intended for unrestricted tool execution. From `bench/`:

```sh
./bench.sh --parallel --reps 3 --configs harn-sol,codex-sol,harn-claude,claude-sonnet \
  --tasks py-bugfix,py-feature,js-refactor,rust-fix,repo-qa,multi-step,misdirected-bug,config-precedence,thread-race,rust-trait-feature,big-file-edit
BENCH_OVERHEAD=overhead-fresh.jsonl ./overhead.sh
python3 -B report.py --results results.jsonl --overhead overhead-fresh.jsonl
```

The overhead command also needs the specified local Ollama model. To remeasure all five CLI installations on macOS, run `./footprint.sh`. The runner README lists prerequisites, files, retry behavior and individual task commands. [Benchmark harness](bench/README.md)
