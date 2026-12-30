# harn

A coding agent for your terminal, in one Rust binary.

Give harn a task in your working directory. By default the model gets one shell tool, its own editable context and a meter of tokens, cost and time, and decides the rest, as in [Microsoft FreeHand](https://github.com/microsoft/FreeHand). harn streams the answer and saves a readable transcript you can resume with another model. Choose an API key, a local model, your ChatGPT plan or Claude Code's official CLI.

[Website](https://harn.maxgfr.fr/) · [Quick start](#quick-start) · [Benchmark results](BENCHMARKS.md) · [FAQ](#faq)

```console
$ harn -m chatgpt/gpt-6.2-sol --reasoning high --no-session "Read a.txt and reply with its content only."
turn 1 · ctx 769 · in 743 (cache 0) · out 26 · plan · cache 0.0% · ≈$0.0017 api-equiv · session ≈$0.0017 api-equiv
● bash: Read a.txt
hello harn
turn 2 · ctx 846 · in 839 (cache 0) · out 7 · plan · cache 0.0% · ≈$0.0017 api-equiv · session ≈$0.0035 api-equiv
```

Recorded December 10, 2026 with output piped. The answer streams to stdout; tool lines and meters go to stderr. On a terminal harn renders Markdown and runs tool calls behind a spinner that names each action.

## Why harn

- **Same pass rate, far less context.** Across 10 scored repository tasks with three attempts each, freehand harn, four-tool harn and Codex CLI all passed 30/30 with gpt-6.2-sol. Freehand sent 268k input tokens, four-tool harn 460k and Codex 2.90M, and freehand had the lowest median wall time (24.9 s). [Benchmarks](BENCHMARKS.md#freehand-four-tools-and-codex)
- **Small installation.** The v2.5.2 macOS arm64 release binary is 4.51 MiB. [Footprint](BENCHMARKS.md#cli-footprint)
- **Quick to launch.** A warm `--version` launch of a December 9 build took 4.3 ms at the median. Peak startup RSS was 6.05 MiB. [Startup measurements](BENCHMARKS.md#cli-footprint)
- **A loop you can inspect.** Freehand mode gives the model one Bash tool; `--mode tools` adds read, write and edit. JSONL sessions keep the messages and tool results. [Modes](#modes) · [Tool and session checks](BENCHMARKS.md#live-verification)
- **Bring your model.** Use compatible API endpoints, run a local model offline, or sign in with a supported plan. [Routes tested](BENCHMARKS.md#method)
- **Yours to shape.** Claude Code- and Codex-compatible [hooks](#lifecycle-hooks) work with secretgate. Configure [permission rules](#permissions), [SYSTEM.md and Markdown slash commands](#custom-prompts-and-commands), the optional [sandbox](#safety) and [prompt history](#prompt-history).

harn takes inspiration from [Pi](https://github.com/earendil-works/pi) and [Microsoft FreeHand](https://github.com/microsoft/FreeHand).

## Install

```sh
brew install maxgfr/tap/harn
cargo install harn --locked
```

Pick one install command above, or download a prebuilt binary. [Releases](https://github.com/maxgfr/harn/releases)

| Platform | Asset |
| --- | --- |
| macOS Apple Silicon | `harn-macos-arm64` |
| macOS Intel | `harn-macos-x64` |
| Linux x86-64 | `harn-linux-x64` |
| Linux ARM64 | `harn-linux-arm64` |

Each binary has a matching `.sha256` file. The release also includes `checksums.txt`. Verify the download, make it executable and put it on your PATH.

The crate is on [crates.io](https://crates.io/crates/harn), which also makes harn usable as a library.

## Quick start

Run these commands in the directory you want harn to work on.

**API key.** With `ANTHROPIC_API_KEY` set in your shell:

```sh
harn -m anthropic/claude-sonnet-5-6 "Run the tests and explain any failures"
```

**ChatGPT plan.** Sign in, list the models available to your account, then select one.

```sh
harn login chatgpt
harn models chatgpt
harn -m chatgpt/gpt-6.2-sol "Explain this project"
```

**Claude plan.** Install and sign in to the official Claude CLI, then run:

```sh
harn -m claude-code/sonnet "Explain this project"
```

For a local model already loaded in Ollama, try `harn -m ollama/qwen3` (replace `qwen3` with a tool-capable name from `ollama list`). Run `harn doctor` to check your setup.

Without `-m`, harn uses the first route it finds: an Anthropic key, a ChatGPT sign-in, an OpenAI or OpenRouter key, then a signed-in Claude CLI. To fix your choice, run `harn model` and pick from the models usable on this machine, or name one: `harn model chatgpt/gpt-6.2-sol`.

## Use

### One-shot and interactive use

```sh
harn "Run the tests and explain the failures"
harn -m openai/gpt-6.2-sol --reasoning high --tools read,bash "Explain the build"
harn -m ollama/qwen3 --cwd ./project "Summarize this repository"
cat task.txt | harn -q
```

With no prompt on a terminal, harn starts the REPL. The editor runs when both stdin and stdout are terminals. Use `--repl` to read commands and backslash-continued prompts from a pipe. Without it, piped text is always a prompt, even when it starts with `/`.

| REPL keys | Action |
| --- | --- |
| Enter | Submit the prompt. Bracketed paste inserts all lines for editing. |
| Alt+Enter, Ctrl-J or a trailing backslash | Add a line. Shift+Enter works too in terminals set to send it as its own sequence; harn does not switch that on. |
| Left / Right | Move one character, or one word with Alt or Ctrl. |
| Home / End or Ctrl-A / Ctrl-E | Move to the start or end of the line. |
| Backspace / Delete | Erase the previous or next character. |
| Ctrl-U / Ctrl-K | Erase from the cursor to the start or end. |
| Ctrl-W | Erase the previous word. |
| Up / Down | Move between the lines of the prompt, then recall unique prompts, newest first in this directory, then from other directories. Down returns to the unfinished line. |
| Ctrl-R | Search history as you type. Press Ctrl-R again for an older match, Enter to edit the match, or Esc / Ctrl-G to return to the draft. |
| `/` or `@` and letters | List up to six commands (built-ins, custom commands and skills) or project files under the prompt. Up / Down choose, Tab inserts, Enter runs the command or inserts the file, Esc closes the list. |
| Tab | Without a list, complete a slash command. Press Tab again to cycle through matches. |
| `!command` | Run a shell command yourself. |
| Esc | Close the list, or cancel a running turn. Keys typed while the turn runs stay for the next prompt. |
| Ctrl-C | Clear the line or cancel a running turn. At an empty prompt, a second Ctrl-C within two seconds exits. |
| Ctrl-D | Exit on an empty line. |

```sh
harn
harn -c                         # continue the latest local session
harn -r a1b2c3                   # resume by unique ID prefix or JSONL path
harn resume                      # pick from recent conversations in this directory
harn --no-session "Explain the project"
harn --json "Run the tests"      # one JSON object per line
harn sessions --search parser    # titles and first prompts; --json for scripts
harn sessions rm a1b2c3
harn history --all -n 10 "release"
harn doctor
```

A resumed session uses its original working directory, model and mode unless you change them with `-m` or `--mode`. Sessions are saved by default. `--no-session` disables harn transcript storage, so `/resume` is refused there. Prompt history, Bash spools and Claude Code’s own storage are independent.

| REPL command | Action |
| --- | --- |
| `/mode [freehand\|tools]` | Show or switch the native runtime mode. The transcript records the switch. |
| `/model [PROVIDER/MODEL]` | Switch model (aliases work too). Without a name, pick on a full-screen list of the models usable on this machine. |
| `/reasoning LEVEL` | Set reasoning effort for subsequent turns; omit LEVEL to show the current setting. |
| `/models` | List the models usable on this machine: the ChatGPT plan, the Claude CLI, saved or exported keys, local Ollama models and aliases. |
| `/login chatgpt` | Sign in to ChatGPT. |
| `/new` | Start a fresh conversation. |
| `/clear` | Clear the screen and its scrollback, then start a fresh conversation. Off a terminal it is `/new`. |
| `/verbose` | Toggle between the clear display and one line per tool call with the turn meters. |
| `/notes [rm]` | Show, or delete, the notes the model keeps for this project. |
| `/skills`, `/<skill-name> [args]` | List skills or ask the model to read and apply one. |
| `/sessions [QUERY]` | List conversations in this directory, filtered by title or first prompt. |
| `/resume [ID]` | Pick a recent conversation, or open ID, and continue it. |
| `/rename TITLE` | Name the current conversation. Listings and pickers show the title. |
| `/export [PATH]` | Write the active conversation as Markdown, without reasoning. The default `harn-ID.md` is never overwritten; an explicit PATH is replaced. After compaction or a context edit the export shows the active history; the JSONL transcript keeps the original record. |
| `/history [QUERY]` | List the last 20 matching prompts in this directory. |
| `/compact [focus]` | Summarize active context without tools. A count goes to stderr and the summary stays in the transcript. |
| `/undo` | In a Git repository, revert the files the last turn changed or created, then tell the model on the next prompt. Those files return to their state before the turn, your later edits to them included. Other files stay as they are. harn lists what it reverted; a path it could not revert stays available for another `/undo`. |
| `/diff` | In a Git repository, show what the last turn changed: up to 400 lines. |
| `/tools` | Show selected native tools. |
| `/help` | Show commands, skills and shadowed names. |
| `/quit` | Exit. |

The file list holds what Git tracks or does not ignore. Outside Git it holds up to 20,000 files, without hidden folders. Letters may be scattered: `@edtty` finds `src/cli/editor/tty.rs`. harn inserts the path only, and the model opens the file if it needs it. The lists appear in styled terminals; with `NO_COLOR` or `HARN_PLAIN` the prompt stays on one row.

`!git status` runs in the shell without a model turn, in the working directory, with the same sandbox and environment as the model's bash tool, and shows its output as it comes. Esc or Ctrl-C stops it. The model reads the command and its output, cut to the first and last 4,000 characters, with your next prompt. Permission rules cover the model's calls, not yours. Submission hooks screen the command and `PostToolUse` hooks screen what the model reads. The command is saved in the prompt history. A command cannot ask for input: its stdin is empty.

Write `@path.png` (or `.jpg`, `.jpeg`, `.gif`, `.webp`) in a prompt to send that image with it, for example `harn "Why is the layout broken in @shot.png?"`. Paths are relative to the working directory or start with `~/`. Quote a path with spaces: `@"my shot.png"`.

Pickers (`/model`, `/resume`, `harn model`, `harn resume`) take the whole screen: arrows move, typing filters, Enter chooses and Esc cancels. The conversation itself stays in the terminal's scrollback, so its own search (Cmd+F) works on it.

Under the prompt, dim status lines show the model, reasoning, mode, directory and Git branch with its diff size, then context use, tokens, cache and session cost, then the approval mode. Shift+Tab switches between **auto**, the default, where tools run as the permission rules allow, and **ask**, where every native tool call waits for your approval.

While a turn runs, type a line and press Enter to steer it: the last row shows what you type, also while the answer streams, and the model reads the line, marked `[user, while you work]`, before its next request. Esc cancels the turn, a skill, a custom command or `/compact`. With a `UserPromptSubmit` hook, or on the `claude-code` route, nothing is injected mid-turn: lines the model did not read come back at the next prompt, so hooks still screen every submission.

Text streams to stdout. Tool descriptions and usage meters go to stderr. When stdout and stderr are both terminals, harn renders Markdown line by line and wraps it to the terminal width: headings, bold, italics, strikethrough, inline code, links, code blocks with a gutter and their language, bullet, numbered and task lists with hanging indents, quotes and aligned tables. The default **clear** display keeps the scrollback to prompts and answers: tool calls run behind a spinner that names the current action, a failed call prints one red line, and a dim `· 3 commands · 42s · 2 files +14 −3` closes the turn, with the changed files and lines in a Git repository. The status lines replace the per-turn meter. `/verbose`, or `harn config set display verbose`, shows one line and a preview per tool call and the meters instead. Piped, `--json` and `-q` output stay plain. `-q` (`--quiet`) prints only the final assistant text. `--json` takes precedence over quiet mode. Piped stdin is combined with prompt arguments: harn reads it to the end first. When a caller leaves stdin open on a socket and sends nothing for three seconds, harn goes on without it. A silent pipe is waited for, with a note on stderr; add `</dev/null` when there is no input. `-q` and the JSON `result` leave out what a model labels as progress before its answer.

`harn doctor` checks the writable home directory, default model, API key presence (not values), saved keys included, ChatGPT sign-in status, Claude CLI version, loaded Ollama context sizes, native sandbox availability, configured providers and bash. It does not make model calls, refresh credentials or validate remote API keys. Exit code 0 means at least one route appears usable; 1 means none does.

Set `HARN_DEBUG_REQUESTS=/path/to/directory` to save one owner-only JSON file per native model request attempt. Each file contains the request body and the names of the headers harn set. Credential fields, encrypted reasoning and recognized token-like strings are redacted. Dumps can contain source code, prompts and tool results.

Run `harn --help` for all options, including `--sandbox`, `--no-network`, `--max-tokens`, `--reasoning`, `--max-cost`, `--max-turns` (default 100, automatic compactions included), `--tools`, `--cwd`, and `--account`. Set `NO_COLOR` or `HARN_PLAIN=1` to disable terminal styling.

### Prompt history

harn stores accepted prompts locally in plain text in `$HARN_HOME/history.jsonl` (default `~/.harn/history.jsonl`, mode `0600`). Each line contains the Unix timestamp, absolute working directory, harn session ID or null, provider/model, and prompt text. One-shot prompts and prompts sent through the official Claude CLI are included. When a new entry would take the file above 2,000 entries, harn atomically keeps the newest 1,000.

Native submission hooks run before recording. A hook that blocks a prompt prevents it from entering history. An accepted `updatedPrompt` replaces the typed text in history. Otherwise custom commands keep their typed `/name args` spelling. Host commands such as `/model` and `/quit` are excluded.

Set `"history": false` in `$HARN_HOME/config.json` or run with `HARN_HISTORY=0` to disable recording and editor recall. History stays enabled with `--no-session`. To inspect or erase previously saved prompts, use these commands.

```sh
harn history                     # Last 20 prompts in this directory, newest last
harn history --all -n 5 "test"    # Substring match across directories
harn history --json              # One raw JSON object per line
harn history --clear             # Confirm at the terminal
harn history --clear --yes       # Skip confirmation, including in scripts
```

Text rows show UTC time, a session ID prefix when available, and the first line of the prompt. Use `harn -r <session>` to resume.

## Modes

**Freehand (default).** The model gets one Bash tool, an editable copy of its conversation and a meter. It chooses how to work and what to remember. The design follows [Microsoft FreeHand](https://github.com/microsoft/FreeHand). In the December 10 benchmark it matched the four-tool mode's pass rate with 42% fewer input tokens. [Results](BENCHMARKS.md#freehand-four-tools-and-codex)

**Tools.** `--mode tools` provides read, write, edit and Bash, as in harn 1.x. `--tools LIST` selects native tools and implies this mode unless `--mode freehand` is given. Freehand requires `bash` in the list.

The command line (`--mode`, `--freehand`, `--tools`) wins, then the mode recorded in a resumed conversation, then `HARN_MODE`, then `"mode"` in `config.json`. Conversations from before harn 2.0 resume in tools mode. In the REPL, `/mode tools` or `/mode freehand` switches and records the change. The delegated Claude CLI manages its own runtime.

harn saves `<session-id>.context.json` beside the session transcript. Bash can edit its JSON messages. harn validates the edit, keeps the current turn's new messages, and tells the model what it loaded. Resuming a session replays the adopted history. With `--no-session`, the editable file lives in a private temporary directory until exit. If a provider rejects the edited history with a 4xx error about the messages, harn restores the previous history and retries once.

The meter is appended after each turn so ordinary turns share a cacheable prefix. It gives the context size and, when the window is known, its share of it, then tokens, cost and time. When you set `--max-cost` (or `max_cost_usd`) it adds the budget left, and with `--max-turns` the turns left, so the model can trim its context, delegate or wrap up before a limit stops it. harn still stops at the limit. Changing earlier messages can reduce subsequent input and also invalidate part of the provider's cache. Cost is an estimate when rates are available. ChatGPT plan costs show the API equivalent. Freehand compacts automatically only as a last resort, once, when the estimated next input exceeds a known window or the provider reports overflow.

**Project notes.** The model keeps durable notes for each project, such as how to build and test, conventions and pitfalls, in `$HARN_HOME/notes/<project>.md`, where the project is the Git root or else the working directory. A freehand session loads them into its prompt once, capped at 8 KiB, and keeps that copy when you resume it, so the prompt prefix stays cacheable. New sessions read the latest notes. They live under harn's home, never in the repository, so a checkout cannot plant them, and `--sandbox` keeps that directory writable. `harn notes` prints them and `harn notes rm` deletes them.

**Helpers.** Bash receives `$HARN`, the path of the running harn, with `HARN_MODEL`, `HARN_ACCOUNT` (the ChatGPT account, when you chose one), `HARN_DEPTH`, `HARN_HOME` and the budget. For a self-contained subtask the model can run `"$HARN" -q --no-session "TASK"`: a helper with a fresh context and the same model, whose stdout is the answer. Several can run in the background. Each helper may spend what is left of `--max-cost` when it starts, and reports its cost after each turn. The parent adds it to its session cost, budget included. In a saved session that also holds for a helper that finishes after the parent: the next resume counts it. Helpers that run at the same time do not see each other's spending until the parent's next turn. A helper that cannot price its work makes that session cost unknown. Calls of one answer that run one after the other each get what the last one left, and none starts once the budget is used up. With `--sandbox` there are no helpers, since the shell cannot write to harn's home. A helper may start helpers of its own; past that depth harn refuses to start. The shell filters API-key variables, so helpers authenticate with keys saved by `harn key set`, a ChatGPT sign-in or the Claude CLI.

Bash runs as a login shell (`bash -lc`) in freehand mode. A redirected background job such as `nohup CMD > LOG 2>&1 &` outlives the call and can be polled later. Both modes use the same full-auto native execution and permission rules. Use `--sandbox` or run harn in a container to confine shell commands. With a persistent sandboxed session, the shell edits a private temp copy that harn synchronizes with the session file. Linux's per-command PID sandbox ends detached jobs when the command exits.

## Safety

The sandbox is off by default. Run `harn --sandbox --cwd ./project` to confine native shell commands, their descendants, and the `write` and `edit` tools. They can write in the workspace, the system temporary directories and the current session’s spool directory. Files elsewhere remain readable with your usual permissions. Shell networking is enabled by default.

Use `harn --sandbox --no-network` for offline shell commands. Provider requests, session persistence and authentication run in the parent harn process. The Claude Code backend manages its own tools and sandbox. harn prints a note when its sandbox flags are used with that backend.

Set `HARN_SANDBOX=workspace` or add `{"sandbox":"workspace","network":false}` to `$HARN_HOME/config.json`. The CLI sandbox setting takes precedence over the environment, then config. Either `--no-network` or `"network":false` also enables confinement on its own.

macOS uses the system `/usr/bin/sandbox-exec`. Linux requires Landlock ABI 3 or newer and the system `/usr/bin/bwrap` (Bubblewrap) with usable namespaces. Read-only mounts protect file metadata operations outside the writable roots, and a seccomp filter blocks socket creation when networking is disabled. Run `harn doctor` to probe the installed sandbox. Strict mode stops before sending the prompt if setup fails. `--sandbox=best-effort` explicitly allows an unconfined run after a startup warning, including shell network access.

Use a container or VM for untrusted projects. The workspace may include executable code and configuration, and the assistant can read files outside it. Choose a narrow workspace and keep credentials and `HARN_HOME` outside the writable roots.

### Permissions

Native tools run automatically by default. To require approval or block a call, add `permissions` to `$HARN_HOME/config.json` or a trusted project’s `.harn/config.json`. Both files contribute rules. A matching deny wins over an ask, and an ask wins over an allow. harn checks the original arguments before running pre-tool hooks and checks the effective arguments again after a rewrite. The stricter decision applies.

```json
{
  "permissions": {
    "allow": ["Bash(npm run test *)"],
    "ask": ["Bash(git push:*)"],
    "deny": ["Read(~/.ssh/**)", "Edit(./secrets/**)"]
  }
}
```

A bare tool name matches every call to that tool. `Write` covers file creation and replacement. `Edit` covers writes and edits, including batch edits. `MultiEdit` selects batch edits. File patterns match the whole path, case-sensitively. A single `*` stays within a component, and a `**` component spans zero or more directories. Relative paths and `./` start at the tool’s working directory, `~/` at the user’s home, `/` at the settings root (the project root or `$HARN_HOME`), and `//` at the filesystem root. Checks cover both the lexical path and the resolved destination, including the parent of a new file. File rules govern the native file tools. Bash processes have the filesystem access granted by the OS sandbox.

Bash rules match literal argument sequences. A trailing ` *` or `:*` also matches additional whole arguments. For example, `git push:*` matches `git push origin main` and leaves `git pushx` unmatched. Quoting preserves argument boundaries. Ordinary leading environment assignments are skipped. Bash rules are best-effort guard rails on command text. Use `--sandbox` for an OS-enforced boundary. Pipelines and lists take the strictest decision from their segments. For wrappers, substitutions and other unclassified syntax, harn checks for consecutive literal tokens anywhere in the text. A parsed Bash call can satisfy a hook’s approval request when every segment has an explicit allow, on both the original and effective call.

With `Bash(rm:*)` in deny, `cd src && rm -rf build` is denied and `seq 1 9 | tail -1` runs. With `Bash(git push:*)` in ask, `bash -c "git push"` asks for approval.


In a terminal REPL, a rule or hook can request approval for one call. harn shows the tool, a safe summary and the reason on the controlling terminal and fires the `permission_prompt` Notification hook. Enter or EOF declines. A one-shot, piped REPL or library client without an approval callback stops the turn with a tool error. The CLI exits nonzero. JSON mode emits `permission_required` and a final error result. Library clients can set `agent.approval = Some(Box::new(callback))`. The callback receives an `&ApprovalRequest` and returns a boolean for that call.

## Hooks and customization

### Lifecycle hooks

Native routes can run synchronous shell commands at lifecycle events. Put a `hooks` object in `$HARN_HOME/config.json` (default `~/.harn/config.json`) or a trusted project’s `.harn/config.json`. This example runs a user-installed checker before Bash calls.

```json
{
  "hooks": {
    "PreToolUse": [{
      "matcher": "Bash",
      "hooks": [{
        "type": "command",
        "command": "\"$HOME/.harn/bin/check-shell\"",
        "timeout": 8
      }]
    }]
  }
}
```

User config can also set `"hooks_import": ["claude", "codex"]`. harn loads native user hooks, user imports in the specified order, then trusted project hooks and project imports. Claude imports select only `hooks` and `disableAllHooks` from `~/.claude/settings.json`, `.claude/settings.json` and `.claude/settings.local.json`. An enabled source with `disableAllHooks: true` disables all imported Claude hook handlers. Codex imports read `$CODEX_HOME/hooks.json` (default `~/.codex/hooks.json`) and `.codex/hooks.json`. Codex files use a top-level `hooks` object. An empty object is valid.

Each import enables commands under harn’s trust policy independently of upstream TOML settings, plugin activation and permissions. Run `harn hooks` to see origins, matchers, commands, duplicate definitions, skipped entries and project trust. `harn doctor` includes a one-line summary. Invalid native configuration or an unsupported option on an imported command gate prevents a native run.

| Event | Match against | Effect |
| --- | --- | --- |
| `SessionStart` | `startup`, `resume`, `clear`, `compact` | Add context or stop before the request. |
| `UserPromptSubmit` | All submissions | Block before persistence, add context, or replace the prompt with native `updatedPrompt`. |
| `PreToolUse` | Projected tool name | Deny, allow, add context or replace the argument object. An `ask` requests single-call approval (see Permissions). |
| `PostToolUse` | Projected tool name | Screen successful and failed results before JSON output, persistence and the next request. |
| `Stop` | All completed turns | Request one continuation per submission. |
| `PreCompact` | `manual` for `/compact`, `auto` for freehand overflow recovery | Veto compaction or supply summary instructions. Codex uses `continue:false` to veto. |
| `Notification` | `permission_prompt` | Observe a native tool permission prompt. |
| `SessionEnd` | Shutdown reason | Run cleanup with a shared three-second budget. |

Handlers receive a newline-terminated JSON object on stdin. The common fields identify the event, session, working directory and transcript (null with `--no-session`). Native and Claude tool events use `Read`, `Write`, `Edit`, `MultiEdit` and `Bash`. File paths are absolute and Bash timeouts are milliseconds. Codex hooks see `Bash{"command":"…"}` or the lower-case native file tools. Matchers accept exact names, alternatives and bounded regular expressions. A missing matcher, an empty matcher or `*` matches all subjects.

Return `{}` to abstain. A prompt handler can return `{"decision":"block","reason":"Please remove the credential."}`. Event-specific decisions go under `hookSpecificOutput` with the matching `hookEventName`. All matching handlers see the same inputs. A denial wins over an allow, and conflicting replacements fail closed. Native/Claude post-tool blocks add feedback alongside the original result. To redact, return a shape-preserving `updatedToolOutput`. A Codex post-tool block replaces the result with its reason. Bash exposes its combined display text in `stdout` and an empty `stderr`. A matching post-tool gate captures up to 1 MiB in memory and publishes no raw spool path.

The runner invokes `/bin/sh -c` with the configured command. It supplies event data on stdin and starts with a cleared environment. A hook may close stdin early. After its shell exits, harn drains remaining output for up to 200 ms and terminates the process group. It passes validated home, path, temporary-directory and locale settings plus project, session and event identifiers. Configured provider credential variables are removed. A command has 60 seconds by default and can specify 1–600 seconds. Stdin and stdout are bounded at 1 MiB each and stderr at 32 KiB. Exit 2 blocks an eligible action or supplies feedback according to the handler’s dialect. Ordinary failures default to rejecting submissions, denying tools and withholding results. A handler can opt into `"onFailure":"continue"`. An incomplete or oversized post-tool payload or invalid result replacement always withholds the original.

### Project trust

```sh
harn trust                 # Review this worktree and confirm on a terminal
harn trust --yes ./project # Accept the reviewed files in a scripted setup
harn trust --list          # Inspect fingerprints and stale grants
harn trust --revoke        # Remove the current root's grant
```

**Hooks run as you, outside the tool sandbox**, including with `--no-network`. A hook can read your files and use the network. The trust review shows the canonical worktree root, commands and tracked files. The grant covers project configuration, prompt files and files in the customization command and hook directories. The SHA-256 manifest includes names and contents under `.harn/{commands,hooks}`, `.claude/{commands,hooks}` and `.codex/hooks`, along with the named config and prompt files. Review rejects symlinks, non-regular files, more than 4,096 entries, paths deeper than 64 components or more than 32 MiB of file contents. A command can also invoke programs or read files outside that manifest. The trust store lives in `$HARN_HOME/trust.json` with mode 0600. A new root loads user customizations until trusted. A changed fingerprint requires a new review. Unattended runs exit with `project_trust_changed`.

The `claude-code` route delegates its lifecycle to the official Claude CLI, which owns its hooks. Native library clients can compile typed `HookGroup` and `HookHandler::Command` registrations with `Hooks::from_groups`. For JSON configuration, assign `agent.hooks = Hooks::from_config(&cwd, &hook_config)?` or use `Hooks::discover(&cwd, &config)?`. Call `agent.end_hooks("other", callback)` at orderly shutdown.

A live check with secretgate screened a submitted credential and redacted a Bash result before it reached the provider, JSON stream or session. [Live verification](BENCHMARKS.md#live-verification)

### Custom prompts and commands

Native routes start with the embedded system prompt of the active mode. `$HARN_HOME/SYSTEM.md` replaces that base in both modes (in freehand mode it also replaces the description of the context file), and a trusted project’s `.harn/SYSTEM.md` takes precedence over both. harn then appends `APPEND_SYSTEM.md` from the user directory followed by the trusted project directory, before adding the skill index, project instructions and session environment. For example, put `Report the tests you ran.` in `.harn/APPEND_SYSTEM.md` and run `harn trust`. Prompt files must be regular UTF-8 files of at most 64 KiB each. The delegated `claude-code` route ignores harn’s custom prompt files and uses the official CLI’s prompt and command handling.

Save this example as `$HARN_HOME/commands/review/api.md` (the default user directory is `~/.harn`).

```markdown
---
description: Review an API at a revision
argument-hint: "[component] [revision]"
---
Review $0 at $ARGUMENTS[1]. Focus on compatibility.
```

Run `/review:api "query parser" main` in the REPL, or use `harn '/review:api "query parser" main'` for one turn. `$0` and `$ARGUMENTS[0]` select the first word. `$ARGUMENTS` inserts the raw argument tail, including quotes. Substitution runs once. A backslash escapes a placeholder, and an absent indexed argument leaves its placeholder literal. When arguments were supplied and no placeholder consumed one, harn appends an `ARGUMENTS: <tail>` paragraph. The expanded text passes through `UserPromptSubmit` before history or provider submission.

harn discovers regular UTF-8 Markdown files in user and trusted project command directories. Nested directories become colon-separated names. When the user enables the `claude` import, harn also discovers `~/.claude/commands` and trusted project `.claude/commands`. Built-ins take precedence, followed by native project, Claude project, native user and Claude user commands. `/help` lists descriptions, argument hints, shadowed names and unsupported commands. Command discovery accepts up to 1,024 files of at most 64 KiB each. Templates support single-line `description` and `argument-hint` frontmatter. Shell preprocessing and behavioral fields such as `allowed-tools` make a command unavailable.

## Models and subscriptions

| Provider prefix | Auth | Notes |
| --- | --- | --- |
| `anthropic` | `ANTHROPIC_API_KEY` | Messages API. |
| `openai` | `OPENAI_API_KEY` | Responses API. |
| `chatgpt` | Sign in with ChatGPT | Uses your ChatGPT plan. |
| `claude-code` | Official Claude CLI login | Delegated execution. |
| `openrouter` | `OPENROUTER_API_KEY` | Chat Completions API. |
| `zai` | `ZAI_API_KEY` | Z.AI GLM models, Anthropic-compatible API. |
| `deepseek` | `DEEPSEEK_API_KEY` | DeepSeek, Anthropic-compatible API. |
| `kimi` | `MOONSHOT_API_KEY` | Moonshot Kimi, Anthropic-compatible API. |
| `qwen` | `DASHSCOPE_API_KEY` | Alibaba Qwen (international DashScope), Anthropic-compatible API. |
| `minimax` | `MINIMAX_API_KEY` | MiniMax, Anthropic-compatible API. |
| `ollama` | None | Local Chat Completions, port 11434. |
| `lmstudio` | None | Local Chat Completions, port 1234. |
| Custom | Optional API key environment variable or saved key | Any configured compatible endpoint. |

Select a model with `-m provider/model`. Override the built-in default (`anthropic/claude-sonnet-5-6`) with `HARN_MODEL` or a config default. The command line wins over both.

Instead of exporting a variable, save a key once. `harn key set zai` reads it from a hidden prompt, or from stdin when piped, so it never appears on a command line. Keys live in `$HARN_HOME/keys.json` with mode 0600, and the environment variable wins when both are set. `harn key list` shows where each key comes from without printing it, and `harn key rm zai` removes it. A custom provider can use a saved key under its own name. Third-party Anthropic-compatible endpoints also receive the key as a bearer token.

```sh
harn key set zai                  # paste the key at the hidden prompt
harn -m zai/glm-5.3 "Explain this project"
harn config set default_model zai/glm-5.3
```

Example model selections:

```sh
harn -m chatgpt/gpt-6.2-sol --reasoning high
harn -m openai/gpt-6.2-sol
harn -m anthropic/claude-sonnet-5-6
harn -m anthropic/claude-opus-5-6
harn -m openrouter/anthropic/claude-sonnet-5.6
harn -m claude-code/sonnet
harn -m zai/glm-5.3
harn -m deepseek/deepseek-chat
harn -m ollama/qwen3
```

Use `--reasoning <none|minimal|low|medium|high|xhigh|max>` to set reasoning effort.
The command line wins over `HARN_REASONING`, which wins over the config key `"reasoning"`. If unset, the provider chooses the effort level. In the REPL, use `/reasoning high` (or any other supported level) to change the setting for subsequent turns, including after model switches or `/new`.

Responses requests send effort and an automatic summary preference. Chat Completions sends `reasoning_effort`, and OpenRouter sends a `reasoning` object. On supported Claude 4.6 and later models, harn requests adaptive, summarized thinking and maps `minimal` to `low`. With `none`, Sonnet 5.5 uses between-tools thinking. Opus and Sonnet 5.6, Opus 5.5, Fable 5 and Mythos always think and use low effort with `none`. Newer models tie their thinking to the exact conversation before it: after an edited context or a mode change, harn asks the Anthropic API to leave out the thinking that no longer matches. On supported older models, a manual thinking budget starts at 1,024 and stays below the output limit. The `claude-code` route passes the level to the CLI as `--effort`, with `none` and `minimal` as `low`.

Use `--max-tokens N` to override the positive integer `max_tokens` in config. Adaptive Claude models default to 64,000. Supported Claude 4 and 3.7 models and modern OpenAI models default to 32,000. Older OpenAI models use smaller limits, and unknown Chat Completions endpoints default to 8,192. The ChatGPT plan route leaves the output limit to the server.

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

In this mode, Claude Code runs its own tools and permission checks. It loads your Claude Code configuration, including CLAUDE.md, settings and hooks, by design. harn displays streamed text and tool events. Its native tool selection and turn limit do not restrict Claude Code. `--claude-permission-mode` defaults to `acceptEdits`. If `ANTHROPIC_API_KEY` is set, Claude may bill the API key instead of your plan; `--claude-strip-api-key` removes that variable only from the child process. harn also warns when `ANTHROPIC_BASE_URL` sends the CLI to another server, as in a session started for another provider. The meter reports top-level turn tokens and the session’s cumulative API-equivalent cost. The JSON context count is null because the CLI supplies no per-step context measurement. Saved answers use the root result or the last root assistant text. Progress and subagent text appear in the live display. When Claude leaves work in the background, harn waits for it and keeps the answer of each turn it starts. Extra arguments that conflict with harn’s model, output, session or permission flags are rejected.

harn remembers the Claude conversation ID to resume it. Model switches and compaction start a fresh Claude conversation with a handoff. Use `HARN_CLAUDE_BIN` to select the official executable if it is not on PATH.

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

## Configuration

Use `~/.harn/config.json` for aliases, custom providers and defaults. Set `HARN_HOME` to change the home directory. `harn config` prints the file and the default model in use. `harn config set KEY VALUE` saves a setting and `harn config unset KEY` removes it. Keys can be dotted (`claude_code.permission_mode`), values that parse as JSON are stored as JSON, and harn refuses a change that would make the file invalid.

```sh
harn config set default_model chatgpt/gpt-6.2-sol
harn config set reasoning high
harn config set mode tools
harn config set display verbose
```

Without `default_model` or `HARN_MODEL`, harn uses `anthropic/claude-sonnet-5-6` when it has an Anthropic key. Otherwise it picks the first route that works on this machine: a ChatGPT sign-in, then an OpenAI key, an OpenRouter key, a Claude CLI on `PATH`, then a key for one of the built-in Anthropic-compatible providers. An environment variable and a key saved with `harn key set` count the same. `harn doctor` shows the result.

```json
{
  "default_model": "local/my-model",
  "reasoning": "medium",
  "aliases": {
    "local": "local/my-model",
    "sonnet": "claude-code/sonnet"
  },
  "claude_code": {
    "permission_mode": "acceptEdits",
    "args": ["--no-chrome"]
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


| Environment variable | Purpose |
| --- | --- |
| `HARN_HOME` | Absolute directory for config, credentials, history, sessions and managed spools. Defaults to `~/.harn`. |
| `HARN_MODEL`, `HARN_REASONING` | Override the configuration defaults. Explicit CLI values take precedence. |
| `ANTHROPIC_API_KEY`, `OPENAI_API_KEY`, `OPENROUTER_API_KEY` | Authenticate the corresponding API-key route. Custom providers can name another variable with `api_key_env`. |
| `ANTHROPIC_BASE_URL`, `OPENAI_BASE_URL` | Override the corresponding built-in API-key endpoint. |
| `HARN_CLAUDE_BIN` | Path to the unmodified official Claude CLI. |
| `HARN_SANDBOX` | Set native confinement to `off`, `workspace` or `best-effort`. |
| `HARN_OFFLINE` | Set to `1` to disable pricing fetches. Model and tool networking have separate controls. |
| `HARN_HISTORY` | Set to `0` to disable prompt recording and recall. |
| `HARN_DEBUG_REQUESTS` | Directory for redacted native request bodies and header names. Dumps can still contain private prompts, code and tool results. |
| `CODEX_HOME` | Locate imported Codex hooks when that import is enabled. |
| `NO_COLOR`, `HARN_PLAIN` | Disable terminal styling: Markdown rendering, spinner, tool previews and dim status lines. |
| `HARN`, `HARN_DEPTH`, `HARN_ACCOUNT`, `HARN_MAX_COST`, `HARN_COST_FILE` | Set by harn for Bash so the model can start helper runs. A run reads its depth, takes `HARN_ACCOUNT` and `HARN_MAX_COST` as its default `--account` and `--max-cost`, and appends its name and total cost to `HARN_COST_FILE` after each turn. |

## How it works

harn sends the prompt, conversation and tool schemas to the selected model. It streams the reply, runs requested tools, appends their results and repeats until the model stops, the turn limit is reached or the user cancels. Transient HTTP and stream errors are retried up to four times, and a server that cannot be reached up to six times over about a minute, unless it is local. The retry line says why. A retry after partial output is marked on stderr; only the successful attempt is saved. Native connections bound DNS resolution and connection setup to ten seconds each and allow 300 seconds between reads. Cancellation shuts down active sockets. Automated retry waits are capped at 60 seconds. Streams allow up to 128 MiB per response, 8 MiB per frame and 1,000,000 frames. A provider output limit can trigger two text continuations. If a tool-call turn is cut off, harn records an error result for each call and asks the model to retry in smaller pieces. Three consecutive truncated tool-call turns end the prompt. Exhaustion returns the partial answer with a failure status.

With tool hooks or permission rules configured, native calls run sequentially in call order. Otherwise, when a turn requests multiple reads, harn runs up to eight concurrently and returns results in call order. A turn containing bash, write or edit executes sequentially. Native model requests reuse HTTP connections across turns.

### Tools

Freehand mode exposes only `bash`. Tools mode exposes all four.

| Tool | Behavior |
| --- | --- |
| `read` | Read numbered text lines. Offset starts at 1. Each call reads regular files, scans up to 32 MiB, and previews up to 2,000 lines of 2,000 characters with a 128 KiB page threshold. |
| `write` | Create or replace a file, including missing parent directories. |
| `edit` | Replace unique `oldText` snippets with `newText`. All replacements match the original file and may not overlap. Exact matches win. A whole-line fallback tolerates trailing whitespace and common typographic punctuation differences. Bytes outside the replaced spans, including mixed line endings, are preserved. |
| `bash` | Run a non-interactive shell command in the working directory. Default timeout: 120 seconds (1–86,400 seconds allowed). Cancellation or timeout terminates the process group. |

Write and edit stage a sibling file, sync it and atomically rename it into place. They preserve ownership and access permissions and clear setuid/setgid bits on replacement. Existing symlinks resolve to their target. Other hard links retain the previous inode. Edit rechecks the original bytes immediately before replacement.

By default Bash combines stdout and stderr in an owner-only spool under `$HARN_HOME/tmp/<id>/<n>.txt`. Each call captures up to 50 MiB, subject to a 512 MiB aggregate quota: the oldest outputs are removed to make room. Excess output is drained and discarded with a truncation notice. The preview contains up to 20,000 characters from each end of the captured output. In tools mode the shell runs with `-c` and its process group is terminated when the shell exits. In freehand mode it runs with `-lc` and redirected background jobs may outlive a successful call. Timeout or cancellation ends the running group in both modes: SIGTERM first, so that a helper can end its own commands, then SIGKILL after 1.5 seconds, sooner in a helper. When harn itself gets SIGTERM or SIGHUP during a turn, it cancels the turn the same way, closes the transcript and exits with 128 plus the signal number; a second signal ends it at once. Seven-day-old spools and their empty directories are removed at startup.

The child environment allows `PATH`, `HOME`, `USER`, `LOGNAME`, `SHELL`, `TERM`, `COLORTERM`, `NO_COLOR`, `LANG`, `LC_*`, `TZ`, `TMPDIR`, `TMP`, `TEMP`, `EDITOR`, `VISUAL`, `PWD`, `CARGO_HOME`, `RUSTUP_HOME`, `GOPATH`, `NVM_DIR`, `GPG_TTY` and `SSH_AUTH_SOCK`. Configured `api_key_env` names are always removed. Sensitive names containing KEY, TOKEN, SECRET, CREDENTIAL, AUTH, PASS, PRIVATE, COOKIE or SESSION are removed case-insensitively, with an explicit exception for the SSH agent socket. Provider variables, connection strings such as `DATABASE_URL` and shell startup overrides are outside the allowlist. By default, commands run with the user’s filesystem and SSH-agent access.

### Prompt and context

The [tools-mode prompt](src/prompt.md) is about 210 words and the [freehand prompt](src/prompt_freehand.md) about 290, with its notes and helper paragraphs. harn adds the working directory, OS, date and whether the directory is inside a Git repository. It loads global `$HARN_HOME/AGENTS.md`, then project instructions from the Git root down to the current directory. `AGENTS.md` takes precedence over `CLAUDE.md` in each directory. Outside Git, it reads only the current directory's instructions.

Automatic discovery accepts regular files through symlink-free paths beneath each scan root. Instruction files and skill frontmatter are limited to 64 KiB each.

## Skills

Run `harn skills` or `/skills` in the REPL to see each skill’s name, description, scope and source path. To write a project skill, save the following as `.agents/skills/review/SKILL.md`.

```markdown
---
name: review
description: Review a change for regressions and missing tests.
---
Read the diff, inspect the affected callers, and report findings with file and line references.
```

Invoke it with `harn "/review the parser change"` or type `/review the parser change` in the REPL. The model receives the skill name, path, a request to read the file first, and your arguments. Native submission hooks see the expanded instruction. An ordinary prompt carries only a 2 KiB index of names and one-line descriptions. Skills omitted from the index remain available by name.

harn discovers `~/.claude/skills/*/SKILL.md`, `~/.agents/skills/*/SKILL.md`, Codex’s `$CODEX_HOME/skills/*/SKILL.md` (default `~/.codex/skills`) and project `.claude/skills/*/SKILL.md` and `.agents/skills/*/SKILL.md` from the Git root down to the working directory. Skills you already wrote for Claude Code or Codex work unchanged. Later locations take precedence. Built-in slash commands take priority over native custom commands, followed by skills. `/help` identifies shadowed names.

## Use from Claude Code or Codex

Claude Code and Codex can hand a task to harn through their shell tool, for example to run it on another model or plan:

```sh
harn -q --no-session -m chatgpt/gpt-6.2-sol "Fix the failing parser test and run cargo test" </dev/null
```

Install the bundled skill so they know when and how to call harn:

```sh
npx skills add maxgfr/harn -g -a claude-code codex   # every project; drop -g for this one only
npx skills update harn -g                            # later: pull the latest version
```

In headless Claude Code, allow the command with `claude -p "…" --allowedTools "Bash(harn:*)"` (the prompt goes before `--allowedTools`). In its `workspace-write` sandbox, Codex blocks the network and writes to `~/.harn`, which harn both needs. Approve the command when Codex asks, open the sandbox with `codex -c sandbox_workspace_write.network_access=true --add-dir ~/.harn`, or use the MCP tool below.

### As an MCP tool

`harn mcp` is an MCP server with a single tool, `harn`. Add it once:

```sh
claude mcp add harn -- harn mcp --sandbox        # this project; add -s user before harn for all
codex mcp add harn -- harn mcp --sandbox
```

Other clients take the same command as JSON:

```json
{
  "mcpServers": {
    "harn": { "command": "harn", "args": ["mcp", "--sandbox"] }
  }
}
```

The client starts this server outside its own sandbox, so the client's sandbox does not confine what harn does. That is why the examples pass `--sandbox`.

The tool takes `prompt` and, if needed, `cwd`, `model`, `reasoning`, `session_id` and `max_cost_usd`. It returns the final answer with the session ID, the cost (null when unknown), the number of turns and whether the run succeeded. Pass the session ID back to continue the same conversation. `cwd` defaults to the directory the client started the server in. Up to four calls run at the same time and others wait. Cancelling a call, or closing the client, stops the run and its commands and keeps the transcript.

Options after `harn mcp` set its default model and your limits, for example `harn mcp -m ollama/qwen3 --sandbox --no-network --max-cost 2 --max-turns 50`. A caller can choose another model or lower the cost limit. It cannot raise a limit or loosen the sandbox. With a sandbox, `cwd` must be inside the server's directory, and `claude-code/...` models are refused unless your own default is one, because Claude Code does not obey harn's sandbox. `--no-session` keeps no transcripts, so runs cannot be continued. Permission rules apply; a rule that asks stops the run, since nobody can answer.

A coding task can outlast a client's time limit for one call:

| Client | Setting | Default |
| --- | --- | --- |
| Claude Code | `"timeout"` in milliseconds on the server entry in `.mcp.json`, or `MCP_TOOL_TIMEOUT` for all servers | About 28 hours, and 30 minutes without an answer or progress (`CLAUDE_CODE_MCP_TOOL_IDLE_TIMEOUT`) |
| Codex | `tool_timeout_sec` in seconds under `[mcp_servers.harn]` in `~/.codex/config.toml` | 300 seconds in Codex 0.180; its documentation says 60 |

Codex passes only a few environment variables to the server, so an API key exported in your shell does not reach harn. Save it with `harn key set PROVIDER`, sign in, or name the variable in `env_vars` under `[mcp_servers.harn]`.

Without a person to approve the call, `claude -p` needs `--allowedTools mcp__harn__harn`, and `codex exec` needs `default_tools_approval_mode = "approve"` under `[mcp_servers.harn]`.

Prefer the plain `harn -q` command, with the skill, when the agent has a shell: it costs no tool definition in the agent's context and its output can go to a file. Prefer the MCP tool when the agent has no shell or a sandboxed one, or when you want fixed limits, cancellation and a result with cost and session ID.

harn also reads the configuration these tools already use: `AGENTS.md` and `CLAUDE.md`, their skills, Claude and Codex hooks (`hooks_import`) and Claude Markdown commands.

## Prompt caching

Native requests start with the base prompt and its customizations, the compact skill index, and project instructions. The working directory, OS, date and Git status come last. harn saves this system prompt once and reuses its exact bytes after midnight, model switches, compaction and resume. Freehand inserts the path of its context file; resuming a sandboxed session can change that path and reduce prefix reuse once. Older sessions acquire a snapshot on their first new native prompt. Start a new session to pick up changed instructions.

OpenAI Responses sends the system prompt as the first developer message. Responses and OpenRouter reuse a conversation cache key across turns and saved-session resumes. ChatGPT also receives session routing headers. Compaction makes a separate tool-free summary request, then replaces the active history once. Later turns append to the same summary prefix.

In tools mode, Anthropic requests mark the last tool definition, the system prompt and the latest eligible message block. The default cache lifetime is five minutes. Set `"anthropic": {"cache_ttl": "1h"}` in `config.json` for longer pauses between turns. Hourly writes cost twice the base input rate, compared with 1.25 times for five-minute writes. In tools mode, OpenRouter requests to `anthropic/*` mark the system and final message content parts. Freehand uses automatic cache breakpoints on both routes to keep serialized history stable. [Anthropic prompt caching](https://platform.claude.com/docs/en/build-with-claude/prompt-caching)

## Costs and usage

```sh
harn usage                                  # daily, current project
harn usage monthly --all --since 2026-01-01 --until 2026-06-30
harn usage model --project --json
harn usage session
harn --max-cost 0.50 "Review the failing tests"
```

The meter shows estimated turn and cumulative session USD. ChatGPT plan amounts are API equivalents. Claude Code supplies its own cumulative cost, tagged `reported`. harn counts each increase once. The cache percentage on the final meter line covers all model turns for that prompt.

`harn usage` reads harn’s saved sessions, including compacted history. The report shows uncached input, cache reads and writes, output, cache hit percentage, session and turn counts, and USD at current prices. Cache hit percentage divides cache reads by all input tokens, including writes. A turn is one model response, including a compaction request. Costs that helpers reported are grouped under `harn/helper`, with no turns of their own. The default project scope includes the current Git worktree, or the current directory outside Git. Dates are inclusive and UTC. Older records without turn timestamps use the session’s creation date. A question mark flags an incomplete subtotal. JSON rows carry `unknown_turns`, `known_cost_usd` and a nullable `cost_usd`. When a saved session cannot be read, harn names it on stderr, still prints the rest, marks each JSON row `"incomplete": true` with a null `cost_usd`, and exits 1.

harn fetches keyless pricing from models.dev with OpenRouter as fallback. It applies context tiers to each request’s total input, before aggregation. Ollama, LM Studio and custom providers on loopback addresses default to zero. Set per-model overrides in USD per million tokens. Overrides use the supplied cache rates for either lifetime. A missing cache rate uses the input rate. [models.dev catalog](https://models.dev/api.json) · [OpenRouter catalog](https://openrouter.ai/api/v1/models)

```json
{
  "pricing": {
    "models": {
      "anthropic/claude-sonnet-5-6": {
        "input": 2, "output": 10, "cache_read": 0.1, "cache_write": 2.5
      }
    }
  },
  "max_cost_usd": 1.00
}
```

Pricing refreshes run in the background during conversations. A turn can finish before the first catalog arrives. Run `harn usage` to price the saved usage afterward. The merged table and fetch timestamp live in `$HARN_HOME/prices.json` with mode `0600`. Refreshes are limited to once per 24 hours. `HARN_OFFLINE=1` or `"pricing": {"fetch": false}` uses overrides and saved prices only. Set `"pricing": {"source": "llm-models"}` to read the installed CLI’s two JSON catalog commands. [llm-models CLI](https://github.com/maxgfr/llm-models/tree/main/packages/llm-models)

`--max-cost USD` overrides `max_cost_usd`. The guard checks the session total on resume and after each model response. At the limit it records cancelled results for outstanding native tool calls and exits nonzero. A request already in progress can cross the limit before the provider reports usage. The `claude-code` route gives what is left to the CLI as `--max-budget-usd`. An unknown session total also stops a guarded run. When you cancel an answer before the server reports its whole usage, harn estimates it. An attempt that the server cuts off and harn retries counts what it used, and is not retried past the limit.

## Sessions

Transcripts live under `$HARN_HOME/sessions/<cwd-prefix>-<sha256>/<UTC YYYYMMDDThhmmss>_<8-hex-id>.jsonl`. Legacy session directory names remain discoverable. Session listings show the starting model and the latest `/rename` title, or a bounded preview of the first prompt. Managed files have mode 0600 and directories 0700. They may contain private code, prompts and tool results.

The first JSONL record is a `session` header with version, ID, working directory, creation time and model. Subsequent records include `system_prompt`, `freehand_prompt`, `message`, `tool_started`, `model_change`, `compaction`, `context_edit` and `mode` (runtime mode changes), `usage` (compaction requests, refused answers and helper runs), `claude_session` and `title`. Assistant messages record model, token counts, turn timestamp and any reported Claude cost. An attached session holds a writer lease until the conversation closes or switches sessions. A second writer receives a busy error. Each complete newline commits a record. An incomplete final line is ignored on read and removed before append. Each tool result is synced individually and replayed in the original result batch. Recovery marks an unfinished, started call as having an unknown outcome and asks the assistant to inspect the current state before repeating it. Calls known to have never started are marked cancelled. Older transcripts without start records use the unknown-outcome diagnostic. Compaction replaces active context, not the original disk history. Do not use it to redact private data.

## JSON output

`harn --json` writes JSONL to stdout; diagnostics go to stderr. Events use the envelope `{"type":"...","data":...}`.

| Type | Data |
| --- | --- |
| `provider` | Tagged provider event: `text_delta` or `thinking_delta` (string), `tool_call_start` ({id, name}), `tool_call_delta` ({id, partial_json}), or `done` (Message). |
| `retry` | Retry diagnostic, including the I/O error kind for interrupted streams. |
| `compacted` | Counts of messages summarized and output tokens. The summary is stored in the transcript. |
| `tool_start` | {id, name, args} |
| `tool_end` | {id, output, is_error} |
| `turn_end` | {turn, usage, cumulative, context_tokens, cost_usd, cost_source, session_cost_usd, status} |
| `hook_message` | Hook status, user message or diagnostic. |
| `permission_required` | Call ID, tool name, safe summary and reason when a rule or hook requires approval. |
| `error` | Diagnostic string. |
| `result` | {text, usage, cost_usd, cost_source, session_cost_usd, session, is_error}. Cost and usage cover the prompt. |

A Message contains role, tagged content blocks (`text`, `thinking`, `tool_call`, `tool_result`), model, usage and stop reason. Usage contains integer token counts.

```json
{"type":"result","data":{"text":"Done.","usage":{"input":100,"output":2,"cache_read":0,"cache_write":0},"cost_usd":0.00022,"cost_source":"override","session_cost_usd":0.00022,"session":"a1b2c3d4","is_error":false}}
```

The result includes the final answer with its text continuations and total usage across the prompt’s turns, refused answers and compactions included. Human TTY output filters terminal control sequences. JSON and transcripts retain the original text. Session is null with `--no-session` or before a session is created. JSON-mode errors and cancellation exit with code 1, a run ended by a signal with 128 plus its number. In the REPL a result is emitted per turn; both human and JSON sessions exit with code 1 after a failed turn, an invalid command or an unfinished multiline prompt.

## Benchmarks

Ten scored tasks, three attempts each, on an Apple Silicon Mac on December 10, 2026. All routes used `gpt-6.2-sol` with high reasoning effort.

| Route | Passes | Median wall | Total input | Cache reads | Tool calls |
| --- | ---: | ---: | ---: | ---: | ---: |
| harn · freehand | 30/30 | 24.9 s | 268,049 | 81,152 | 99 |
| harn · four tools | 30/30 | 36.2 s | 459,568 | 213,760 | 204 |
| Codex CLI | 30/30 | 31.7 s | 2,899,751 | 2,683,904 | 144 |

Weighting each cache read at one tenth of an uncached token, freehand used 27% less input than four-tool harn and 60% less than Codex. The December 9 run compares the four-tool mode with Sonnet through harn and through Claude Code directly, and records the ambiguous retry question and the corrected timeout checker. [Full results, verification and reproduction](BENCHMARKS.md)

## Limits

- No full-screen TUI. The interface is an inline, line-based prompt with styled output.
- harn is an MCP server (`harn mcp`), not an MCP client: it does not call the tools of other servers. Run a separate MCP CLI through Bash for that.
- `!command` works at the editor only. A piped prompt, or one typed with `--json`, stays an ordinary prompt even when it starts with `!`.
- Tools mode compacts only on `/compact`. Freehand also attempts one summary when the next request would exceed the model window or the provider reports overflow. It repeats your current request word for word after that summary, up to 16 KB.
- `/undo` and `/diff` need a Git repository and cover only the last turn. `/undo` compares snapshots taken before and after the turn, restores the files the turn changed and removes the files it created. Ignored files, commits, the index and effects outside the repository are not reverted. Files that were ignored before the turn stay, even when the turn changed `.gitignore`. So does harn's own folder (`~/.harn` or `HARN_HOME`), which holds the running conversation, when it is inside the repository. A file you also edited after the turn returns to its state before the turn. A path whose folder was moved or replaced since the turn is left alone.
- Images attach from `@path` in a prompt (png, jpeg, gif or webp, up to 3.75 MiB) on native routes. With `claude-code/...`, Claude Code reads the path itself.
- No Copilot or Gemini subscription support. We do not implement unofficial OAuth integrations: users have reported [Copilot suspensions](https://github.com/orgs/community/discussions/183809) and [Gemini access restrictions](https://github.com/google-gemini/gemini-cli/issues/20813) in connection with third-party tools. Use supported API access instead.
- Windows is not supported. macOS and Linux only.

## Library

Add the crate with `cargo add harn --git https://github.com/maxgfr/harn`. The library runs synchronously. This example streams native assistant text as it arrives.

```rust
use harn::{
    agent::{Agent, AgentEvent},
    config::Config,
    provider::{Event, from_model_ref},
    tools::default_tools,
};

fn main() -> Result<(), Box<dyn std::error::Error>> {
    let model = "anthropic/claude-sonnet-5-6".parse()?;
    let provider = from_model_ref(&model, &Config::load()?)?;
    let mut agent = Agent::new(provider, model, default_tools(), std::env::current_dir()?);
    agent.prompt("Explain this project", &mut |event| {
        if let AgentEvent::Provider(Event::TextDelta(text)) = event {
            print!("{text}");
        }
    })?;
    Ok(())
}
```

With the repository checked out, build this example with `cargo build --examples --locked`. [Example source](examples/library.rs)

## FAQ

**Can I use a paid plan?** Yes. `harn login chatgpt` uses OpenAI's documented open-source sign-in flow. For Claude Pro or Max, sign in through Claude Code and choose `-m claude-code/sonnet`. [Models and subscriptions](#models-and-subscriptions)

**Can I work offline?** Yes. Load a tool-capable model in Ollama or LM Studio and point harn at the local server. Add `--sandbox --no-network` to disable shell networking.

**Will harn ask before changing files?** Native tools run automatically by default. Configure permission rules to deny or ask. The terminal REPL can approve one call at a time. Use a container or VM for untrusted projects. [Safety](#safety)

**Where does my work go?** Project changes go into the working directory. harn stores transcripts under `~/.harn/sessions` and accepted prompts in `~/.harn/history.jsonl`. Use `--no-session` and `HARN_HISTORY=0` to disable the two stores independently.

**Can I use harn in a script?** Pipe a prompt into `harn --json`, read the final `result` record and check the process exit status. Use `-q` for answer text alone. [JSON output](#json-output)

**Can Claude Code or Codex use harn?** Yes. They call `harn -q` through their shell tool, and the bundled skill tells them when. Or add `harn mcp` as an MCP server. harn also reuses their skills, hooks, commands and project instructions. [Use from Claude Code or Codex](#use-from-claude-code-or-codex)

**Can I run it in GitHub Actions?** Yes. Install it in a step with `cargo install harn --locked` or a release binary, pass the provider key from a secret, and run `harn -q` or `harn --json` like any other CLI.

[Read the full website FAQ](https://harn.maxgfr.fr/#faq).

## Development

Rust 1.89 or newer. One crate, no async runtime. Tests use local fake servers and a fake Claude CLI; no model credentials or external requests are required.

```sh
cargo fmt --all -- --check
cargo clippy --all-targets --all-features -- -D warnings
cargo test --locked
cargo build --release --locked
```

Releases are automated by semantic-release on main. Use Conventional Commits: `feat:` for a minor version, `fix:` or `perf:` for a patch, and a `BREAKING CHANGE:` footer for a major version. The workflow runs the gates, updates the crate version and changelog, publishes to crates.io, and builds the four release binaries and checksums. Do not create release tags or edit versions manually.

crates.io accepts harn versions only through trusted publishing: the registry job of `semantic-release.yml` exchanges its GitHub OIDC identity for a short-lived token from the `crates-io` environment, which allows only main, and API tokens are rejected. Re-running the job skips a version crates.io already has. The prepared release commit records the `required` registry policy; tags from before crates.io publishing record `binary-only`. Artifact builds resolve the full tag ref once, use the same validated commit for all four targets, and recheck the remote tag before upload. Protect `v*` tags against changes and deletion in repository settings.

To recover an interrupted release, dispatch `recover-release.yml` with the expected tag and the full SHA of the original prepared release commit. Recovery verifies its release subject, version and ancestry on main. Required releases and legacy tags without an explicit binary-only policy require the matching crate version to be visible on crates.io before binaries can be published. If crate publication failed, re-run the registry job of the original Semantic Release run first: only that workflow can publish. A recorded binary-only release can publish GitHub binaries directly. Use `release.yml` to rebuild assets for an existing tag.

The website is plain HTML, CSS and JavaScript. Serve it locally with `python3 -m http.server --directory site`. The [benchmark harness](bench/README.md) runs its checker self-tests without model credentials.

## License

[MIT](LICENSE).
