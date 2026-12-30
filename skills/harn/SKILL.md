---
name: harn
description: Hand a task to harn, a separate coding agent that can run another model (ChatGPT plan, Claude plan, API key or local Ollama model). Use for a second opinion from another model, a self-contained subtask on a cheaper or local model, work to keep out of your own context, or when the user names harn. Not for a small edit you can make yourself, nor a task that needs this conversation or the user's answers.
---

# harn

harn runs a coding agent in the current directory and prints its final answer. Check the setup once with `harn doctor`; `harn config` shows the default model.

With the MCP tool `harn`, put the task in `prompt` and pass `session_id` back to continue. Without it, use the command.

## Run a task

```sh
harn -q --no-session "Fix the failing test in tests/parser.rs and run cargo test" </dev/null
```

A coding task often takes longer than your shell tool waits (two minutes by default in Claude Code). Run it in the background, or raise the timeout to ten minutes, and send the answer to a file when it can be long.

For a long brief, write it to a file and pipe it: `harn -q --no-session < brief.md`. harn reads standard input to its end, so close it with `</dev/null` when the prompt is an argument.

- `-q` prints only the final answer. Use `--json` instead for JSONL events ending in a `result` record with `is_error`, cost and session ID.
- `-m MODEL` picks the route: `chatgpt/gpt-6.2-sol` (ChatGPT plan), `claude-code/sonnet` (Claude plan), `anthropic/…`, `openai/…`, `openrouter/…`, `zai/glm-5.3`, `deepseek/…`, `kimi/…`, `qwen/…`, `minimax/…` (API keys or `harn key set`), `ollama/NAME` (local).
- `--cwd DIR` runs in another directory. `--max-cost USD` and `--max-turns N` bound the run.
- With `claude-code/…`, Claude Code edits files but refuses shell commands that its own settings do not allow, since nobody can answer. Pass `--claude-permission-mode auto` or allow them in the Claude settings when the task has to run commands.
- `--sandbox` confines writes to the workspace; add `--no-network` to block shell networking.
- Drop `--no-session` and use `harn -c -q "…"` to continue the same conversation later.

## In a sandbox

harn needs the network for a remote model and write access to `~/.harn`. In Codex with the `workspace-write` sandbox both are blocked: use the MCP tool, which runs outside it, or ask the user to approve the command. "could not access harn credential storage", "could not reach …" or "Operation not permitted" mean the sandbox stopped harn, not that the task failed.

## Guidelines

- Give harn a complete brief: goal, files, constraints, and the command that verifies it.
- harn edits files in place. Review `git diff` and run the tests yourself before reporting success.
- Exit status 0 means the run finished; read the answer to know whether the task succeeded.
- Run independent tasks in parallel in separate directories or worktrees.
- harn may start helper runs itself. Their cost counts in the total, so set `--max-cost` for a large task. Requests already in progress can cross the limit.
- harn keeps notes for each project and loads them in later runs: `harn notes`, `harn notes rm`.
