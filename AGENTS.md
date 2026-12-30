# harn contributor instructions

harn is an ultra-light coding agent harness built as a single Rust crate with a library and a CLI. Its goal is a tiny model-facing side, multiple model providers and minimal overhead. The default freehand mode gives the model one bash tool, an editable context file and a meter; `--mode tools` adds read, write and edit.

## Architecture

Modules:

- `src/message.rs` defines shared messages and tool calls.
- `src/provider/{sse,anthropic,openai_responses,openai_chat}.rs` handle streaming events and model provider protocols.
- `src/backend/claude_code.rs` delegates Claude subscription requests to the official CLI.
- `src/auth.rs` and `src/auth/{login,transport}.rs` handle ChatGPT sign-in, credential storage and HTTP authentication. `src/auth/oidc.rs` verifies ID tokens.
- `src/config.rs` resolves the home directory, model aliases and provider configuration, validates `harn config set` edits, lists the Anthropic-compatible presets and stores keys saved with `harn key set` (`src/cli/keys.rs`). `src/cli/doctor.rs` also picks the first usable route when no model is configured.
- `src/tools/{bash,read,write,edit}.rs` implement the tools. Freehand exposes only bash.
- `src/sandbox.rs` and `src/sandbox/` own opt-in native tool confinement. Keep policy enforcement in child processes. Linux uses Landlock plus Bubblewrap read-only mounts and seccomp for offline commands. macOS uses the system Seatbelt launcher.
- `src/provider/ollama.rs` checks loaded model context through the Ollama metadata API.
- `src/agent.rs` owns the agent loop. `src/agent/meter.rs` tracks turn and session costs and closes pending calls on budget stops. `src/agent/hooks.rs` gates native lifecycle events and tool-result publication. `src/agent/tool_batch.rs` runs eligible read batches concurrently.
- `src/agent/freehand.rs` synchronizes editable context, validates history, records the runtime mode, moves lines typed mid-turn (`Agent.steer`) into the conversation and appends the native Freehand meter with the budget and turns left. `src/prompt_freehand.md` describes its runtime, the project notes (`context::notes_path`, loaded once per session) and, when the CLI exports `$HARN` through `ToolCtx.extra_env`, helper runs whose costs `Meter::collect_helpers` adds to the session from `<id>.helpers` next to the transcript. Window overflow uses `src/agent/compaction.rs`, which carries the current request over verbatim (`Agent::current_request`).
- `src/hooks/` owns command discovery, dialect projections, decisions, subprocess supervision and the project trust manifest. `src/cli/hooks.rs` handles trust review and hook listings.
- `src/permissions.rs` evaluates native permission rules on original and effective calls. Bind file operations to the checked target in the tool process, including sandbox helpers.
- `src/agent/shell.rs` runs a command the user typed after `!`, through the bash tool and the hooks that screen submissions and results, and leaves the model a bounded note. `src/cli/shell.rs` echoes its output.
- `src/customization.rs` loads prompt files and slash templates from user sources and verified project bytes. Expand templates once before submission hooks.
- `src/context.rs` and `src/prompt.md` assemble the stable prompt prefix, compact skill index and session environment. Skill discovery and explicit invocation live in `context.rs`.
- `src/pricing.rs` resolves rates and context tiers. `src/pricing/catalog.rs` refreshes the private daily price cache from models.dev and OpenRouter or the llm-models CLI.
- `src/session/accounting.rs` recovers per-turn usage, reported costs and the saved prompt. `src/cli/usage.rs` groups session usage by UTC day, month, model or session.
- `src/session.rs` owns conversation transcripts, titles and mode records. `src/session/discovery.rs` resolves saved conversations by ID or path and lists them. `src/history.rs` stores accepted CLI prompts, rotates the JSONL file and ranks entries for editor recall.
- `src/cli/history.rs` lists and clears prompt history. `src/cli/editor.rs` handles key decoding, editing, reverse search, the status lines under the prompt, Shift+Tab and the full-screen picker. `src/cli/editor/view.rs` measures characters, wraps the prompt into rows and draws it over the previous one, also after a resize. `src/cli/editor/menu.rs` holds the list under the prompt: commands after `/` and project files after `@`, read once per prompt on a thread. Plain terminals (`NO_COLOR`, `HARN_PLAIN`) keep the single row of `Editor::render`. `src/cli/editor/tty.rs` owns the termios guard, terminal I/O, what a signal handler needs to restore the terminal and the Esc watcher that runs during turns (`App::watched_turn` is the one way to start a turn with a terminal).
- `src/cli/signals.rs` owns Ctrl-C, SIGTERM and SIGHUP. A signal during a turn cancels it, because commands, helpers and the Claude CLI live in their own process groups; `tools::end_group` asks each group to end before it kills it. Handlers only make async-signal-safe calls.
- `src/cli/{mod,args,output,repl,doctor}.rs` implement CLI dispatch, arguments, output, interactive commands and setup diagnostics.
- `src/cli/sessions.rs` lists, picks, exports and removes conversations. `src/cli/undo.rs` snapshots the work tree in a private git index before and after each interactive turn for `/undo`, `/diff` and the changes in the closing line. `src/cli/models.rs` lists the models usable on this machine for `/model`, `/models` and `harn model`. `src/cli/markdown.rs` renders and wraps Markdown for terminals; `src/cli/ui.rs` holds the spinner, tool previews and failure lines; `src/cli/output.rs` hides successful tool calls in the default clear display (`/verbose` or `display: verbose` restores them). Keep piped, `--json` and `-q` output byte-identical. `tests/terminal.rs` runs the styled prompt in a pseudo-terminal and compares the screen.
- `src/cli/mcp.rs` is the MCP server of `harn mcp`: one tool, both protocol eras, one `--json` child process per call. The options of the server are limits; a caller must never raise them. Only protocol messages go to stdout. `HARN_PARENT` lets a run stop when its server dies.
- `src/lib.rs` exposes the library; `src/main.rs` is the binary entry point.

`skills/harn/SKILL.md` is the skill that lets Claude Code and Codex delegate to harn, next to `harn mcp`; it is outside the crate package. The static website lives in `site/` and deploys through GitHub Pages. `BENCHMARKS.md` explains the measured results. The reproducible fixtures, checkers, runner and published data live in `bench/`. Both directories are outside the crate package.

## Invariants

1. Keep the dependency set tiny; prefer the standard library.
2. Do not introduce an async runtime.
3. Never implement or use Claude OAuth. Claude subscriptions are supported only through the unmodified official `claude` CLI. Never read Claude credentials from `~/.claude`, keychain entries, or call Anthropic with OAuth tokens.
4. Maintain compatibility with Rust 1.89 or newer.
5. Native routes own harn hooks. The delegated Claude CLI owns all of its lifecycle events and executes zero harn hooks.
6. Allowed reads under `~/.claude` are exactly the `hooks` and `disableAllHooks` keys of `settings.json` (Claude import only), `skills/*/SKILL.md` frontmatter, and `commands/**/*.md` (Claude import only). Never read credentials, tokens or keychain entries.
7. Approve only one effective native call at a time. With no rule or hook requesting approval, keep the default automatic behavior.
8. Screen submissions before history and executed tool results before ToolEnd, session storage and provider requests. Keep rewritten tool inputs private to execution and trusted hooks.

## Changing behavior

- Add regression tests for user-facing behavior changes.
- Keep CLI help, README and the website synchronized when behavior changes. Derive benchmark claims from the published results and update BENCHMARKS.md, the README and the website together.
- Keep the library and binary in a single crate.

## Required gates

```sh
cargo fmt --all -- --check
cargo clippy --all-targets --all-features -- -D warnings
cargo test --locked
cargo build --release --locked
```

Linux sandbox integration tests require Landlock ABI 3+, Bubblewrap at `/usr/bin/bwrap`, and usable namespaces. Run `cargo test --locked --test sandbox -- --ignored` locally to check external HTTPS with shell networking enabled and disabled.

CI runs on Linux and macOS, checks the minimum supported Rust version, and smoke-tests the release binary with `--version`.

## Release process

Automated via semantic-release on every push to `main`:

1. Use Conventional Commits. `feat:` releases a minor version, `fix:` and `perf:` release a patch, and a `BREAKING CHANGE:` footer releases a major version. Non-release commits such as `docs:`, `test:`, and `ci:` do not publish.
2. The semantic-release workflow runs the Rust gates before analyzing commits.
3. `.version-hook.sh` updates `Cargo.toml` and `Cargo.lock`. Semantic-release updates `CHANGELOG.md`, creates the release commit and `v<crate-version>` tag, records the registry policy and creates a draft GitHub release. The registry job publishes the prepared SHA to crates.io through trusted publishing (GitHub OIDC, `crates-io` environment limited to main). crates.io rejects API tokens for harn, so never add a `CARGO_REGISTRY_TOKEN` secret.
4. A successful semantic release calls `release.yml` synchronously. It checks the tag against the crate version, builds the four macOS and Linux binaries, creates individual `.sha256` files and `checksums.txt`, attaches them, and then publishes the release.

Never edit the crate version or create release tags by hand. Use the manual dispatch of `release.yml` to rebuild the assets of an existing tag. If semantic-release fails after preparing the version or tag, use `recover-release.yml` with the expected `v<version>` and the prepared release commit SHA to reconcile the tag and draft release before rebuilding the assets.
