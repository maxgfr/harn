---
name: harn
description: Delegate a self-contained coding task, review or second opinion to harn, a lightweight coding agent that can run another model (ChatGPT plan, Claude plan, API keys or a local Ollama model). Use when the user asks to hand work to harn, to try another model, or to run cheap parallel agents on independent tasks.
---

# harn

harn runs a coding agent in the current directory and prints its final answer. Check the setup once with `harn doctor`; `harn config` shows the default model.

## Run a task

```sh
harn -q --no-session "Fix the failing test in tests/parser.rs and run cargo test"
```

- `-q` prints only the final answer. Use `--json` instead for JSONL events ending in a `result` record with `is_error`, cost and session ID.
- `-m MODEL` picks the route: `chatgpt/gpt-6.2-sol` (ChatGPT plan), `claude-code/sonnet` (Claude plan), `anthropic/…`, `openai/…`, `openrouter/…`, `zai/glm-5.3`, `deepseek/…`, `kimi/…`, `qwen/…`, `minimax/…` (API keys or `harn key set`), `ollama/NAME` (local).
- `--cwd DIR` runs in another directory. `--max-cost USD` and `--max-turns N` bound the run.
- `--sandbox` confines writes to the workspace; add `--no-network` to block shell networking.
- Drop `--no-session` and use `harn -c -q "…"` to continue the same conversation later.

## Guidelines

- Give harn a complete, self-contained brief: goal, files, constraints, and how to verify (the test command).
- harn edits files in place. Review `git diff` after it finishes, and run the tests yourself before reporting success.
- Exit status 0 means the run finished; read the answer to know whether the task succeeded.
- For independent tasks, run several `harn` commands in parallel in separate directories or worktrees.
- harn may split a task itself: its model can start helper runs through `$HARN`, two levels deep at most. `--max-cost` covers them too, so set it for a large task.
- In freehand mode harn keeps notes for each project and loads them in later runs. `harn notes` shows them and `harn notes rm` deletes them.
