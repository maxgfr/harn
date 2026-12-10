#!/usr/bin/env python3
"""Summarize completed runs without invoking any agents."""
import argparse
import os
import json
from pathlib import Path
import statistics
from scripts.footprint import table as footprint_table
from scripts.runner import CONFIGS, TASKS, read_jsonl, num

ROOT = Path(__file__).resolve().parent


def median(rows, key, decimals=1):
    values = [value for row in rows if (value := num(row.get(key))) is not None]
    if not values:
        return "—"
    value = statistics.median(values)
    return f"{value:,.{decimals}f}".rstrip("0").rstrip(".") if decimals else f"{value:,.0f}"


def passes(rows):
    if not rows:
        return "—"
    count = sum(row.get("pass") is True for row in rows)
    return f"{count}/{len(rows)} ({count / len(rows):.0%})"


def cost(rows):
    values = [v for row in rows if (v := num(row.get("cost_usd_or_null"))) is not None]
    return f"${sum(values):.4f} ({len(values)}/{len(rows)} known)" if values else "—"


def main():
    parser = argparse.ArgumentParser(description=__doc__)
    parser.add_argument("--results", default=os.environ.get("BENCH_RESULTS", "results.jsonl"))
    parser.add_argument("--overhead", default=os.environ.get("BENCH_OVERHEAD", "overhead.jsonl"))
    parser.add_argument("--output", default="REPORT.md")
    args = parser.parse_args()
    results = read_jsonl(ROOT / args.results)
    # One record per run key, latest wins if logs have been merged manually.
    unique = {}
    for row in results:
        if row.get("config") in CONFIGS and row.get("task") in TASKS and type(row.get("rep")) is int:
            unique[(row["config"], row["task"], row["rep"])] = row
    rows = list(unique.values())
    overhead = {r["config"]: r for r in read_jsonl(ROOT / args.overhead) if r.get("config") in CONFIGS}
    lines = ["# Coding agent benchmark", "", "## CLI footprint", ""]
    footprint_file = ROOT / "footprint.json"
    if footprint_file.exists():
        lines.append(footprint_table(json.loads(footprint_file.read_text())))
    else:
        lines.append("No footprint data. Run `./footprint.sh`.")
    lines += ["", "Installed size is the apparent file size of the resolved executable and bundled artifacts "
              "(or Pi's complete dependency tree). Timing is 20 `--version` launches after 3 warmups; "
              "P90 is nearest-rank and RSS is the maximum observed. These are startup measurements, not inference measurements.",
              "", "## Benchmark results", ""]
    lines += ["| Config | Pass rate | Median wall (s) | Median input | Median cached | Median output | Median turns | Median tool calls | Total known USD |",
              "|---|---:|---:|---:|---:|---:|---:|---:|---:|"]
    for config in CONFIGS:
        subset = [r for r in rows if r["config"] == config and r["task"] != "repo-qa"]
        fields = [config, passes(subset), median(subset, "wall_s", 3)]
        fields += [median(subset, key) for key in ("input_tokens", "cached_tokens", "output_tokens", "turns", "tool_calls")]
        fields.append(cost(subset))
        lines.append("| " + " | ".join(fields) + " |")
    lines += ["", f"Completed runs: **{len(rows)}**. The scored summary excludes the ambiguous repo-qa task. Other attempts, including failures and timeouts, "
              "contribute to medians when the metric is available. Missing metrics are omitted from medians. "
              "Input includes cache reads and writes; cached is the read subset. Turns and tool-call definitions "
              "differ by CLI; costs are reported, not estimated.", "", "## Per-task pass matrix", "",
              "| Config | " + " | ".join(TASKS) + " |",
              "|---|" + "---:|" * len(TASKS)]
    for config in CONFIGS:
        fields = [passes([r for r in rows if r["config"] == config and r["task"] == task]) for task in TASKS]
        lines.append("| " + " | ".join([config, *fields]) + " |")
    lines += ["", "## Baseline prompt overhead", "", '| Config | First-turn input (incl. cached) | Wall (s) | Status |',
              "|---|---:|---:|---|"]
    for config in CONFIGS:
        row = overhead.get(config)
        if row is None:
            lines.append(f"| {config} | — | — | Not run |")
        else:
            status = "Timed out" if row.get("timed_out") else f"Exit {row.get('exit_code', '—')}"
            lines.append(f"| {config} | {median([row], 'first_turn_input_tokens', 0)} | {median([row], 'wall_s', 3)} | {status} |")
    lines += ["", 'Prompt: `Reply with exactly: ok` in an empty directory. Codex and wrapped Claude '
              'expose aggregate rather than inner-turn usage; for these configs the first-turn value is only '
              'inferred for a trivial run without observed tool calls.']
    lines += ["", "## Input accounting on the scored tasks", "",
              "| Config | Total input | Uncached | Cache reads | Cache share | Weighted input |",
              "|---|---:|---:|---:|---:|---:|"]
    for config in ("harn-sol", "codex-sol"):
        subset = [r for r in rows if r["config"] == config and r["task"] != "repo-qa"]
        if not subset or any(r.get(k) is None for r in subset for k in ("input_tokens", "cached_tokens")):
            continue
        total = sum(r["input_tokens"] for r in subset)
        cached = sum(r["cached_tokens"] for r in subset)
        uncached = total - cached
        share = f"{cached / total:.1%}" if total else "—"
        lines.append(f"| {config} | {total:,} | {uncached:,} | {cached:,} | {share} | {uncached + 0.1 * cached:,.1f} |")
    lines += ["", "Weighted input counts each uncached token at one unit and each cache read at 0.1 units. It excludes output and subscription charges."]
    output = ROOT / args.output
    output.write_text("\n".join(lines) + "\n", encoding="utf-8")
    print(f"Wrote {output.name}")


if __name__ == "__main__":
    main()
