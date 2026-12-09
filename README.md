# harn

An ultra-light coding agent for your terminal. One ~3 MB Rust binary, four tools, a ~200-word system prompt. Use any model with a compatible API key, your ChatGPT plan, or your Claude plan through the official Claude Code CLI. Inspired by [Pi](https://github.com/earendil-works/pi) and [Microsoft FreeHand](https://github.com/microsoft/FreeHand).

## Install

```sh
brew install maxgfr/tap/harn
cargo install harn
cargo install --git https://github.com/maxgfr/harn
```

Or download a pre-built binary from the [Releases page](https://github.com/maxgfr/harn/releases):

| Platform | Asset |
| --- | --- |
| macOS Apple Silicon | `harn-macos-arm64` |
| macOS Intel | `harn-macos-x64` |
| Linux x86-64 | `harn-linux-x64` |
| Linux ARM64 | `harn-linux-arm64` |

Each binary has a matching `.sha256` file. The release also includes `checksums.txt`. Verify the download, make it executable and put it on your PATH.

## Use

Start with an API key, a local model or a signed-in subscription.

```sh
export ANTHROPIC_API_KEY=...
harn "Run the tests and explain the failures"
harn -m openai/gpt-6.2-sol --reasoning high --tools read,bash "Explain the build"
harn -m ollama/qwen3 --cwd ./project "Summarize this repository"
cat task.txt | harn -q
```

With no prompt on a terminal, harn starts a line-based REPL. Use `--repl` to read commands and multiline prompts from a pipe. Enter sends a message. End a line with a backslash to continue on the next line. Ctrl-C cancels a turn; at the prompt, press it twice within two seconds to exit, or use Ctrl-D.

```sh
harn
harn -c                         # continue the latest local session
harn -r a1b2c3                   # resume by unique ID prefix or JSONL path
harn --no-session "Explain the project"
harn --json "Run the tests"      # one JSON object per line
harn sessions
harn doctor
```

A resumed session uses its original working directory and model unless you explicitly change the model with `-m`. Sessions are saved by default. `--no-session` disables harn transcript storage; it does not disable bash spools or Claude Code's own storage.

| REPL command | Action |
| --- | --- |
| `/model PROVIDER/MODEL` | Switch model (aliases work too). |
| `/reasoning LEVEL` | Set reasoning effort for subsequent turns; omit LEVEL to show the current setting. |
| `/models` | List provider routes and aliases. |
| `/login chatgpt` | Sign in to ChatGPT. |
| `/new` | Start a fresh conversation. |
| `/sessions` | List sessions in this directory. |
| `/compact [focus]` | Summarize active context without tools. A count goes to stderr and the summary stays in the transcript. |
| `/tools` | Show selected native tools. |
| `/help` | Show commands. |
| `/quit` | Exit. |

Text streams to stdout. Tool descriptions and usage meters go to stderr. `-q` (`--quiet`) prints only the final assistant text. `--json` takes precedence over quiet mode. Piped stdin is combined with prompt arguments.

`harn doctor` checks the writable home directory, default model, API key presence (not values), ChatGPT sign-in status, Claude CLI version, loaded Ollama context sizes, native sandbox availability, configured providers and bash. It does not make model calls, refresh credentials or validate remote API keys. Exit code 0 means at least one route appears usable; 1 means none does.

Set `HARN_DEBUG_REQUESTS=/path/to/directory` to save one owner-only JSON file per native model request attempt. Each file contains the request body and the names of the headers harn set. Credential fields, encrypted reasoning and recognized token-like strings are redacted. Dumps can contain source code, prompts and tool results.

Run `harn --help` for all options, including `--sandbox`, `--no-network`, `--max-tokens`, `--reasoning`, `--max-turns` (default 100), `--tools`, `--cwd`, and `--account`. Set `NO_COLOR` to disable dim terminal status lines.

## Models and subscriptions

| Provider prefix | Auth | Notes |
| --- | --- | --- |
| `anthropic` | `ANTHROPIC_API_KEY` | Messages API. |
| `openai` | `OPENAI_API_KEY` | Responses API. |
| `chatgpt` | Sign in with ChatGPT | Uses your ChatGPT plan. |
| `claude-code` | Official Claude CLI login | Delegated execution. |
| `openrouter` | `OPENROUTER_API_KEY` | Chat Completions API. |
| `ollama` | None | Local Chat Completions, port 11434. |
| `lmstudio` | None | Local Chat Completions, port 1234. |
| Custom | Optional API key environment variable | Any configured compatible endpoint. |

Select a model with `-m provider/model`. Override the built-in default (`anthropic/claude-sonnet-5-5`) with `HARN_MODEL` or a config default. The command line wins over both.

Example model selections:

```sh
harn -m chatgpt/gpt-6.2-sol --reasoning high
harn -m openai/gpt-6.2-sol
harn -m anthropic/claude-sonnet-5-5
harn -m anthropic/claude-opus-5-5
harn -m openrouter/anthropic/claude-sonnet-5.5
harn -m claude-code/sonnet
harn -m ollama/qwen3
```

Use `--reasoning <none|minimal|low|medium|high|xhigh|max>` to set reasoning effort.
The command line wins over `HARN_REASONING`, which wins over the config key `"reasoning"`. If unset, the provider chooses the effort level. In the REPL, use `/reasoning high` (or any other supported level) to change the setting for subsequent turns, including after model switches or `/new`.

Responses requests send effort and an automatic summary preference. Chat Completions sends `reasoning_effort`, and OpenRouter sends a `reasoning` object. On supported Claude 4.6 and later models, harn requests adaptive, summarized thinking and maps `minimal` to `low`. With `none`, Sonnet 5.5 uses between-tools thinking. Opus 5.5, Fable 5 and Mythos always think and use low effort with `none`. Mythos also supports adaptive thinking. On supported older models, a manual thinking budget starts at 1,024 and stays below the output limit. Claude Code manages its own thinking.

Use `--max-tokens N` to override the positive integer `max_tokens` in config. Adaptive Claude models default to 64,000. Supported Claude 4 and 3.7 models and modern OpenAI models default to 32,000. Older OpenAI models use smaller limits, and unknown Chat Completions endpoints default to 8,192. The ChatGPT plan route leaves the output limit to the server.

Use `~/.harn/config.json` for aliases, custom providers and defaults. Set `HARN_HOME` to change the home directory.

```json
{
  "default_model": "local/my-model",
  "reasoning": "medium",
  "aliases": {
    "local": "local/my-model",
    "sonnet": "claude-code/sonnet"
  },
  "providers": {
    "local": {
      "api": "openai-chat",
      "base_url": "http://localhost:8080/v1"
    },
    "custom": {
      "api": "anthropic",
      "base_url": "https://example.com",
      "api_key_env": "CUSTOM_API_KEY"
    }
  }
}
```

Supported custom API formats: `anthropic`, `openai-chat`, `openai-responses`.

### Local models

Ollama 0.40.19 accepts Chat Completions requests with `options.num_ctx` but ignores the field. The model's advertised maximum can therefore be much larger than its loaded context. harn checks `/api/show` and `/api/ps` once for the active Ollama model in a session, after the first request loads it. If the estimated prompt grows beyond the loaded context, harn warns once on stderr. The estimate includes messages and tool schemas.

Run `harn doctor` to see the loaded and maximum context sizes. To increase the loaded size, set `OLLAMA_CONTEXT_LENGTH=32768` in the **Ollama server's environment** and restart Ollama. On macOS with the Ollama app, run `launchctl setenv OLLAMA_CONTEXT_LENGTH 32768`, then quit and reopen the app. Choose a size that fits the model and available memory. [Ollama context length](https://docs.ollama.com/context-length) · [Ollama 0.40.19 Chat Completions adapter](https://github.com/ollama/ollama/blob/v0.40.19/openai/openai.go)

`ANTHROPIC_BASE_URL` and `OPENAI_BASE_URL` override the built-in API-key endpoints. The ChatGPT plan route uses `https://api.openai.com/v1` for inference and model discovery and `https://auth.openai.com` for authorization. Set `HARN_HOME` to an absolute path, or supply an absolute, existing `HOME` directory.

### Claude plans

Anthropic reserves Claude subscription sign-in for Claude Code and its own apps. See its [legal and compliance documentation](https://code.claude.com/docs/en/legal-and-compliance). harn never reads Claude credentials or implements Claude OAuth. It runs the unmodified official `claude` CLI instead.

Install and sign in to Claude Code first:

```sh
harn -m claude-code/sonnet "Explain this project"
harn -m claude-code/sonnet --claude-permission-mode plan "Review the build"
harn -m claude-code/sonnet --claude-strip-api-key "Run the tests"
```

In this mode, Claude Code runs its own tools and permission checks. It loads your Claude Code configuration, including CLAUDE.md, settings and hooks, by design. harn displays streamed text and tool events. Its native tool selection and turn limit do not restrict Claude Code. `--claude-permission-mode` defaults to `acceptEdits`. If `ANTHROPIC_API_KEY` is set, Claude may bill the API key instead of your plan; `--claude-strip-api-key` removes that variable only from the child process. The meter reports top-level turn tokens and the session’s cumulative API-equivalent cost. The JSON context count is null because the CLI supplies no per-step context measurement. Saved answers use the root result or the last root assistant text. Progress and subagent text appear in the live display. Extra arguments that conflict with harn’s model, output, session or permission flags are rejected.

harn remembers the Claude conversation ID to resume it. Model switches and compaction start a fresh Claude conversation with a handoff. Use `HARN_CLAUDE_BIN` to select the official executable if it is not on PATH. The config can also set defaults:

```json
{
  "claude_code": {
    "permission_mode": "acceptEdits",
    "args": ["--no-chrome"]
  }
}
```

### ChatGPT plans

harn uses OpenAI's documented [Sign in with ChatGPT for open-source apps](https://developers.openai.com/siwc/token-sharing-open-source). Usage counts against your plan. Check [ChatGPT usage settings](https://chatgpt.com/settings/usage).

```sh
harn login chatgpt
harn models chatgpt
harn -m chatgpt/gpt-6.2-sol "Explain this project"
harn logout chatgpt
```

Use a slug returned by `harn models chatgpt`. Login opens your browser; `--no-browser` prints the authorization URL instead. Repeat login to reauthorize, or use `--new-account` to add a registration. `--account EMAIL` selects a saved account or unique label.

Login and refresh verify ID-token signatures with the issuer’s RS256 keys. Keys are cached locally for one hour and refreshed for an unknown key ID. Identity-only grants appear as signed in with plan consent still required. Credentials are stored atomically in `$HARN_HOME/auth.json` with owner-only permissions. harn refreshes credentials when needed and never falls back to API billing in `chatgpt` mode. Logout revokes the session and removes local tokens, keeping the registration for later sign-in.

## How it works

When a turn requests multiple reads, harn runs up to eight concurrently and returns results in call order. A turn containing bash, write or edit executes sequentially. Native model requests reuse HTTP connections across turns.

Responses requests put the project instructions at the start of the input history and reuse a conversation cache key, including across saved-session resumes. With `--no-session`, each run gets a fresh key. ChatGPT plan requests also send the session routing headers. Anthropic requests mark the last tool definition, the system prompt and the latest eligible message block for caching.

harn sends the prompt, conversation and tool schemas to the selected model. It streams the reply, runs requested tools, appends their results and repeats until the model stops, the turn limit is reached or the user cancels. Transient HTTP and stream errors are retried up to four times. A retry after partial output is marked on stderr; only the successful attempt is saved. Native connections bound DNS resolution and connection setup to three seconds each and allow 300 seconds between reads. Cancellation shuts down active sockets. Automated retry waits are capped at 60 seconds. Streams allow up to 32 MiB per response, 8 MiB per frame and 100,000 frames. A provider output limit can trigger two text continuations. If a tool-call turn is cut off, harn records an error result for each call and asks the model to retry in smaller pieces. Three consecutive truncated tool-call turns end the prompt. Exhaustion returns the partial answer with a failure status.

### Four tools

| Tool | Behavior |
| --- | --- |
| `read` | Read numbered text lines. Offset starts at 1. Each call reads regular files, scans up to 32 MiB, and previews up to 2,000 lines of 2,000 characters with a 128 KiB page threshold. |
| `write` | Create or replace a file, including missing parent directories. |
| `edit` | Replace unique `oldText` snippets with `newText`. All replacements match the original file and may not overlap. Exact matches win. A whole-line fallback tolerates trailing whitespace and common typographic punctuation differences. Bytes outside the replaced spans, including mixed line endings, are preserved. |
| `bash` | Run a non-interactive shell command in the working directory. Default timeout: 120 seconds (1–86,400 seconds allowed). Cancellation or timeout terminates the process group. |

Write and edit stage a sibling file, sync it and atomically rename it into place. They preserve ownership and access permissions and clear setuid/setgid bits on replacement. Existing symlinks resolve to their target. Other hard links retain the previous inode. Edit rechecks the original bytes immediately before replacement.

Bash combines stdout and stderr in an owner-only spool under `$HARN_HOME/tmp/<id>/<n>.txt`. Each call captures up to 50 MiB, subject to a 512 MiB aggregate quota. Excess output is drained and discarded with a truncation notice. The preview contains up to 20,000 characters from each end of the captured output. The shell’s process group is terminated when the shell exits, times out or is cancelled. Seven-day-old spools are removed at startup.

The child environment allows `PATH`, `HOME`, `USER`, `LOGNAME`, `SHELL`, `TERM`, `COLORTERM`, `NO_COLOR`, `LANG`, `LC_*`, `TZ`, `TMPDIR`, `TMP`, `TEMP`, `EDITOR`, `VISUAL`, `PWD`, `CARGO_HOME`, `RUSTUP_HOME`, `GOPATH`, `NVM_DIR`, `GPG_TTY` and `SSH_AUTH_SOCK`. Configured `api_key_env` names are always removed. Sensitive names containing KEY, TOKEN, SECRET, CREDENTIAL, AUTH, PASS, PRIVATE, COOKIE or SESSION are removed case-insensitively, with an explicit exception for the SSH agent socket. Provider variables, connection strings such as `DATABASE_URL` and shell startup overrides are outside the allowlist. By default, commands run with the user’s filesystem and SSH-agent access.

### Prompt and context

The [base prompt](src/prompt.md) is about 200 words. harn adds the working directory, OS, date and whether the directory is inside a Git repository. It loads global `$HARN_HOME/AGENTS.md`, then project instructions from the Git root down to the current directory. `AGENTS.md` takes precedence over `CLAUDE.md` in each directory. Outside Git, it reads only the current directory's instructions.

Automatic discovery accepts regular files through symlink-free paths beneath each scan root. Instruction files and skill frontmatter are limited to 64 KiB each. Skills are discovered in `~/.claude/skills`, `~/.agents/skills` and project `.agents/skills` directories. Only their names, descriptions and paths are added to the prompt. The model reads relevant instructions on demand.

### Sessions

Transcripts live under `$HARN_HOME/sessions/<cwd-prefix>-<sha256>/<UTC YYYYMMDDThhmmss>_<8-hex-id>.jsonl`. Legacy session directory names remain discoverable. Session listings show the starting model and a bounded preview of the first prompt. Managed files have mode 0600 and directories 0700. They may contain private code, prompts and tool results.

The first JSONL record is a `session` header with version, ID, working directory, creation time and model. Subsequent records are `message`, `tool_started`, `model_change`, `compaction` and `claude_session`. An attached session holds a writer lease until the conversation closes or switches sessions. A second writer receives a busy error. Each complete newline commits a record. An incomplete final line is ignored on read and removed before append. Each tool result is synced individually and replayed in the original result batch. Recovery marks an unfinished, started call as having an unknown outcome and asks the assistant to inspect the current state before repeating it. Calls known to have never started are marked cancelled. Older transcripts without start records use the unknown-outcome diagnostic. Compaction replaces active context, not the original disk history. Do not use it to redact private data.

### JSON output

`harn --json` writes JSONL to stdout; diagnostics go to stderr. Events use the envelope `{"type":"...","data":...}`.

| Type | Data |
| --- | --- |
| `provider` | Tagged provider event: `text_delta` or `thinking_delta` (string), `tool_call_start` ({id, name}), `tool_call_delta` ({id, partial_json}), or `done` (Message). |
| `retry` | Retry diagnostic, including the I/O error kind for interrupted streams. |
| `compacted` | Counts of messages summarized and output tokens. The summary is stored in the transcript. |
| `tool_start` | {id, name, args} |
| `tool_end` | {id, output, is_error} |
| `turn_end` | {turn, usage, cumulative, context_tokens, status} |
| `error` | Diagnostic string. |
| `result` | {text, usage, session, is_error}; final record of the prompt. |

A Message contains role, tagged content blocks (`text`, `thinking`, `tool_call`, `tool_result`), model, usage and stop reason. Usage contains integer token counts.

```json
{"type":"result","data":{"text":"Done.","usage":{"input":100,"output":2,"cache_read":0,"cache_write":0},"session":"a1b2c3d4","is_error":false}}
```

The result includes the final answer with its text continuations and total usage across the prompt’s turns. Human TTY output filters terminal control sequences. JSON and transcripts retain the original text. Session is null with `--no-session` or before a session is created. JSON-mode errors and cancellation exit with code 1. In the REPL a result is emitted per turn; both human and JSON sessions exit with code 1 after a failed turn, an invalid command or an unfinished multiline prompt.

## Safety

The sandbox is off by default. Run `harn --sandbox --cwd ./project` to confine native shell commands, their descendants, and the `write` and `edit` tools. They can write in the workspace, the system temporary directories and the current session’s spool directory. Files elsewhere remain readable with your usual permissions. Shell networking is enabled by default.

Use `harn --sandbox --no-network` for offline shell commands. Provider requests, session persistence and authentication run in the parent harn process. The Claude Code backend manages its own tools and sandbox. harn prints a note when its sandbox flags are used with that backend.

Set `HARN_SANDBOX=workspace` or add `{"sandbox":"workspace","network":false}` to `$HARN_HOME/config.json`. The CLI sandbox setting takes precedence over the environment, then config. Either `--no-network` or `"network":false` also enables confinement on its own.

macOS uses the system `/usr/bin/sandbox-exec`. Linux requires Landlock ABI 3 or newer and the system `/usr/bin/bwrap` (Bubblewrap) with usable namespaces. Read-only mounts protect file metadata operations outside the writable roots, and a seccomp filter blocks socket creation when networking is disabled. Run `harn doctor` to probe the installed sandbox. Strict mode stops before sending the prompt if setup fails. `--sandbox=best-effort` explicitly allows an unconfined run after a startup warning, including shell network access.

Use a container or VM for untrusted projects. The workspace may include executable code and configuration, and the assistant can read files outside it. Choose a narrow workspace and keep credentials and `HARN_HOME` outside the writable roots.

## Limits

- No TUI. The interface is a line-based prompt.
- No native MCP support.
- No automatic context compaction. Use `/compact` when needed.
- No Copilot or Gemini subscription support. We do not implement unofficial OAuth integrations: users have reported [Copilot suspensions](https://github.com/orgs/community/discussions/183809) and [Gemini access restrictions](https://github.com/google-gemini/gemini-cli/issues/20813) in connection with third-party tools. Use supported API access instead.
- Windows is not supported. macOS and Linux only.

## Library

Add harn to a Rust project with `cargo add harn`. The crate is synchronous and does not require an async runtime.

```rust
use harn::{agent::{Agent, AgentEvent}, config::Config,
    provider::{Event, from_model_ref}, tools::default_tools};

fn main() -> Result<(), Box<dyn std::error::Error>> {
    let model = "anthropic/claude-sonnet-5-5".parse()?;
    let provider = from_model_ref(&model, &Config::load()?)?;
    let mut agent = Agent::new(
        provider, model, default_tools(), std::env::current_dir()?,
    );
    agent.prompt("Explain this project", &mut |event| {
        if let AgentEvent::Provider(Event::TextDelta(text)) = event {
            print!("{text}");
        }
    })?;
    Ok(())
}
```

## Development

Rust 1.89 or newer. One crate, no async runtime. Tests use local fake servers and a fake Claude CLI; no model credentials or external requests are required.

```sh
cargo fmt --all -- --check
cargo clippy --all-targets --all-features -- -D warnings
cargo test --locked
cargo build --release --locked
```

Releases are automated by semantic-release on main. Use Conventional Commits: `feat:` for a minor version, `fix:` or `perf:` for a patch, and a `BREAKING CHANGE:` footer for a major version. The workflow runs the gates, updates the crate version and changelog, publishes to crates.io when configured, and builds the four release binaries and checksums. Do not create release tags or edit versions manually.

The prepared release commit records `required` when registry publishing is configured and `binary-only` when the token is absent. Artifact builds resolve the full tag ref once, use the same validated commit for all four targets, and recheck the remote tag before upload. Protect `v*` tags against changes and deletion in repository settings.

To recover an interrupted release, dispatch `recover-release.yml` with the expected tag and the full SHA of the original prepared release commit. Recovery verifies its release subject, version and ancestry on main. Required releases and legacy tags without an explicit binary-only policy require the matching crate version to be visible on crates.io before binaries can be published. If crate publication failed, finish that publication from the prepared commit first. A recorded binary-only release can publish GitHub binaries directly. Use `release.yml` to rebuild assets for an existing tag.

## License

[MIT](LICENSE).
