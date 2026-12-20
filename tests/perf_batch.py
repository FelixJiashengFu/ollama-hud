"""Local A/B benchmark. Use a dedicated Ollama instance: every run unloads the selected model."""
import argparse
import json
import statistics
import subprocess
import sys
import tempfile
import time
import urllib.request
from pathlib import Path


def prompts(shared=True):
    def report(name, count, offset):
        rows = [name]
        for hour in range(1, count + 1):
            t = hour + offset
            rows.append(f"Hour {hour}: {12+t%11} arrivals, {14+t%9} departures, "
                        f"mean delay {3*t%17} minutes, visibility {6+t%5} km.")
        return "\n".join(rows)

    background = report("Regional reference", 36, 0) + "\n\n" if shared else ""
    return [
        background + report(name + " airport", 18, i * 3) +
        f"\n\nFor {name} airport, give only the number of {field} in hour {hour}."
        for field, hour in [("arrivals", 1), ("departures", 12), ("arrivals", 17)]
        for i, name in enumerate(["North", "South", "West"])
    ]


def main():
    parser = argparse.ArgumentParser(description=__doc__)
    parser.add_argument("--hud", default="target/release/ollama-hud")
    parser.add_argument("--model", default="qwen2.5:0.5b")
    parser.add_argument("--port", type=int, default=11434)
    parser.add_argument("--pairs", type=int, default=5)
    parser.add_argument("--no-background", action="store_true")
    parser.add_argument("--print-input", action="store_true", help="write prompts only, no model calls")
    args = parser.parse_args()
    data = prompts(not args.no_background)
    if args.print_input:
        print(json.dumps(data, indent=2))
        return
    if args.pairs < 1:
        parser.error("pairs must be positive")
    base = f"http://127.0.0.1:{args.port}"
    client = urllib.request.build_opener(urllib.request.ProxyHandler({}))

    def api(endpoint, **body):
        payload = json.dumps(body).encode() if body else None
        req = urllib.request.Request(base + "/api/" + endpoint, data=payload,
                                     headers={"Content-Type": "application/json"})
        with client.open(req, timeout=120) as response:
            result = json.load(response)
        if "error" in result:
            raise RuntimeError(result["error"])
        return result

    def reset():
        api("generate", model=args.model, stream=False, keep_alive=0)
        deadline = time.monotonic() + 20
        while any(m["name"] in (args.model, args.model + ":latest") for m in api("ps")["models"]):
            if time.monotonic() > deadline:
                raise RuntimeError("model did not unload")
            time.sleep(0.1)
        api("generate", model=args.model, stream=False, keep_alive="10m", options={"num_ctx": 2048})

    runs = []
    with tempfile.TemporaryDirectory() as directory:
        path = Path(directory) / "prompts.json"
        path.write_text(json.dumps(data), encoding="utf-8")
        for pair in range(args.pairs):
            answers = {}
            for order in (["input", "prefix"] if pair % 2 == 0 else ["prefix", "input"]):
                reset()
                start = time.monotonic()
                output = subprocess.check_output([
                    args.hud, "batch", "--ollama", base, "--model", args.model, "--input", str(path),
                    "--ctx", "2048", "--max-tokens", "16", "--seed", "42", "--order", order,
                ])
                wall = (time.monotonic() - start) * 1000
                report = json.loads(output)
                rows = report["results"]
                if [r["index"] for r in rows] != list(range(len(data))):
                    raise RuntimeError("results missing or out of order")
                answers[order] = [(r.get("thinking"), r["response"]) for r in rows]

                def total(key):
                    if all(r[key] is not None for r in rows):
                        return sum(r[key] for r in rows)
                    return None

                runs.append(dict(pair=pair+1, wall_ms=wall, **report["summary"],
                                 prefill_ms=total("prefill_ms"), decode_ms=total("decode_ms"),
                                 decoded=total("decoded"), cached=total("cached_tokens"),
                                 prompt_tokens=total("prompt_tokens"),
                                 ttft_ms=statistics.median(r["ttft_ms"] for r in rows)))
                print(order, round(wall), "ms", file=sys.stderr)
            matches = sum(a == b for a, b in zip(answers["input"], answers["prefix"]))
            for run in runs[-2:]:
                run["identical_answers_in_pair"] = matches
    print(json.dumps(dict(ollama=api("version")["version"], model=args.model,
                          shared_background=not args.no_background, runs=runs), indent=2))


if __name__ == "__main__":
    main()
