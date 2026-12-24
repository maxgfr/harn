---
name: harn
description: Hand a task to harn, a separate coding agent that can run another model (ChatGPT plan, Claude plan, API key or local Ollama model). Use for a second opinion from another model, a self-contained subtask on a cheaper or local model, work to keep out of your own context, or when the user names harn. Not for a small edit you can make yourself, nor a task that needs this conversation or the user's answers.
---

# harn

harn runs a coding agent in the current directory and prints its final answer. Check the setup once with `harn doctor`; `harn config` shows the default model.

With the MCP tool `harn`, put the task in `prompt` and pass `session_id` back to continue. Without it, use the command.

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

- Give harn a complete brief: goal, files, constraints, and the command that verifies it.
- harn edits files in place. Review `git diff` and run the tests yourself before reporting success.
- Exit status 0 means the run finished; read the answer to know whether the task succeeded.
- Run independent tasks in parallel in separate directories or worktrees.
- harn may start helper runs itself. `--max-cost` covers them too, so set it for a large task.
- harn keeps notes for each project and loads them in later runs: `harn notes`, `harn notes rm`.
