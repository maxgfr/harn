use lexopt::prelude::*;
use std::path::PathBuf;

pub const HELP: &str = "Usage: harn [OPTIONS] [PROMPT...]
       harn [OPTIONS] COMMAND

Models:
  anthropic/MODEL, openai/MODEL, openrouter/MODEL
  chatgpt/MODEL (sign in), claude-code/MODEL (official CLI)
  zai/MODEL, deepseek/MODEL, kimi/MODEL, qwen/MODEL, minimax/MODEL (Anthropic-compatible)
  ollama/MODEL, lmstudio/MODEL, configured providers and aliases

Options:
  -m, --model MODEL           Provider/model or configured alias
  -c, --continue              Continue the latest session in this directory
  -r, --resume ID             Resume a session by ID prefix or path
      --repl                  Read interactive commands and prompts, including from stdin
      --no-session            Skip conversation transcripts (prompt history stays enabled)
      --json                  Emit JSONL events and a final result
  -q, --quiet                 Print final assistant text only
      --mode MODE             freehand (default): one bash tool, editable context, model-visible meter
                              tools: read, write, edit and bash (implied by --tools)
      --freehand              Same as --mode freehand
      --tools LIST            Native tools (default: read,write,edit,bash)
      --reasoning LEVEL       none|minimal|low|medium|high|xhigh|max
      --max-tokens N          Native output-token limit (ChatGPT plan uses its server limit)
      --sandbox[=best-effort] Limit native tool writes to workspace, temp and spool (default: off)
                              Best effort runs unconfined if the OS sandbox is unavailable
      --no-network            Enable the sandbox and disable shell network access
      --max-cost USD          Stop at the session cost limit (config: max_cost_usd)
      --max-turns N           Maximum native model turns (default: 100)
      --cwd DIR               Working directory (default: current directory)
      --account EMAIL         Select a saved ChatGPT email or account label
      --claude-permission-mode MODE  Claude CLI permission mode (default: acceptEdits)
      --claude-strip-api-key  Remove ANTHROPIC_API_KEY from the Claude child environment
  -h, --help                  Print help
  -V, --version               Print version

Commands:
  hooks                       List hook commands, origins, skipped entries and project trust
  trust [--yes] [PATH]        Review and trust this project (--yes skips terminal confirmation)
  trust --list                Show trusted roots and their current fingerprints
  trust --revoke [PATH]       Remove a project trust grant
  history [--all] [-n N] [--json] [QUERY]
                              List recent prompts (default: current directory, last 20)
  history --clear [--yes]     Delete prompt history across directories
  skills                      List discovered skills, scopes and paths
  usage [daily|monthly|session|model] [--since YYYY-MM-DD] [--until YYYY-MM-DD]
                              Report tokens, cache hit %, estimated USD, sessions and turns
                              --project (default), --all, --json. Dates are inclusive UTC.
  sessions [--search QUERY] [--json]
                              List conversations for the working directory (title or first prompt)
  sessions rm ID              Delete a conversation transcript
  resume [ID]                 Pick a recent conversation (or open ID) and continue it in the REPL
  mcp                         Serve harn as one tool to an MCP client over stdin and stdout.
                              -m sets its default model. Callers cannot raise its limits:
                              --sandbox, --no-network, --max-cost and --max-turns.
  doctor                      Check local setup without model calls
  model [PROVIDER/MODEL]      Save the default model; without a name, pick from usable models
                              (a list when output is not a terminal)
  notes [rm]                  Show (or delete) the notes the model keeps for this project
  config                      Show ~/.harn/config.json and the default model in use
  config set KEY VALUE        Save a setting (dotted keys; JSON values), e.g. default_model chatgpt/gpt-6.2-sol
  config unset KEY            Remove a setting
  key set PROVIDER            Save an API key from a hidden prompt or stdin (e.g. key set zai)
  key list | key rm PROVIDER  Show where each key comes from (never the key) or remove one
  login chatgpt [--account EMAIL] [--new-account] [--no-browser]
  logout chatgpt [--account EMAIL]
  models chatgpt [--account EMAIL]

Native customization:
  /SKILL [args]               Invoke a discovered skill in the REPL or as a quoted prompt.
                              harn skills lists SKILL.md paths. /help explains name collisions.
  display                     clear (default): tool calls run behind the spinner; verbose: every call
  anthropic.cache_ttl         Cache breakpoint lifetime: 5m (default) or 1h
  pricing.models              Override input, output and cache rates in USD per million tokens
  pricing.source              catalogs (default) or llm-models. pricing.fetch=false uses disk only.
  permissions.allow/ask/deny  Combine user and trusted project rules (deny > ask > allow)
                              By default tools run automatically. Only a terminal REPL can ask;
                              Shift+Tab there makes every tool call ask.
                              --json emits permission_required and exits nonzero on an ask.
  SYSTEM.md, APPEND_SYSTEM.md Replace or extend the base prompt in ~/.harn or trusted .harn
  commands/**/*.md            Invoke with harn '/name args' or in the REPL. /help lists commands.
                              Claude imports also enable .claude/commands. Built-in names are reserved.

Examples:
  harn                         Start an interactive session
  harn -c
  harn -m chatgpt/gpt-6.2-sol --reasoning high 'Explain this project'
  harn -m openai/gpt-6.2-sol 'Explain this project'
  harn -m anthropic/claude-sonnet-5-6 'Explain this project'
  harn -m anthropic/claude-opus-5-6 'Explain this project'
  harn -m openrouter/anthropic/claude-sonnet-5.6 'Explain this project'
  harn -m claude-code/sonnet 'Explain this project'
  harn -m ollama/qwen3 'Explain this project'
  cat task.txt | harn --json

Environment:
  HARN_HOME                   Config, credentials, sessions and history (default: ~/.harn)
  HARN_OFFLINE                Set to 1 to disable catalog fetching
  HARN_HISTORY                Set to 0 to disable prompt recording and recall
  HARN_MODE                   freehand or tools (CLI > resumed session > env > config)
  HARN_MODEL                  Default model (overrides config default)
  HARN_REASONING              Default reasoning (CLI > env > config)
  HARN_DEBUG_REQUESTS         Directory for redacted native model request JSON files
  HARN_SANDBOX                off, workspace or best-effort (CLI > env > config)
  HARN, HARN_DEPTH, HARN_ACCOUNT, HARN_MAX_COST, HARN_COST_FILE
                              Set for bash so the model can run helper harn runs (two levels at most)
  ANTHROPIC_API_KEY, OPENAI_API_KEY, OPENROUTER_API_KEY
  ANTHROPIC_BASE_URL, OPENAI_BASE_URL, HARN_CLAUDE_BIN
  NO_COLOR, HARN_PLAIN           Disable terminal styling (Markdown, spinner, dim lines)

With no prompt on a terminal, enter the REPL (/help for commands and editing keys).
Up/Down recall prompts, Ctrl-R searches, /history lists recent prompts.
/rename TITLE names the conversation, /resume opens the picker, /export [PATH] writes Markdown.
A list completes /commands and @files while you type. !COMMAND runs a shell command yourself.
/diff shows and /undo restores files changed by the last turn (git repositories).
@path.png (or .jpg, .gif, .webp) in a prompt attaches the image on native routes; quote a path
with spaces: @\"my shot.png\".
Piped stdin is combined with prompt arguments and never runs a / command (see --repl). Scripts
that pass a prompt should close it with </dev/null. Esc or Ctrl-C cancels a turn.
Claude Code manages its own tools, permissions and configuration.";

pub type Result<T> = std::result::Result<T, Box<dyn std::error::Error>>;

pub struct Options {
    pub history: super::history::Options,
    pub usage: super::usage::Options,
    pub max_cost: Option<f64>,
    pub model: Option<String>,
    pub freehand: bool,
    pub mode: Option<bool>,
    pub reasoning: Option<String>,
    pub tools: Option<String>,
    pub max_turns: usize,
    pub max_turns_set: bool,
    pub max_tokens: Option<std::num::NonZeroU32>,
    pub sandbox: Option<String>,
    pub no_network: bool,
    pub cwd: PathBuf,
    pub quiet: bool,
    pub json: bool,
    pub account: Option<String>,
    pub no_browser: bool,
    pub new_account: bool,
    pub permission_mode: Option<String>,
    pub strip_api_key: bool,
    pub latest: bool,
    pub resume: Option<String>,
    pub search: Option<String>,
    pub no_session: bool,
    pub repl: bool,
    pub prompt: Vec<String>,
    pub help: bool,
    pub version: bool,
}

impl Options {
    pub fn tool_list(&self) -> &str {
        self.tools.as_deref().unwrap_or("read,write,edit,bash")
    }

    pub fn parse() -> Result<Self> {
        let mut opts = Self {
            history: Default::default(),
            usage: Default::default(),
            max_cost: None,
            model: None,
            freehand: false,
            mode: None,
            reasoning: None,
            tools: None,
            max_turns: 100,
            max_turns_set: false,
            max_tokens: None,
            sandbox: None,
            no_network: false,
            cwd: std::env::current_dir()?,
            quiet: false,
            json: false,
            account: None,
            no_browser: false,
            new_account: false,
            permission_mode: None,
            strip_api_key: false,
            latest: false,
            resume: None,
            search: None,
            no_session: false,
            repl: std::env::var("HARN_FORCE_REPL").as_deref() == Ok("1"),
            prompt: vec![],
            help: false,
            version: false,
        };
        let mut parser = lexopt::Parser::from_env();
        while let Some(arg) = parser.next()? {
            match arg {
                Long("help") | Short('h') => opts.help = true,
                Long("version") | Short('V') => opts.version = true,
                Long("model") | Short('m') => opts.model = Some(parser.value()?.string()?),
                Long("reasoning") => opts.reasoning = Some(parser.value()?.string()?),
                Long("freehand") => opts.mode = Some(true),
                Long("mode") => opts.mode = Some(super::freehand(&parser.value()?.string()?)?),
                Long("tools") => opts.tools = Some(parser.value()?.string()?),
                Long("max-tokens") => opts.max_tokens = Some(parser.value()?.parse()?),
                Long("no-network") => opts.no_network = true,
                Long("sandbox") => {
                    opts.sandbox = Some(
                        parser
                            .optional_value()
                            .map(|v| v.string())
                            .transpose()?
                            .unwrap_or_else(|| "workspace".into()),
                    )
                }
                Long("max-cost") => opts.max_cost = Some(parser.value()?.parse()?),
                Long("max-turns") => {
                    opts.max_turns = parser.value()?.parse()?;
                    opts.max_turns_set = true;
                }
                Long("cwd") => opts.cwd = PathBuf::from(parser.value()?),
                Long("quiet") | Short('q') => opts.quiet = true,
                Long("json") => opts.json = true,
                Long("account") => opts.account = Some(parser.value()?.string()?),
                Long("no-browser") => opts.no_browser = true,
                Long("new-account") => opts.new_account = true,
                Long("claude-permission-mode") => {
                    opts.permission_mode = Some(parser.value()?.string()?)
                }
                Long("claude-strip-api-key") => opts.strip_api_key = true,
                Long("continue") | Short('c') => opts.latest = true,
                Long("resume") | Short('r') => opts.resume = Some(parser.value()?.string()?),
                Long("no-session") => opts.no_session = true,
                Long("repl") => opts.repl = true,
                Long(flag @ ("since" | "until" | "all" | "project"))
                    if opts.prompt.first().is_some_and(|s| s == "usage") =>
                {
                    match flag {
                        "since" => opts.usage.since = Some(parser.value()?.string()?),
                        "until" => opts.usage.until = Some(parser.value()?.string()?),
                        "all" => opts.usage.all = true,
                        _ => opts.usage.project = true,
                    }
                }
                Long("search") if opts.prompt.first().is_some_and(|s| s == "sessions") => {
                    opts.search = Some(parser.value()?.string()?)
                }
                Long("all") if opts.prompt.first().is_some_and(|s| s == "history") => {
                    opts.history.all = true
                }
                Long("clear") if opts.prompt.first().is_some_and(|s| s == "history") => {
                    opts.history.clear = true
                }
                Long("yes") if opts.prompt.first().is_some_and(|s| s == "history") => {
                    opts.history.yes = true
                }
                Short('n') if opts.prompt.first().is_some_and(|s| s == "history") => {
                    opts.history.limit = Some(parser.value()?.parse()?)
                }
                Long(flag @ ("yes" | "list" | "revoke"))
                    if opts.prompt.first().is_some_and(|s| s == "trust") =>
                {
                    opts.prompt.push(format!("--{flag}"))
                }
                Value(value) => opts.prompt.push(value.string()?),
                _ => return Err(arg.unexpected().into()),
            }
        }
        Ok(opts)
    }

    pub fn validate(&mut self) -> Result<()> {
        if let Some(level) = &self.reasoning {
            harn::config::validate_reasoning(level)?;
        }
        if self.max_cost.is_some_and(|n| !n.is_finite() || n < 0.0) {
            return Err("--max-cost must be finite and nonnegative".into());
        }
        if self.max_turns == 0 {
            return Err("--max-turns must be positive".into());
        }
        if self.latest && self.resume.is_some() {
            return Err("--continue conflicts with --resume".into());
        }
        if self.no_session && (self.latest || self.resume.is_some()) {
            return Err("--no-session conflicts with --continue and --resume".into());
        }
        self.cwd = self.cwd.canonicalize()?;
        if !self.cwd.is_dir() {
            return Err("--cwd must be a directory".into());
        }
        Ok(())
    }
}
