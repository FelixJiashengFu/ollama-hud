"""Compare warmed CLI runs on an idle Ollama instance. Does not unload models."""
import argparse
import json
import statistics
import subprocess
import tempfile
import time
from pathlib import Path


def main():
    p = argparse.ArgumentParser(description=__doc__)
    p.add_argument("--baseline", help="optional pre-parallel HUD binary")
    p.add_argument("--hud", default="target/release/ollama-hud")
    p.add_argument("--model", default="qwen2.5:0.5b")
    p.add_argument("--port", type=int, default=11434)
    p.add_argument("--pairs", type=int, default=5)
    p.add_argument("--parallel", type=int, choices=range(1, 9), default=4)
    p.add_argument("--merge", action="store_true", help="separately test exact repeats at fixed concurrency")
    args = p.parse_args()
    if args.pairs < 1 or (args.merge and args.baseline):
        p.error("pairs must be positive. Use the current binary for both arms of --merge")
    prompts = [f"Lesson {i}. Explain how plants turn sunlight into energy, step by step, in 200 words."
               for i in range(4)]
    if args.merge:
        prompts = prompts[:2] * 2
    arms = ["serial", "parallel"] if not args.merge else ["full", "merged"]
    with tempfile.TemporaryDirectory() as root:
        path = Path(root) / "prompts.json"
        path.write_text(json.dumps(prompts), encoding="utf-8")

        def run(arm):
            binary = args.baseline if args.baseline and arm == "serial" else args.hud
            cmd = [binary, "batch", "--model", args.model, "--ollama", f"127.0.0.1:{args.port}",
                   "--ctx", "2048", "--max-tokens", "96", "--seed", "42", "--input", str(path)]
            if arm != "serial":
                cmd.extend(["--parallel", str(args.parallel)])
            if arm == "merged":
                cmd.append("--merge-duplicates")
            start = time.perf_counter()
            data = subprocess.check_output(cmd)
            wall = time.perf_counter() - start
            report = json.loads(data)
            rows = report["results"]
            if not report["summary"]["done"] or [r["index"] for r in rows] != list(range(len(prompts))):
                raise RuntimeError("incomplete or unordered results")
            generated = [r for r in rows if r.get("reused_from") is None]
            tokens = sum(r["decoded"] for r in generated)
            times = dict(wall_ms=1000*wall, decoded=tokens, throughput_tps=tokens/wall,
                         generated=len(generated), ttft_p50_ms=statistics.median(r["ttft_ms"] for r in generated))
            return times, [(r.get("thinking"), r["response"]) for r in rows]

        for arm in arms:
            run(arm)
        runs = []
        for pair in range(args.pairs):
            row = {"pair": pair+1}
            answers = {}
            for arm in arms[::(-1 if pair % 2 else 1)]:
                row[arm], answers[arm] = run(arm)
            row["identical"] = sum(a == b for a, b in zip(*answers.values()))
            runs.append(row)
        medians = {arm:{key:statistics.median(r[arm][key] for r in runs) for key in runs[0][arm]} for arm in arms}
        print(json.dumps(dict(model=args.model, parallel=args.parallel, prompts=prompts,
                              medians=medians, runs=runs), indent=2))


if __name__ == "__main__":
    main()
