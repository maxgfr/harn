# harn

An ultra-light coding agent harness: four tools, a short prompt, and multiple model providers. One Rust crate, available as a library and a command-line binary. Phase 1 supports API keys and local models; subscription backends, interactive mode, and persistent conversations are planned.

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
```

```text
Usage: harn [OPTIONS] [PROMPT...]

  -m, --model PROVIDER/MODEL  Model (config default or anthropic/claude-sonnet-5-5)
      --tools LIST            Comma-separated tools (default: read,write,edit,bash)
      --max-turns N           Maximum model turns (default: 100)
      --cwd DIR               Working directory (default: current directory)
  -q, --quiet                 Print final assistant text only
  -h, --help                  Print help
  -V, --version               Print version
```

Prompt arguments and piped stdin are combined. Assistant text streams to stdout; tool descriptions and token meters go to stderr. Ctrl-C cancels between stream lines or interrupts a running shell command; a second Ctrl-C exits immediately.

### Model providers

| Prefix | API | Environment variable |
| --- | --- | --- |
| anthropic | Messages | `ANTHROPIC_API_KEY` |
| openai | Chat Completions | `OPENAI_API_KEY` |
| openrouter | Chat Completions | `OPENROUTER_API_KEY` |
| ollama | Local Chat Completions (port 11434) | None |
| lmstudio | Local Chat Completions (port 1234) | None |

Set `ANTHROPIC_BASE_URL` to override the Anthropic endpoint. Provider aliases and defaults can be set in `~/.harn/config.json` (or `$HARN_HOME/config.json`):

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

### Tools and context

- `read`: numbered text lines with offset and limit.
- `write`: create or replace a file.
- `edit`: apply unique, non-overlapping replacements against the original file.
- `bash`: run shell commands in the working directory, with timeout and cancellation. Full output is saved under `$HARN_HOME/tmp` (default `~/.harn/tmp`); the model receives a bounded preview. Environment variables with sensitive names are filtered by default.

Tools operate with the permissions of the current user; they are not sandboxed. Select only the tools needed for your task.

The system prompt includes global and project `AGENTS.md` (or `CLAUDE.md` where no `AGENTS.md` exists) and a short listing of available skills.

## License

[MIT](LICENSE).
