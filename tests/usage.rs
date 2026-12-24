use serde_json::{Value, json};
use std::{
    fs,
    io::Write,
    os::unix::fs::PermissionsExt,
    path::{Path, PathBuf},
    process::{Command, Output},
};

struct Fixture {
    _dir: tempfile::TempDir,
    home: PathBuf,
    work: PathBuf,
}

impl Fixture {
    fn new() -> Self {
        let dir = tempfile::tempdir().unwrap();
        let home = dir.path().join("harn");
        let work = dir.path().join("project");
        fs::create_dir(&home).unwrap();
        fs::create_dir(&work).unwrap();
        Self {
            _dir: dir,
            home,
            work: work.canonicalize().unwrap(),
        }
    }

    fn session(&self, id: &str, cwd: &Path, records: &[Value]) {
        let dir = self.home.join("sessions").join(id);
        fs::create_dir_all(&dir).unwrap();
        let mut f = fs::File::create(dir.join(format!("20260228T010000_{id}.jsonl"))).unwrap();
        writeln!(f,"{}",json!({"type":"session","version":1,"id":id,"created":"20260228T010000","cwd":cwd,"model":"openai/test"})).unwrap();
        for r in records {
            writeln!(f, "{r}").unwrap();
        }
        write!(f, "{{").unwrap(); // Uncommitted tail.
    }

    fn command(&self) -> Command {
        let mut c = {
            // These tests cover the four-tool mode; tests/freehand.rs covers the default.
            let mut c = Command::new(env!("CARGO_BIN_EXE_harn"));
            c.env("HARN_MODE", "tools");
            c
        };
        c.env("HARN_HOME", &self.home)
            .env("HARN_OFFLINE", "1")
            .current_dir(&self.work)
            .arg("usage");
        c
    }

    fn config(&self, data: Value) {
        fs::write(self.home.join("config.json"), data.to_string()).unwrap();
    }
    fn report(&self, args: &[&str]) -> Value {
        rows(self.command().args(args).arg("--json").output().unwrap())
    }
}

fn rows(out: Output) -> Value {
    assert!(
        out.status.success(),
        "{}",
        String::from_utf8_lossy(&out.stderr)
    );
    serde_json::from_slice(&out.stdout).unwrap()
}

fn turn(provider: &str, model: &str, ts: Option<&str>) -> Value {
    json!({"type":"message","timestamp":ts,"message":{"role":"assistant","content":[],"model":{"provider":provider,"model":model},
        "usage":{"input":50,"output":5,"cache_read":40,"cache_write":10},"stop_reason":"stop"}})
}

#[test]
fn aggregate_dates_scopes_cache_reported_deltas_and_unknown_subtotals() {
    let f = Fixture::new();
    let mut claude = turn("claude-code", "sonnet", Some("20260301T003000"));
    claude["total_cost_usd"] = json!(0.25);
    let mut later = claude.clone();
    later["total_cost_usd"] = json!(0.75);
    f.session(
        "a",
        &f.work,
        &[
            turn("openai", "test", None),
            claude,
            later,
            turn("other", "unknown", Some("20260301T123000")),
        ],
    );
    f.session(
        "b",
        &f.home,
        &[
            turn("local", "test", Some("20260301T023000")),
            turn("ollama", "test", Some("20260301T030000")),
        ],
    );
    f.config(json!({"pricing":{"models":{"openai/test":{"input":2,"output":10,"cache_read":0.1,"cache_write":2.5}}},
        "providers":{"local":{"api":"openai-chat","base_url":"http://[::1]:8000/v1"}}}));
    let daily = f.report(&[]);
    let day = &daily[0];
    assert_eq!(day["group"], "2026-02-28");
    assert_eq!(day["cost_usd"], 0.000179);
    assert_eq!(day["cache_hit_pct"], 40.0);
    assert_eq!(daily[1]["unknown_turns"], 1);
    assert_eq!(daily[1]["known_cost_usd"], 0.75);
    assert!(daily[1]["cost_usd"].is_null());
    let months = f.report(&[
        "monthly",
        "--all",
        "--since",
        "2026-03-01",
        "--until",
        "2026-03-01",
    ]);
    let march = &months[0];
    assert_eq!(march["group"], "2026-03");
    assert_eq!(march["turns"], 5);
    assert_eq!(march["sessions"], 2);
    assert_eq!(march["input"], 250);
    assert_eq!(march["cache_read"], 200);
    assert_eq!(march["cache_write"], 50);
    assert_eq!(march["output"], 25);
    assert_eq!(march["cost_sources"], json!(["local", "reported"]));
    let models = f.report(&["model", "--project"]);
    assert_eq!(models[0]["group"], "claude-code/sonnet");
    assert_eq!(models[0]["cost_usd"], 0.75);
    let sessions = f.report(&["session", "--all"]);
    assert_eq!(sessions[1]["group"], "b");
    assert_eq!(sessions[1]["cost_usd"], 0.0);
    for args in [
        vec!["--since", "2026-02-29"],
        vec!["--since", "2026-03-01", "--until", "2026-02-01"],
        vec!["--all", "--project"],
    ] {
        assert!(!f.command().args(args).output().unwrap().status.success());
    }
    assert!(
        f.report(&["--since", "2028-02-29"])
            .as_array()
            .unwrap()
            .is_empty()
    );
    assert!(!f.home.join("prices.lock").exists());
    let text = String::from_utf8(
        f.command()
            .args(["monthly", "--all"])
            .output()
            .unwrap()
            .stdout,
    )
    .unwrap();
    assert!(text.contains("reported") && text.contains("unknown") && text.contains("0.7500?*"));
}

#[test]
fn cli_catalog_cache_is_private_atomic_daily_and_usable_offline() {
    let f = Fixture::new();
    let bin = f._dir.path().join("bin");
    fs::create_dir(&bin).unwrap();
    let cli = bin.join("llm-models");
    fs::write(&cli,r#"#!/bin/sh
echo "$2" >> calls
case "$2" in
models-dev) echo '{"openai":{"models":{"test":{"cost":{"input":1,"output":1}}}}}' ;;
openrouter) echo '[{"id":"openai/router","pricing":{"prompt":"0.000001","completion":"0.000001"}}]' ;;
*) exit 1 ;;
esac
"#).unwrap();
    fs::set_permissions(&cli, fs::Permissions::from_mode(0o700)).unwrap();
    f.config(json!({"pricing":{"source":"llm-models"}}));
    f.session(
        "a",
        &f.work,
        &[
            turn("chatgpt", "test", None),
            turn("openrouter", "openai/router", None),
        ],
    );
    let run = |offline: &str| {
        let out = f
            .command()
            .arg("model")
            .arg("--json")
            .env("PATH", &bin)
            .env("HARN_OFFLINE", offline)
            .output()
            .unwrap();
        rows(out)
    };
    assert!(run("1")[0]["cost_usd"].is_null());
    std::thread::scope(|scope| {
        let mut tasks = Vec::new();
        for _ in 0..3 {
            tasks.push(scope.spawn(|| run("0")));
        }
        for task in tasks.drain(..) {
            for row in task.join().unwrap().as_array().unwrap() {
                assert_eq!(row["cost_usd"], 0.000105);
                assert_eq!(row["cost_sources"], json!(["llm-models"]));
            }
        }
    });
    let calls = f.home.join("calls");
    assert_eq!(
        fs::read_to_string(&calls).unwrap(),
        "models-dev\nopenrouter\n"
    );
    let cache = f.home.join("prices.json");
    assert_eq!(
        fs::metadata(&cache).unwrap().permissions().mode() & 0o777,
        0o600
    );
    let mut content: Value = serde_json::from_slice(&fs::read(&cache).unwrap()).unwrap();
    assert!(content["fetched_at"].as_u64().unwrap() > 0);
    content["fetched_at"] = json!(1);
    content["attempted_at"] = json!(1);
    fs::write(&cache, content.to_string()).unwrap();
    assert_eq!(run("1")[0]["cost_usd"], 0.000105);
    f.config(json!({"pricing":{"source":"llm-models","fetch":false}}));
    assert_eq!(run("0")[0]["cost_usd"], 0.000105);
    assert_eq!(fs::read_to_string(calls).unwrap().lines().count(), 2);
}

#[test]
fn failed_refresh_preserves_prices_rate_limits_retries_and_prints_one_note() {
    let f = Fixture::new();
    f.config(json!({"pricing":{"source":"llm-models"}}));
    f.session(
        "a",
        &f.work,
        &[turn("openai", "test", None), turn("openai", "test", None)],
    );
    let cache = f.home.join("prices.json");
    fs::write(
        &cache,
        json!({"fetched_at":1,"source":"llm-models","models":{
            "openai/test":{"rates":{"input":1,"output":1},"source":"llm-models"}
        }})
        .to_string(),
    )
    .unwrap();
    let run = || {
        f.command()
            .env("PATH", &f.home)
            .env("HARN_OFFLINE", "0")
            .arg("--json")
            .output()
            .unwrap()
    };
    let first = run();
    assert_eq!(
        String::from_utf8_lossy(&first.stderr)
            .matches("pricing refresh unavailable")
            .count(),
        1
    );
    assert_eq!(rows(first)[0]["cost_usd"], 0.00021);
    let next = run();
    assert!(next.stderr.is_empty());
    assert_eq!(rows(next)[0]["cost_usd"], 0.00021);
    let table: Value = serde_json::from_slice(&fs::read(cache).unwrap()).unwrap();
    assert_eq!(table["fetched_at"], 1);
    assert!(table["attempted_at"].as_u64().unwrap() > 1);
}

#[test]
fn project_filter_includes_sibling_directories_in_git_worktree() {
    let f = Fixture::new();
    assert!(
        Command::new("git")
            .args(["init", "--quiet"])
            .current_dir(&f.work)
            .status()
            .unwrap()
            .success()
    );
    let a = f.work.join("a");
    let b = f.work.join("b");
    fs::create_dir(&a).unwrap();
    fs::create_dir(&b).unwrap();
    f.session("a", &a, &[turn("ollama", "test", None)]);
    f.session("b", &b, &[turn("ollama", "test", None)]);
    f.session("c", &f.home, &[turn("ollama", "test", None)]);
    let project = rows(
        f.command()
            .current_dir(&a)
            .args(["--project", "--json"])
            .output()
            .unwrap(),
    );
    assert_eq!(project[0]["sessions"], 2);
}

#[test]
fn unreadable_sessions_make_the_report_fail_as_incomplete() {
    let f = Fixture::new();
    f.session("a", &f.work, &[turn("ollama", "test", None)]);
    let run = |args: &[&str]| {
        let out = f.command().args(args).output().unwrap();
        (
            out.status.code(),
            String::from_utf8(out.stdout).unwrap(),
            String::from_utf8(out.stderr).unwrap(),
        )
    };
    let (code, clean, _) = run(&["--json"]);
    assert_eq!(code, Some(0));
    assert!(!clean.contains("incomplete"), "{clean}");

    // A file that never received a complete record holds no usage to miss.
    let empty = f.home.join("sessions/a/20260228T010000_e.jsonl");
    fs::write(&empty, "").unwrap();
    assert_eq!(run(&["--json"]).0, Some(0));

    // A damaged record, then a damaged header.
    f.session("b", &f.work, &[turn("ollama", "test", None), json!("x")]);
    let damaged = f.home.join("sessions/b/20260228T010000_b.jsonl");
    for text in [None, Some("broken\n")] {
        if let Some(text) = text {
            fs::write(&damaged, text).unwrap();
        }
        let (code, stdout, stderr) = run(&["--json"]);
        assert_eq!(code, Some(1), "{stderr}");
        assert!(stderr.contains("usage is incomplete: 1 "), "{stderr}");
        // Still one JSON array, whose rows no longer claim a full cost.
        let rows: Value = serde_json::from_str(&stdout).unwrap();
        assert_eq!(rows[0]["turns"], 1);
        assert_eq!(rows[0]["incomplete"], true);
        assert!(rows[0]["cost_usd"].is_null());
        let (code, table, _) = run(&[]);
        assert_eq!(code, Some(1));
        assert!(
            table.contains("0.0000?") && table.contains("Every total may be too low"),
            "{table}"
        );
    }
    fs::remove_file(f.home.join("sessions/a/20260228T010000_a.jsonl")).unwrap();
    let (code, stdout, _) = run(&["--json"]);
    assert_eq!((code, stdout.trim()), (Some(1), "[]"));
    fs::remove_file(damaged).unwrap();
    assert_eq!(run(&["--json"]).0, Some(0));
}

#[test]
fn a_damaged_timestamp_only_loses_its_own_session() {
    let f = Fixture::new();
    f.session("a", &f.work, &[turn("ollama", "test", None)]);
    f.session(
        "b",
        &f.work,
        &[
            turn("ollama", "test", None),
            turn("ollama", "test", Some("bad")),
        ],
    );
    let out = f.command().arg("--json").output().unwrap();
    let stderr = String::from_utf8(out.stderr).unwrap();
    assert_eq!(out.status.code(), Some(1), "{stderr}");
    assert!(stderr.contains("skipped session"), "{stderr}");
    assert!(stderr.contains("usage is incomplete: 1 "), "{stderr}");
    let rows: Value = serde_json::from_slice(&out.stdout).unwrap();
    assert_eq!(rows[0]["turns"], 1);
    assert_eq!(rows[0]["incomplete"], true);
    assert!(rows[0]["cost_usd"].is_null());
}
