# harn

An ultra-light coding agent harness: four tools, a short prompt, and multiple model providers. One Rust crate, available as a library and a command-line binary. Supports API keys, local models, ChatGPT plan usage through Sign in with ChatGPT, and subscriptions through the official Claude Code CLI. Interactive mode and persistent harn conversations are planned.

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
       harn login chatgpt [--account EMAIL] [--new-account] [--no-browser]
       harn logout chatgpt [--account EMAIL]
       harn models chatgpt [--account EMAIL]

Options:

  -m, --model PROVIDER/MODEL  Model (config default or anthropic/claude-sonnet-5-5)
      --tools LIST            Comma-separated tools (default: read,write,edit,bash)
      --max-turns N           Maximum model turns (default: 100)
      --cwd DIR               Working directory (default: current directory)
      --account EMAIL         Select a saved ChatGPT email or account label
      --claude-permission-mode MODE  Claude CLI permission mode (default: acceptEdits)
      --claude-strip-api-key  Remove ANTHROPIC_API_KEY from the Claude child environment
  -q, --quiet                 Print final assistant text only
  -h, --help                  Print help
  -V, --version               Print version
```

Prompt arguments and piped stdin are combined. Assistant text streams to stdout; tool descriptions and token meters go to stderr. Ctrl-C cancels between stream lines or interrupts a running shell command; a second Ctrl-C exits immediately.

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

Set `ANTHROPIC_BASE_URL` to override the Anthropic endpoint, or `OPENAI_BASE_URL` (default `https://api.openai.com/v1`) to override the Responses endpoint. Custom providers may use `openai-chat`, `openai-responses`, or `anthropic` as their API. Provider aliases and defaults can be set in `~/.harn/config.json` (or `$HARN_HOME/config.json`):

```json
{
  "default_model": "local/my-model",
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
own tools or internal turns. In library use, repeated prompts on the same
harn Agent resume the Claude conversation. The CLI executable defaults to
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
