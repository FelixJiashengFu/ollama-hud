"""Reproduce named Lab studies without installing anything or overwriting runs.

Default action only prints the plan. --run executes listed studies sequentially.
The Rust scheduler checks resources again before every arm. Input fixtures are
public synthetic data. Results omit answer text except for the explicit
code-check study, which stores the public fixture's output for format review.
"""

import argparse
import json
import subprocess
import sys
from pathlib import Path

MAIN = [
    "copy",
    "edit",
    "correction",
    "code",
    "json",
    "markdown",
    "summary",
    "translation",
    "science",
    "free",
]
EDIT = [f"mutate_{p}" for p in [0, 5, 10, 20, 40, 60, 80, 100]]
PLAIN = [name.replace("mutate_", "plain_") for name in EDIT]
BASIC = ["copy", "edit", "free"]
FORMAT = ["copy", "edit", "strict_copy", "strict_edit"]
BASE = {
    "mode": "ab",
    "contexts": [2048],
    "temperature": 0,
    "seed": 42,
    "warmups": 2,
    "repeats": 6,
    "max_tokens": 128,
    "batch": 512,
    "parallel": 1,
    "cache": "cold",
    "budget_s": 7200,
    "trace": True,
    "save_outputs": False,
}


def config(name, models, workloads, **settings):
    return dict(BASE, name=name, models=models, workloads=workloads, **settings)


def study(name, model="qwen3:8b", tasks=BASIC, **settings):
    return config(name, [model], tasks, **settings)


PLAN = {
    "ab-8b": study("Qwen3 8B · 18 workloads · paired N-gram", tasks=MAIN + EDIT),
    "ab-4b": study("Qwen3 4B · 18 workloads · paired N-gram", "qwen3:4b", MAIN + EDIT),
    "matched-4b": study(
        "Qwen3 4B · shared template · 18 workloads", "qwen3:4b-q4_K_M", MAIN + EDIT
    ),
    "quant-4b": study(
        "Qwen3 4B Q8_0 · matched tasks",
        "qwen3:4b-q8_0",
        BASIC + ["correction", "json", "markdown"],
    ),
    "legacy-05b": study("Qwen2.5 0.5B · historical controls on CUDA", "qwen2.5:0.5b", BASIC),
    "ab-06b": study("Qwen3 0.6B · 18 workloads · paired N-gram", "qwen3:0.6b", MAIN + EDIT),
    "stress-8b": study(
        "Qwen3 8B · sustained 5 min",
        tasks=["free"],
        mode="stress",
        duration_s=300,
        trace=False,
        repeats=1,
        max_tokens=128,
    ),
    "code-06b": study("Qwen3 0.6B · code with shorter cap", "qwen3:0.6b", ["code"], max_tokens=32),
    "compare": config(
        "Identical tasks · three Qwen3 sizes",
        ["qwen3:0.6b", "qwen3:4b-q4_K_M", "qwen3:8b"],
        ["correction", "json", "free"],
        mode="compare",
        repeats=3,
        trace=False,
    ),
    "trace-off": study("Qwen3 8B · trace disabled", tasks=BASIC + ["markdown"], trace=False),
    "trace-on": study("Qwen3 8B · trace enabled", tasks=BASIC + ["markdown"], trace=True),
    "cap-256": study("Qwen3 8B · 256 token cap", tasks=BASIC, max_tokens=256),
    "cap-512": study("Qwen3 8B · 512 token cap", tasks=BASIC, max_tokens=512),
    "cache-cold": study(
        "Qwen3 8B · 5% edit first in every fresh arm",
        tasks=["mutate_5"],
        max_tokens=256,
    ),
    "cache-warm": study(
        "Qwen3 8B · identical 5% edit after explicit priming",
        tasks=["mutate_5"],
        max_tokens=256,
        cache="warm",
    ),
    "format-8b": study(
        "Qwen3 8B · explicit line endings and unchanged grading",
        tasks=FORMAT,
        max_tokens=512,
    ),
    "format-4b": study(
        "Qwen3 4B · explicit line endings and unchanged grading",
        "qwen3:4b-q4_K_M",
        FORMAT,
        max_tokens=512,
    ),
    "format-06b": study(
        "Qwen3 0.6B · explicit line endings and unchanged grading",
        "qwen3:0.6b",
        FORMAT,
        max_tokens=512,
    ),
    "edit-256": study("Qwen3 8B · controlled changes, 256 tokens", tasks=EDIT, max_tokens=256),
    "plain-256": study(
        "Qwen3 8B · controlled changes and explicit LF, 256 tokens",
        tasks=PLAIN,
        max_tokens=256,
    ),
    "line-check": study(
        "Qwen3 8B · 5% value check with and without line instructions",
        tasks=["mutate_5", "plain_5"],
        max_tokens=256,
    ),
    "edit-direct": study(
        "Qwen3 8B · controlled edits, lookup 6, draft 16",
        tasks=EDIT,
        backend="llama-server",
        ngram_m=16,
        ngram_n=6,
        max_tokens=256,
    ),
    # Hold native prompt rendering and draft budget fixed. Cross only
    # matching length and whether the task requires plain-text line ends.
    "plain-direct": study(
        "Qwen3 8B · native explicit LF, lookup 6, draft 16",
        tasks=PLAIN,
        backend="llama-server",
        ngram_m=16,
        ngram_n=6,
        max_tokens=256,
    ),
    "edit-direct-12": study(
        "Qwen3 8B · native original, lookup 12, draft 16",
        tasks=EDIT,
        backend="llama-server",
        ngram_m=16,
        ngram_n=12,
        max_tokens=256,
    ),
    "plain-direct-12": study(
        "Qwen3 8B · native explicit LF, lookup 12, draft 16",
        tasks=PLAIN,
        backend="llama-server",
        ngram_m=16,
        ngram_n=12,
        max_tokens=256,
    ),
    "serial-direct": study(
        "Qwen3 8B · one native slot and default N-grams",
        tasks=BASIC + ["json", "markdown"],
        backend="llama-server",
        repeats=6,
    ),
    "parallel-proof": study(
        "Qwen3 8B · two slots with batch-zero evidence",
        tasks=BASIC + ["json", "markdown"],
        parallel=2,
        backend="llama-server",
        repeats=6,
    ),
    "parallel-direct": study(
        "Qwen3 8B · two slots with per-response draft counters",
        tasks=BASIC + ["json", "markdown"],
        parallel=2,
        backend="llama-server",
        repeats=3,
    ),
    "direct": study(
        "Qwen3 8B · bundled completion endpoint",
        tasks=BASIC + ["markdown"],
        backend="llama-server",
        ngram_m=16,
        ngram_n=6,
        repeats=6,
    ),
    "context": study(
        "Qwen3 8B · context sweep",
        tasks=["correction", "free"],
        mode="context",
        contexts=[512, 1024, 2048, 4096, 8192],
        speculative=True,
        repeats=2,
    ),
    "long-context": study(
        "Qwen3 0.6B · context sweep",
        "qwen3:0.6b",
        ["correction", "free"],
        mode="context",
        contexts=[512, 1024, 2048, 4096, 8192, 16384, 32768],
        repeats=2,
        speculative=True,
    ),
    "context-ab": study(
        "Qwen3 8B · paired context sweep",
        tasks=["copy", "correction", "free"],
        contexts=[512, 2048, 8192],
        repeats=3,
    ),
    "input-8b": study(
        "Qwen3 8B · actual input demand at fixed capacity",
        tasks=["prefix_0", "prefix_48", "prefix_192", "prefix_384"],
        contexts=[8192],
        max_tokens=96,
        repeats=6,
    ),
    "parallel": study(
        "Qwen3 8B · two simultaneous requests",
        tasks=["copy", "edit", "free"],
        parallel=2,
        repeats=3,
    ),
    "tune-8b": study(
        "Qwen3 8B · latency search",
        tasks=["correction"],
        mode="tune",
        max_trials=8,
        objective="latency",
        repeats=3,
        trace=False,
    ),
    "tune-06b": study(
        "Qwen3 0.6B · latency search",
        "qwen3:0.6b",
        ["correction"],
        mode="tune",
        max_trials=8,
        objective="latency",
        repeats=3,
        trace=False,
    ),
    "tune-throughput": study(
        "Qwen3 0.6B · aggregate throughput",
        "qwen3:0.6b",
        ["markdown"],
        mode="tune",
        max_trials=6,
        objective="throughput",
        repeats=6,
        trace=False,
    ),
    "tune-memory": study(
        "Qwen3 0.6B · runner RSS",
        "qwen3:0.6b",
        ["correction"],
        mode="tune",
        max_trials=5,
        objective="memory",
        repeats=3,
        trace=False,
    ),
    "tune-ttft": study(
        "Qwen3 0.6B · first token",
        "qwen3:0.6b",
        ["correction"],
        mode="tune",
        max_trials=5,
        objective="ttft",
        repeats=6,
        trace=False,
    ),
    "tune-balanced": study(
        "Qwen3 0.6B · throughput with resource constraints",
        "qwen3:0.6b",
        ["markdown"],
        mode="tune",
        max_trials=6,
        objective="balanced",
        repeats=3,
        trace=False,
    ),
    "tune-energy": study(
        "Qwen3 8B · board energy",
        tasks=["json"],
        mode="tune",
        objective="energy",
        max_trials=4,
        repeats=6,
        trace=False,
    ),
    "tune-direct": study(
        "Qwen3 0.6B · expanded native controls",
        "qwen3:0.6b",
        ["correction"],
        mode="tune",
        max_trials=13,
        objective="latency",
        backend="llama-server",
        repeats=3,
        trace=False,
    ),
    "tune-confirm": study(
        "Qwen3 8B · six-round latency holdout",
        tasks=["correction"],
        mode="tune",
        max_trials=4,
        objective="latency",
        repeats=6,
        trace=False,
    ),
    "code-check": study(
        "Qwen3 8B · inspect synthetic code format",
        tasks=["code"],
        repeats=1,
        save_outputs=True,
    ),
    "complete-4b": study(
        "Qwen3 4B · full 12-row fixture",
        "qwen3:4b-q4_K_M",
        ["copy", "edit"],
        max_tokens=512,
    ),
    "complete-06b": study(
        "Qwen3 0.6B · full 12-row fixture",
        "qwen3:0.6b",
        ["copy", "edit"],
        max_tokens=512,
    ),
    "steady-8b": study(
        "Qwen3 8B · replayable control",
        tasks=["json", "markdown", "correction"],
        repeats=6,
        trace=False,
    ),
    "quant-06b": study(
        "Qwen3 0.6B Q8_0 · matched tasks", "qwen3:0.6b-q8_0", BASIC + ["correction"]
    ),
    "gemma-12b": study(
        "Gemma 4 12B QAT · cross-family probe",
        "gemma4:12b-it-qat",
        BASIC + ["correction", "markdown"],
        repeats=3,
        contexts=[1024],
    ),
    "gemma-12b-2048": study(
        "Gemma 4 12B QAT · matched runtime context",
        "gemma4:12b-it-qat",
        BASIC + ["correction", "json", "markdown"],
        repeats=6,
    ),
    "code-8b-recheck": study(
        "Qwen3 8B · standalone function validation", tasks=["code"], repeats=6
    ),
    "code-format": study(
        "Qwen3 8B · two prompts and one function validator",
        tasks=["code", "strict_code"],
    ),
    "regression-off": study(
        "Qwen3 8B · OFF reference for regression",
        tasks=["correction", "json", "markdown"],
        mode="compare",
        repeats=6,
        trace=False,
    ),
    "regression-on": study(
        "Qwen3 8B · ON comparator for regression",
        tasks=["correction", "json", "markdown"],
        mode="compare",
        repeats=6,
        trace=False,
        speculative=True,
    ),
    "ornith-9b-2048": study(
        "Ornith 1.5 9B · cross-family controls",
        "ornith-1.5:9b",
        BASIC + ["correction", "json", "markdown"],
        repeats=3,
    ),
    "ornith-evidence": study(
        "Ornith 1.5 9B · independent counter evidence",
        "ornith-1.5:9b",
        BASIC + ["correction", "json", "markdown"],
        repeats=1,
    ),
    "ornith-no-trace": study(
        "Ornith 1.5 9B · counter check without per-step tracing",
        "ornith-1.5:9b",
        BASIC + ["correction", "json", "markdown"],
        repeats=2,
        trace=False,
    ),
    "ornith-9b": study(
        "Ornith 1.5 9B · cross-family probe",
        "ornith-1.5:9b",
        BASIC + ["correction", "markdown"],
        repeats=3,
        contexts=[1024],
    ),
}


def main():
    p = argparse.ArgumentParser(description=__doc__)
    p.add_argument("studies", nargs="*", help="Space-separated study IDs")
    p.add_argument("--out", type=Path, help="New study files go in this directory")
    p.add_argument("--hud", type=Path, help="Path to the built ollama-hud executable")
    p.add_argument("--data-dir", type=Path, help="Persistent local experiment journal")
    p.add_argument("--models", type=Path, help="Optional separate library of installed models")
    p.add_argument("--run", action="store_true", help="Run the selected local benchmarks")
    args = p.parse_args()
    if not args.studies and not args.run:
        print(json.dumps(PLAN, ensure_ascii=False, indent=2))
        return
    if not args.studies or any(n not in PLAN for n in args.studies):
        p.error("Specify named studies from: " + ", ".join(PLAN))
    if args.out is None or (args.run and not args.hud):
        p.error("--out is required, and --run requires --hud")
    args.out.mkdir(parents=True, exist_ok=True)
    for name in args.studies:
        path = args.out / (name + ".config.json")
        dest = args.out / (name + ".json")
        csv = args.out / (name + ".csv")
        if dest.exists() or csv.exists():
            raise SystemExit(f"Existing result for {name}. Choose a new directory.")
        if path.exists():
            if json.loads(path.read_text(encoding="utf-8")) != PLAN[name]:
                raise SystemExit(f"Existing config differs: {path}")
        else:
            with path.open("x", encoding="utf-8") as f:
                json.dump(PLAN[name], f, ensure_ascii=False, indent=2)
                f.write("\n")
        if not args.run:
            continue
        cmd = [
            str(args.hud.resolve()),
            "lab",
            "--config",
            str(path),
            "--output",
            str(dest),
            "--csv",
            str(csv),
        ]
        if args.data_dir:
            cmd += ["--data-dir", str(args.data_dir)]
        if args.models:
            cmd += ["--models", str(args.models)]
        print("Running", name, flush=True)
        result = subprocess.run(cmd, check=False)
        if result.returncode:
            sys.exit(result.returncode)
        data = json.loads(dest.read_text(encoding="utf-8"))
        summary = data["summary"]
        print(
            name,
            data["status"],
            summary["succeeded"],
            "completed requests,",
            len(summary["pairs"]),
            "verified pairs,",
            len(summary["excluded_pairs"]),
            "excluded pairs",
            flush=True,
        )
        if summary["failed"] or summary["excluded_pairs"] or data["data_quality"] != "measured":
            raise SystemExit("Review incomplete or unverified rows before continuing.")


if __name__ == "__main__":
    main()
