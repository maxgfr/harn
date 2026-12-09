# harn

An ultra-light coding agent harness: four tools, a short prompt, and multiple model providers. One Rust crate, available as a library and a command-line binary. Supports API keys, local models, ChatGPT plan usage through Sign in with ChatGPT, and subscriptions through the official Claude Code CLI. Supports interactive conversations, local session history, and machine-readable JSONL output.

## Install

```sh
brew install maxgfr/tap/harn
```

```sh
cargo install harn
```

## Usage

```sh
export ANTHROPIC_API_KEY=...
harn "Inspect this project and run its tests"
harn -m openai/gpt-5 --tools read,bash "Explain the build"
harn -m ollama/llama3.2 --cwd ./project "Summarize this repository"
cat task.txt | harn -q
harn login chatgpt
harn models chatgpt
harn -m chatgpt/MODEL_SLUG "Explain this repository"
harn -m claude-code/sonnet "Inspect the build"
```

```text
Usage: harn [OPTIONS] [PROMPT...]
       harn [OPTIONS] COMMAND

Models:
  anthropic/MODEL, openai/MODEL, openrouter/MODEL
  chatgpt/MODEL (sign in), claude-code/MODEL (official CLI)
  ollama/MODEL, lmstudio/MODEL, configured providers and aliases

Options:
  -m, --model MODEL           Provider/model or configured alias
  -c, --continue              Continue the latest session in this directory
  -r, --resume ID             Resume a session by ID prefix or path
      --no-session            Do not read or save a session
      --json                  Emit JSONL events and a final result
  -q, --quiet                 Print final assistant text only
      --tools LIST            Comma-separated tools (default: read,write,edit,bash)
      --max-turns N           Maximum model turns (default: 100)
      --cwd DIR               Working directory (default: current directory)
      --account EMAIL         Select a saved ChatGPT email or account label
      --claude-permission-mode MODE  Claude CLI permission mode (default: acceptEdits)
      --claude-strip-api-key  Remove ANTHROPIC_API_KEY from the Claude child environment
  -h, --help                  Print help
  -V, --version               Print version

Commands:
  sessions                    List sessions for the working directory
  doctor                      Check local setup without model calls
  login chatgpt [--account EMAIL] [--new-account] [--no-browser]
  logout chatgpt [--account EMAIL]
  models chatgpt [--account EMAIL]

Examples:
  harn                         Start an interactive session
  harn -c
  harn -m claude-code/sonnet 'Explain this project'
  cat task.txt | harn --json

Environment:
  HARN_HOME                   Config, credentials and sessions (default: ~/.harn)
  HARN_MODEL                  Default model (overrides config default)
  ANTHROPIC_API_KEY, OPENAI_API_KEY, OPENROUTER_API_KEY
  ANTHROPIC_BASE_URL, OPENAI_BASE_URL, HARN_CLAUDE_BIN, NO_COLOR

With no prompt on a terminal, enter the REPL (/help for commands).
Piped stdin is combined with prompt arguments. Ctrl-C cancels a turn.
```

Prompt arguments and piped stdin are combined. Assistant text streams to stdout; tool descriptions and token meters go to stderr. With no prompt and a terminal on stdin, harn starts a line-based interactive conversation. Ctrl-C cancels between stream lines or interrupts a running shell command; the REPL then returns to the prompt. At the prompt, press Ctrl-C twice within two seconds to exit (or Ctrl-D at any time while reading input).

### Sessions and interactive commands

Sessions are saved by default under
`$HARN_HOME/sessions/<sanitized-cwd>/<UTC YYYYMMDDThhmmss>_<8-hex-id>.jsonl`.
The files use owner-only permissions and contain the conversation, including tool
arguments and results; keep them private. Use `--no-session` for a conversation
that does not read or write transcript files. Bash output spools and Claude's
own session storage are independent of this setting.

- `harn -c` resumes the latest updated session in the current working directory.
- `harn -r ID` resumes by unique ID prefix or JSONL file path, in its original directory.
- `harn sessions` lists session IDs, UTC creation dates, current models, and first
  user lines (up to 60 characters).
- The resumed session's model is reused unless explicitly overridden with `-m`.

Each JSONL record is flushed after writing: the initial `session` header
(version, id, cwd, created, model), followed by `message` records containing
the serialized shared Message, `model_change`, `compaction` and
`claude_session` records as applicable. An incomplete final line is ignored
during replay and removed before the next append. Compaction preserves the
old transcript on disk while replacing the active context; it is not deletion
or redaction.

In the REPL, end a line with a backslash to continue on the next line.

| Command | Action |
| --- | --- |
| `/model PROVIDER/MODEL` | Switch model; aliases work and compatible history is retained. |
| `/models` | Show provider routes and configured aliases. |
| `/login chatgpt` | Sign in to ChatGPT. |
| `/new` | Start a fresh conversation with the current model. |
| `/sessions` | List sessions for this directory. |
| `/compact [focus]` | Ask the current model for a concise handoff without tools; replace active history only on success. |
| `/tools` | Show selected native tools. |
| `/help` | Show REPL commands. |
| `/quit` | Exit (also Ctrl-D). |

For scripted REPL tests, set `HARN_FORCE_REPL=1` or use the hidden `--repl` flag.
This reads piped input line by line instead of treating it as one prompt.

### JSON output

`harn --json "Explain this repository"` writes only JSON objects, one per
line, to stdout; diagnostics go to stderr. JSON output takes precedence over
`--quiet`. Events have the stable envelope `{"type": "...", "data": ...}`.

| type | data |
| --- | --- |
| `provider` | Provider event, itself `{"type": "...", "data": ...}`: `text_delta` or `thinking_delta` (string), `tool_call_start` ({id, name}), `tool_call_delta` ({id, partial_json}), or `done` (Message). |
| `tool_start` | {id, name, args} |
| `tool_end` | {id, output, is_error} |
| `turn_end` | {turn, usage, cumulative, context_tokens, status} |
| `error` | Diagnostic string. |
| `result` | {text, usage, session, is_error}; final record of the prompt. |

Message objects contain `role`, `content` (tagged text, thinking,
tool_call or tool_result blocks), `model` ({provider, model} or null),
`usage` and `stop_reason`. Usage consists of integer token counts
`input`, `output`, `cache_read`, and `cache_write`. The final result
contains the last assistant text for this prompt, cumulative usage across
its model turns, and the session ID (null with `--no-session` or before a
session is created). A one-shot error or cancellation exits with code 1;
the interactive REPL emits a result for each turn and returns to the prompt
(exiting with code 1 if any JSON-mode turn failed).

Example final record:

```json
{"type":"result","data":{"text":"Done.","usage":{"input":100,"output":2,"cache_read":0,"cache_write":0},"session":"a1b2c3d4","is_error":false}}
```

### Setup diagnostics

Run `harn doctor` to check that harn's home is writable, which default model
is selected, whether API key variables are present (never their values),
ChatGPT sign-in metadata (token expiry and plan scope), the official Claude
CLI version, Ollama's local version endpoint, and bash. It does not make
model calls, refresh credentials, or verify remote API keys. The Claude
CLI's own sign-in is not checked; a working CLI is considered an available
route. The command exits 0 if at least one route appears usable, otherwise 1.

### Model providers

| Prefix | API | Environment variable |
| --- | --- | --- |
| anthropic | Messages | `ANTHROPIC_API_KEY` |
| openai | Responses | `OPENAI_API_KEY` |
| chatgpt | Responses (ChatGPT plan) | Sign in with ChatGPT |
| claude-code | Official Claude CLI | Claude CLI's own authentication |
| openrouter | Chat Completions | `OPENROUTER_API_KEY` |
| ollama | Local Chat Completions (port 11434) | None |
| lmstudio | Local Chat Completions (port 1234) | None |

Set `ANTHROPIC_BASE_URL` to override the Anthropic endpoint, or `OPENAI_BASE_URL` (default `https://api.openai.com/v1`) to override the Responses endpoint. Custom providers may use `openai-chat`, `openai-responses`, or `anthropic` as their API. Custom providers, model aliases and defaults can be set in `~/.harn/config.json` (or `$HARN_HOME/config.json`):

```json
{
  "default_model": "local/my-model",
  "aliases": { "sol": "chatgpt/gpt-6.2-sol" },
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

Set `HARN_MODEL` to override the configured default; `-m` overrides both.
If neither is set, the default is `anthropic/claude-sonnet-5-5`. Aliases can
be used with `-m`, `HARN_MODEL`, and `/model`.

### Subscription backends

**ChatGPT.** Run `harn login chatgpt` to authorize harn in your browser, then
`harn models chatgpt` to list the model slugs available to your plan. Use
`--no-browser` to open the printed authorization URL manually. Repeat login
to reauthorize the active registration, or use `--new-account` to add another
account/workspace. `--account EMAIL` selects a saved registration for login,
logout, model listing, or inference; use the unique label printed at sign-in
if several workspaces share the same email.

Credentials are saved atomically with owner-only permissions in
`$HARN_HOME/auth.json` (default `~/.harn/auth.json`), with a separate stable
`host_id`. harn refreshes tokens automatically and never falls back to API-key
billing. `harn logout chatgpt` revokes the renewable session and removes its
local tokens, retaining the registration for later sign-in. Review or change
plan usage at [ChatGPT Settings → Usage](https://chatgpt.com/settings/usage).
`HARN_OPENAI_AUTH_BASE` overrides the authorization origin for local testing;
do not direct real credentials to an untrusted endpoint.

**Claude Code.** Install and sign in to the official `claude` CLI yourself.
harn delegates requests to that CLI and never reads Claude credentials or
implements Anthropic OAuth. Claude performs its own tool execution and
permission checks; harn displays its tool events, text, token usage and reported
cost. The native `--tools` and `--max-turns` settings do not limit Claude's
own tools or internal turns. Repeated prompts on the same Agent and resumed harn sessions reuse the Claude
conversation ID. Model switches or compaction begin a fresh Claude conversation
with a handoff from the active harn transcript. The CLI executable defaults to
`claude` on PATH; override it with `HARN_CLAUDE_BIN`. If
`ANTHROPIC_API_KEY` is set, Claude may use API billing instead of the
subscription; `--claude-strip-api-key` removes it only from the child.

Set Claude's permission mode on the command line with
`--claude-permission-mode MODE` or in config (command-line option wins):

```json
{
  "claude_code": {
    "permission_mode": "acceptEdits",
    "args": ["--no-chrome"]
  }
}
```

### Tools and context

- `read`: numbered text lines with offset and limit.
- `write`: create or replace a file.
- `edit`: apply unique, non-overlapping replacements against the original file.
- `bash`: run shell commands in the working directory, with timeout and cancellation. Full output is saved under `$HARN_HOME/tmp` (default `~/.harn/tmp`); the model receives a bounded preview. Environment variables with sensitive names are filtered by default.

Tools operate with the permissions of the current user; they are not sandboxed. Select only the tools needed for your task.

The system prompt includes global and project `AGENTS.md` (or `CLAUDE.md` where no `AGENTS.md` exists) and a short listing of available skills.

## License

[MIT](LICENSE).
