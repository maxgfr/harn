"""Shared execution, JSONL interpretation, and locked result persistence."""
from contextlib import contextmanager
import fcntl
import json
import os
from pathlib import Path
import re
import shutil
import signal
import subprocess
import sys
import time
import tempfile

ROOT = Path(__file__).resolve().parent.parent
CONFIGS = ("harn-sol", "harn-sol-freehand", "harn-claude", "harn-local", "codex-sol", "claude-sonnet")
TASKS = (
    "py-bugfix", "py-feature", "js-refactor", "rust-fix", "repo-qa", "multi-step",
    "misdirected-bug", "config-precedence", "thread-race", "rust-trait-feature", "big-file-edit",
)
TIMEOUT = 900


def agent_env(config, directory):
    env = dict(os.environ)
    if config == "harn-claude":
        # Isolated harn home whose config passes --setting-sources to the claude CLI.
        home = directory / "harn-home"
        home.mkdir(mode=0o700, exist_ok=True)
        (home / "config.json").write_text(json.dumps({
            "claude_code": {"args": ["--setting-sources", "project,local"]}
        }))
        env["HARN_HOME"] = str(home)
    return env


def command(config, work, prompt):
    if config.startswith("harn-"):
        model = {
            "harn-sol": "chatgpt/gpt-6.2-sol",
            "harn-sol-freehand": "chatgpt/gpt-6.2-sol",
            "harn-claude": "claude-code/sonnet",
            "harn-local": "ollama/hf.co/LiquidAI/LFM3-1.7B-GGUF:Q4_K_M",
        }[config]
        flags = {"harn-claude": ["--claude-permission-mode", "bypassPermissions"],
                 "harn-sol": ["--reasoning", "high", "--mode", "tools"],
                 "harn-sol-freehand": ["--reasoning", "high", "--freehand"]}.get(config, [])
        return [os.environ.get("BENCH_HARN", str(ROOT.parent / "target/release/harn")), "-m", model, *flags, "--json", "--no-session", prompt]
    if config == "codex-sol":
        return ["codex", "exec", "-m", "gpt-6.2-sol", "--json",
                "--skip-git-repo-check", "--ephemeral", "--ignore-user-config",
                "-c", "model_reasoning_effort=high",
                "--dangerously-bypass-approvals-and-sandbox", "-C", str(work), prompt]
    binary = shutil.which("claude")
    if not binary:
        raise FileNotFoundError("claude executable not found on PATH")
    return [str(Path(binary).resolve()), "-p", "--output-format", "stream-json",
            "--verbose", "--setting-sources", "project,local", "--model", "sonnet", "--permission-mode", "bypassPermissions", prompt]


def read_jsonl(path):
    """Ignore non-JSON lines and truncated events, but keep complete objects."""
    if not path.exists():
        return []
    records = []
    with path.open(encoding="utf-8", errors="replace") as stream:
        for line in stream:
            try:
                obj = json.loads(line)
            except ValueError:
                continue
            if isinstance(obj, dict):
                records.append(obj)
    return records


def mapping(value):
    return value if isinstance(value, dict) else {}


def num(value):
    return value if type(value) in (int, float) and 0 <= value < float("inf") else None


def add(*values):
    return sum(values) if all(v is not None for v in values) else None


def usage(value, family):
    """Normalize input to total prompt tokens, cached to cache-read subset."""
    u = mapping(value)
    if family == "harn":
        return (add(num(u.get("input")), num(u.get("cache_read")), num(u.get("cache_write"))),
                num(u.get("cache_read")), num(u.get("output")))
    if family == "claude":
        return (add(num(u.get("input_tokens")), num(u.get("cache_read_input_tokens", 0)),
                    num(u.get("cache_creation_input_tokens", 0))),
                num(u.get("cache_read_input_tokens")), num(u.get("output_tokens")))
    return (num(u.get("input_tokens")), num(u.get("cached_input_tokens")),
            num(u.get("output_tokens")))


def aggregate(values):
    return tuple(add(*column) for column in zip(*values)) if values else (None, None, None)


def blocks_text(blocks):
    if isinstance(blocks, str):
        return blocks
    if isinstance(blocks, list):
        return "".join(b["text"] for b in blocks if isinstance(b, dict)
                       and b.get("type") == "text" and isinstance(b.get("text"), str))
    return ""


def parse_stream(config, events):
    result = {"input_tokens": None, "cached_tokens": None, "output_tokens": None,
              "turns": None, "tool_calls": None, "cost_usd_or_null": None}
    final = ""
    first = None
    totals = (None, None, None)
    if config.startswith("harn-"):
        turns, calls, last_result = [], [], None
        for event in events:
            data = mapping(event.get("data"))
            kind = event.get("type")
            if kind == "turn_end":
                turns.append(data)
                status = data.get("status")
                if isinstance(status, str):
                    match = re.search(r"\$([0-9]+(?:\.[0-9]+)?)", status)
                    if match:
                        result["cost_usd_or_null"] = float(match.group(1))
            elif kind == "tool_start":
                calls.append(data)
            elif kind == "result":
                last_result = data
                if isinstance(data.get("text"), str):
                    final = data["text"]
        per_turn = [usage(t.get("usage"), "harn") for t in turns]
        if turns:
            totals = aggregate(per_turn)
            first = per_turn[0][0]
            result["turns"] = len(turns)
            result["tool_calls"] = len(calls)
        if last_result is not None and not last_result.get("is_error"):
            last = usage(last_result.get("usage"), "harn")
            totals = tuple(a if a is not None else b for a, b in zip(last, totals))
            result["tool_calls"] = len(calls)
            if not turns and config != "harn-claude":
                first = None
        if calls:
            result["tool_calls"] = len(calls)
            # Wrapped Claude reports one aggregate turn, not individual API turns.
            if config == "harn-claude":
                first = None
    elif config == "codex-sol":
        turns, calls = [], set()
        anonymous = 0
        for event in events:
            kind = event.get("type")
            if kind == "turn.completed":
                turns.append(usage(event.get("usage"), "codex"))
            if kind in ("item.started", "item.updated", "item.completed"):
                item = mapping(event.get("item"))
                if item.get("type") in ("command_execution", "file_change"):
                    if isinstance(item.get("id"), (str, int)):
                        calls.add(item["id"])
                    elif kind == "item.completed":
                        anonymous += 1
                if kind == "item.completed" and item.get("type") == "agent_message":
                    if isinstance(item.get("text"), str):
                        final = item["text"]
        totals = aggregate(turns)
        if turns:
            result["turns"] = len(turns)
            result["tool_calls"] = len(calls) + anonymous
            # Codex exposes aggregate usage per top-level turn only.
            if not calls and not anonymous and len(turns) == 1:
                first = turns[0][0]
        elif calls or anonymous:
            result["tool_calls"] = len(calls) + anonymous
    else:
        calls, anonymous, last_result = set(), 0, None
        assistant_seen = False
        for event in events:
            kind = event.get("type")
            if kind == "assistant":
                assistant_seen = True
                message = mapping(event.get("message"))
                if first is None and message.get("usage") is not None:
                    first = usage(message["usage"], "claude")[0]
                content = message.get("content")
                text = blocks_text(content)
                if text:
                    final = text
                if isinstance(content, list):
                    for block in content:
                        if isinstance(block, dict) and block.get("type") == "tool_use":
                            if isinstance(block.get("id"), str):
                                calls.add(block["id"])
                            else:
                                anonymous += 1
            elif kind == "result":
                last_result = event
                if isinstance(event.get("result"), str):
                    final = event["result"]
        if last_result is not None:
            totals = usage(last_result.get("usage"), "claude")
            result["turns"] = num(last_result.get("num_turns"))
            result["cost_usd_or_null"] = num(last_result.get("total_cost_usd"))
            if result["turns"] == 1 and totals[0] is not None:
                first = totals[0]
        if assistant_seen or last_result is not None:
            result["tool_calls"] = len(calls) + anonymous
    result.update(zip(("input_tokens", "cached_tokens", "output_tokens"), totals))
    return result, final, first


@contextmanager
def lock(path):
    path.parent.mkdir(parents=True, exist_ok=True)
    with path.open("a") as stream:
        fcntl.flock(stream, fcntl.LOCK_EX)
        yield


def append(path, row):
    # Serialize all writers, and repair a partial trailing line after interruption.
    with lock(path.with_suffix(".lock")):
        with path.open("a+b") as stream:
            stream.seek(0, os.SEEK_END)
            if stream.tell():
                stream.seek(-1, os.SEEK_END)
                if stream.read(1) != b"\n":
                    stream.write(b"\n")
            stream.write((json.dumps(row, allow_nan=False) + "\n").encode())
            stream.flush()
            os.fsync(stream.fileno())


def execute(config, work, prompt, directory):
    start = time.monotonic()
    timed_out = False
    with (directory / "out.jsonl").open("wb") as out, (directory / "err.txt").open("wb") as err:
        try:
            process = subprocess.Popen(command(config, work, prompt), cwd=work, env=agent_env(config, directory), stdin=subprocess.DEVNULL,
                                       stdout=out, stderr=err, start_new_session=True)
        except OSError as exc:
            err.write((str(exc) + "\n").encode())
            exit_code = 127
        else:
            try:
                exit_code = process.wait(timeout=TIMEOUT)
            except subprocess.TimeoutExpired:
                timed_out = True
                # Kill descendants as well as the CLI, rather than leaving tools running.
                try:
                    os.killpg(process.pid, signal.SIGKILL)
                except ProcessLookupError:
                    pass
                exit_code = process.wait()
            except KeyboardInterrupt:
                try:
                    os.killpg(process.pid, signal.SIGKILL)
                except ProcessLookupError:
                    pass
                process.wait()
                raise
    wall_s = round(time.monotonic() - start, 3)
    if exit_code < 0:
        exit_code = 128 - exit_code
    metrics, final, first = parse_stream(config, read_jsonl(directory / "out.jsonl"))
    (directory / "final.txt").write_text(final + ("\n" if final else ""), encoding="utf-8")
    return {**metrics, "wall_s": wall_s,
            "exit_code": exit_code, "timed_out": timed_out}, first


def git_init(work):
    # Ignore inherited repository overrides; all Git writes stay in this run.
    env = {k: v for k, v in os.environ.items() if not k.startswith("GIT_")}
    env.update(GIT_CONFIG_NOSYSTEM="1", GIT_CONFIG_GLOBAL=os.devnull)
    base = ["git", "-c", "core.hooksPath=/dev/null"]
    for args in (["init", "-q", "--template="], ["add", "-A"],
                 ["-c", "commit.gpgsign=false", "-c", "user.name=Benchmark",
                  "-c", "user.email=benchmark", "commit", "-qm", "Initial fixture"]):
        subprocess.run(base + args, cwd=work, env=env, check=True)


def fresh_work(directory, source=None):
    work = directory / "work"
    if work.exists():
        shutil.rmtree(work)
    if source:
        shutil.copytree(source, work)
    else:
        work.mkdir(parents=True)
    return work


def run(config, task, rep):
    if config not in CONFIGS or task not in TASKS or rep < 1:
        raise ValueError("invalid config, task or repetition")
    directory = ROOT / os.environ.get("BENCH_RUNS", "runs") / config / task / str(rep)
    key = {"config": config, "task": task, "rep": rep}
    results = ROOT / os.environ.get("BENCH_RESULTS", "results.jsonl")
    # Per-run lock prevents a second bench invocation from duplicating work.
    with lock(directory / ".run.lock"):
        if any(all(row.get(k) == v for k, v in key.items()) for row in read_jsonl(results)):
            print(f"SKIP {config}/{task}/{rep}", flush=True)
            return
        print(f"RUN  {config}/{task}/{rep}", flush=True)
        fixture = ROOT / "tasks" / task
        work = fresh_work(directory, fixture / "repo")
        git_init(work)
        metrics, _ = execute(config, work, (fixture / "prompt.txt").read_text().strip(), directory)
        with (directory / "check.log").open("wb") as log:
            try:
                checked = subprocess.run([str(fixture / "check.sh"), str(work), str(directory / "final.txt")],
                                         stdout=log, stderr=subprocess.STDOUT, timeout=120,
                                         env={**os.environ, "TMPDIR": str(directory)})
                passed = checked.returncode == 0
            except (OSError, subprocess.TimeoutExpired) as exc:
                log.write((str(exc) + "\n").encode())
                passed = False
        append(results, {**key, **metrics, "pass": passed})
        print(f"{'PASS' if passed else 'FAIL'} {config}/{task}/{rep} ({metrics['wall_s']:.3f}s)", flush=True)


def overhead(config):
    if config not in CONFIGS:
        raise ValueError("invalid config")
    directory = ROOT / "overhead-runs" / config
    path = ROOT / os.environ.get("BENCH_OVERHEAD", "overhead.jsonl")
    with lock(directory / ".run.lock"):
        if any(row.get("config") == config for row in read_jsonl(path)):
            print(f"SKIP overhead {config}", flush=True)
            return
        with tempfile.TemporaryDirectory(prefix="harn-overhead-") as work:
            metrics, first = execute(config, Path(work), "Reply with exactly: ok", directory)
        append(path, {"config": config, "first_turn_input_tokens": first,
                      "wall_s": metrics["wall_s"], "exit_code": metrics["exit_code"],
                      "timed_out": metrics["timed_out"]})
        print(f"{config}: {first} input tokens, {metrics['wall_s']:.3f}s", flush=True)


if __name__ == "__main__":
    if len(sys.argv) == 5 and sys.argv[1] == "run":
        run(sys.argv[2], sys.argv[3], int(sys.argv[4]))
    elif len(sys.argv) == 3 and sys.argv[1] == "overhead":
        overhead(sys.argv[2])
    else:
        sys.exit("usage: runner.py run CONFIG TASK REP | overhead CONFIG")
