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

With no prompt on a terminal, harn starts a line-based REPL. Enter sends a message. End a line with a backslash to continue on the next line. Ctrl-C cancels a turn; at the prompt, press it twice within two seconds to exit, or use Ctrl-D.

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
| `/compact [focus]` | Summarize active context without tools. |
| `/tools` | Show selected native tools. |
| `/help` | Show commands. |
| `/quit` | Exit. |

Text streams to stdout. Tool descriptions and usage meters go to stderr. `-q` (`--quiet`) prints only the final assistant text. `--json` takes precedence over quiet mode. Piped stdin is combined with prompt arguments.

`harn doctor` checks the writable home directory, default model, API key presence (not values), ChatGPT sign-in status, Claude CLI version, local Ollama endpoint, configured providers and bash. It does not make model calls, refresh credentials or validate remote API keys. Exit code 0 means at least one route appears usable; 1 means none does.

Run `harn --help` for all options, including `--reasoning`, `--max-turns` (default 100), `--tools`, `--cwd`, and `--account`. Set `NO_COLOR` to disable dim terminal status lines.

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

Use `--reasoning <none|minimal|low|medium|high|xhigh>` to set reasoning effort.
The command line wins over `HARN_REASONING`, which wins over the config key `"reasoning"`. If unset, harn leaves reasoning to the provider. In the REPL, use `/reasoning high` (or any other supported level) to change the setting for subsequent turns, including after model switches or `/new`.

Responses API requests send effort and an automatic summary preference; Chat Completions requests send `reasoning_effort` (OpenRouter uses a `reasoning` object instead). Anthropic Messages enables extended thinking with budgets of 1,024, 2,048, 8,192, 24,576 and 48,000 tokens for minimal through xhigh respectively, with at least 8,192 tokens of additional output capacity. `none` omits the thinking block. Claude Code manages its own thinking and ignores this setting with a one-time note. Supported reasoning levels also depend on the selected model.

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
`ANTHROPIC_BASE_URL` and `OPENAI_BASE_URL` override the built-in endpoints.

### Claude plans

Anthropic reserves Claude subscription sign-in for Claude Code and its own apps. See its [legal and compliance documentation](https://code.claude.com/docs/en/legal-and-compliance). harn never reads Claude credentials or implements Claude OAuth. It runs the unmodified official `claude` CLI instead.

Install and sign in to Claude Code first:

```sh
harn -m claude-code/sonnet "Explain this project"
harn -m claude-code/sonnet --claude-permission-mode plan "Review the build"
harn -m claude-code/sonnet --claude-strip-api-key "Run the tests"
```

In this mode, Claude Code runs its own tools and permission checks. It loads your Claude Code configuration, including CLAUDE.md, settings and hooks, by design. harn displays streamed text and tool events. Its native tool selection and turn limit do not restrict Claude Code. `--claude-permission-mode` defaults to `acceptEdits`. If `ANTHROPIC_API_KEY` is set, Claude may bill the API key instead of your plan; `--claude-strip-api-key` removes that variable only from the child process. The meter labels the CLI's reported API-equivalent cost (for example `≈$0.07 api-equiv`), not an actual subscription charge.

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

Credentials are stored atomically in `$HARN_HOME/auth.json` with owner-only permissions. harn refreshes credentials when needed and never falls back to API billing in `chatgpt` mode. Logout revokes the session and removes local tokens, keeping the registration for later sign-in.

## How it works

harn sends the prompt, conversation and tool schemas to the selected model. It streams the reply, runs requested tools, appends their results and repeats until the model stops, the turn limit is reached or the user cancels. Transient HTTP and stream errors are retried up to four times. A retry after partial output is marked on stderr; only the successful attempt is saved. Connections have a 30-second connect timeout and a 300-second idle read timeout, not a total response timeout. SSE frames are limited to 8 MiB and invalid UTF-8 is rejected.

### Four tools

| Tool | Behavior |
| --- | --- |
| `read` | Read numbered text lines. Offset starts at 1, limit defaults to 2,000 lines, long lines are truncated at 2,000 characters. |
| `write` | Create or replace a file, including missing parent directories. |
| `edit` | Replace unique `oldText` snippets with `newText`. All replacements match the original file and may not overlap. Exact matches win; a fallback tolerates trailing whitespace and common typographic punctuation differences. Preserves BOM and CRLF line endings. |
| `bash` | Run a non-interactive shell command in the working directory. Default timeout: 120 seconds (1–86,400 seconds allowed). Cancellation or timeout terminates the process group. |

Bash combines stdout and stderr in an owner-only spool under `$HARN_HOME/tmp/<id>/<n>.txt`. The model sees at most the first and last 20,000 characters, with the full-output path when truncated. Spool files older than seven days are removed at startup, best effort. Sensitive environment variable names (key, token, secret, password, credential, authorization, and passwd) and shell startup-file overrides are filtered. This is not a sandbox or a guarantee that commands cannot access secrets.

### Prompt and context

The [base prompt](src/prompt.md) is about 200 words. harn adds the working directory, OS, date and whether the directory is inside a Git repository. It loads global `$HARN_HOME/AGENTS.md`, then project instructions from the Git root down to the current directory. `AGENTS.md` takes precedence over `CLAUDE.md` in each directory. Outside Git, it reads only the current directory's instructions.

Skills are discovered in `~/.claude/skills`, `~/.agents/skills` and project `.agents/skills` directories. Only their names, descriptions and paths are added to the prompt. The model reads relevant instructions on demand.

### Sessions

Transcripts live under `$HARN_HOME/sessions/<sanitized-cwd>/<UTC YYYYMMDDThhmmss>_<8-hex-id>.jsonl`. Files have mode 0600 and managed directories 0700. They may contain private code, prompts and tool results.

The first JSONL record is a `session` header with version, ID, working directory, creation time and model. Subsequent records are `message`, `model_change`, `compaction` and `claude_session`. Each complete newline commits a record. An incomplete final line is ignored on read and removed before append. Unanswered tool calls are given cancelled results on resume. Compaction replaces active context, not the original disk history. Do not use it to redact private data.

### JSON output

`harn --json` writes JSONL to stdout; diagnostics go to stderr. Events use the envelope `{"type":"...","data":...}`.

| Type | Data |
| --- | --- |
| `provider` | Tagged provider event: `text_delta` or `thinking_delta` (string), `tool_call_start` ({id, name}), `tool_call_delta` ({id, partial_json}), or `done` (Message). |
| `retry` | Diagnostic string marking abandonment of partial stream output. |
| `tool_start` | {id, name, args} |
| `tool_end` | {id, output, is_error} |
| `turn_end` | {turn, usage, cumulative, context_tokens, status} |
| `error` | Diagnostic string. |
| `result` | {text, usage, session, is_error}; final record of the prompt. |

A Message contains role, tagged content blocks (`text`, `thinking`, `tool_call`, `tool_result`), model, usage and stop reason. Usage contains integer token counts.

```json
{"type":"result","data":{"text":"Done.","usage":{"input":100,"output":2,"cache_read":0,"cache_write":0},"session":"a1b2c3d4","is_error":false}}
```

The result has the last assistant text for the prompt and total usage across its turns. Session is null with `--no-session` or before a session is created. JSON-mode errors and cancellation exit with code 1. In the REPL a result is emitted per turn; the process exits with code 1 if any turn failed.

## Limits

- No TUI. The interface is a line-based prompt.
- No native MCP support.
- No sandbox. Tools run with your user's privileges. Use a container or VM for untrusted work.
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

## License

[MIT](LICENSE).
