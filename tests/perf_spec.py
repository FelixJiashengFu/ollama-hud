"""Compare single requests on two idle local Ollama servers, with and without N-gram drafts."""
import argparse
import json
import statistics
import time
import urllib.request


def request(port, model, prompt):
    body = dict(model=model, prompt=prompt, stream=True,
                options=dict(num_ctx=2048, num_predict=128, seed=42, temperature=0))
    req = urllib.request.Request(f"http://127.0.0.1:{port}/api/generate",
                                 data=json.dumps(body).encode(), headers={"Content-Type":"application/json"})
    client = urllib.request.build_opener(urllib.request.ProxyHandler({}))
    start = time.perf_counter()
    text = []
    first = None
    last = {}
    with client.open(req, timeout=120) as response:
        for line in response:
            last = json.loads(line)
            if "error" in last:
                raise RuntimeError(last["error"])
            for key in ("thinking", "response"):
                if last.get(key):
                    if first is None:
                        first = time.perf_counter() - start
                    text.append(last[key])
    if not last.get("done") or first is None or not last.get("eval_count"):
        raise RuntimeError("Incomplete generation or missing token count")
    elapsed = time.perf_counter() - start
    return dict(wall_ms=elapsed*1000, ttft_ms=first*1000, decoded=last["eval_count"],
                decode_tps=last["eval_count"]*1e9/last["eval_duration"],
                cached=last.get("prompt_eval_cached_count")), "".join(text)


def main():
    parser = argparse.ArgumentParser(description=__doc__)
    parser.add_argument("--baseline", type=int, required=True)
    parser.add_argument("--spec", type=int, required=True)
    parser.add_argument("--pairs", type=int, default=5)
    parser.add_argument("--model", default="qwen2.5:0.5b")
    args = parser.parse_args()
    if args.baseline == args.spec or args.pairs < 1:
        parser.error("provide two different ports and at least one pair")
    ports = dict(baseline=args.baseline, ngram=args.spec)
    lines = "\n".join(f"Row {i}: current value = {i*3}, verification complete. Store the value for comparison."
                      for i in range(1,13))
    jobs = dict(copy="Repeat the following text exactly, without any comments or edits:\n\n" + lines,
                edit="Rewrite the record below. Change ONLY the first occurrence of '3' to '5'. Return the full record.\n\n" + lines,
                free="Explain how planets form around a star, in 300 words.")
    report = {}
    for name, prompt in jobs.items():
        for port in ports.values():
            request(port, args.model, prompt)
        rows = []
        for pair in range(args.pairs):
            responses = {}
            row = {"pair": pair + 1}
            for arm in list(ports)[::(-1 if pair % 2 else 1)]:
                row[arm], responses[arm] = request(ports[arm], args.model, prompt)
            row["same_text"] = responses["baseline"] == responses["ngram"]
            rows.append(row)
        summary = {arm: {k: statistics.median(r[arm][k] for r in rows)
                         for k in ("wall_ms", "decode_tps", "ttft_ms","decoded")} for arm in ports}
        report[name] = dict(medians=summary, runs=rows)
    print(json.dumps(dict(model=args.model, workloads=report), indent=2))


if __name__ == "__main__":
    main()
