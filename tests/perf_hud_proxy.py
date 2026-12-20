"""Measure the incremental HTTP proxy path, not global collector overhead.

Launches and stops only a new private HUD. Uses a local installed model and
synthetic fixture. Both arms share the same model, warm cache and collectors.
Every request is timed to its final streamed chunk, including NDJSON parsing.
--idle-test runs a separate residency experiment with the same resource guard.
"""

import argparse
import hashlib
import http.client
import json
import os
import queue
import re
import signal
import statistics
import subprocess
import tempfile
import threading
import time
from contextlib import contextmanager
from datetime import datetime, timezone
from pathlib import Path


def get(port, path, body=None, timeout=10):
    conn = http.client.HTTPConnection("127.0.0.1", port, timeout=timeout)
    try:
        conn.request(
            "GET" if body is None else "POST",
            path,
            None if body is None else json.dumps(body).encode(),
            {"Content-type": "application/json"},
        )
        res = conn.getresponse()
        if res.status >= 400:
            raise RuntimeError(f"{path} returned {res.status}")
        return json.load(res)
    finally:
        conn.close()


def generate(conn, path, request):
    body = json.dumps(request).encode()
    content = []
    first = None
    started = time.perf_counter()
    conn.request("POST", path, body, {"Content-Type": "application/json"})
    res = conn.getresponse()
    if res.status != 200:
        raise RuntimeError(f"Generation failed with HTTP {res.status}")
    last = None
    for line in res:
        data = json.loads(line)
        if data.get("error"):
            raise RuntimeError("Generation aborted")
        if data.get("response") or data.get("thinking"):
            if first is None:
                first = time.perf_counter() - started
            content.append(data.get("response", ""))
        if data.get("done"):
            last = data
            end = time.perf_counter() - started
    if not last or not first:
        raise RuntimeError("Missing terminal stream event or text")
    visible = "".join(content).encode()
    keys = (
        "eval_count",
        "eval_duration",
        "prompt_eval_count",
        "prompt_eval_cached_count",
        "prompt_eval_duration",
        "total_duration",
        "load_duration",
        "done_reason",
        "request_id",
        "runner_port",
        "drafts",
    )
    return dict(
        {k: last[k] for k in keys if k in last},
        wall_ms=end * 1000,
        ttft_ms=first * 1000,
        output_hash=hashlib.sha256(visible).hexdigest(),
    )


def idle_test(port, model, request, pairs, danger):
    """Check TTL via /api/ps, then measure the next request on a fresh connection.

    This comparison intentionally includes reloading and loss of the prompt
    cache, exactly as observed by an intermittent user. It is not a draft A/B.
    """
    result = []
    idle = 35
    short, long = 30, 90

    def resident():
        items = get(port, "/api/ps")["models"]
        if not items:
            return None
        if len(items) != 1 or items[0]["digest"] != model["digest"]:
            raise RuntimeError("Unexpected model in private runner")
        return {
            k: items[0].get(k)
            for k in ("digest", "expires_at", "size", "size_vram", "context_length")
        }

    def issue(body):
        conn = http.client.HTTPConnection("127.0.0.1", port, timeout=240)
        try:
            return generate(conn, "/api/generate", body)
        finally:
            conn.close()

    for i in range(pairs):
        record = {"pair": i + 1, "order": "AB" if i % 2 == 0 else "BA"}
        for ttl in (short, long) if i % 2 == 0 else (long, short):
            if danger:
                raise RuntimeError(danger[0])
            params = dict(request, keep_alive=f"{ttl}s")
            issued = issue(params)
            start = time.monotonic()
            after = resident()
            if not after or not after["expires_at"]:
                raise RuntimeError("No runner expiration evidence")
            expected = datetime.fromisoformat(after["expires_at"].replace("Z", "+00:00"))
            observed = (expected - datetime.now(timezone.utc)).total_seconds()
            while time.monotonic() - start < idle:
                if danger:
                    raise RuntimeError(danger[0])
                time.sleep(0.1)
            before = resident()
            gap = time.monotonic() - start
            measured = issue(params)
            record["short" if ttl == short else "long"] = {
                "requested_s": ttl,
                "observed_remaining_s": observed,
                "elapsed_idle_s": gap,
                "resident_at_start": after,
                "resident_after_idle": before,
                "priming": issued,
                "after_idle": measured,
                "verified": abs(observed - ttl) < 5 and bool(before) == (ttl > gap),
            }
            print(
                "pair",
                i + 1,
                "TTL",
                ttl,
                "resident",
                bool(before),
                "TTFT (ms)",
                round(measured["ttft_ms"], 2),
                flush=True,
            )
        a, b = record["short"]["after_idle"], record["long"]["after_idle"]
        record["same_text"] = a["output_hash"] == b["output_hash"]
        record["eligible"] = (
            record["same_text"]
            and a["eval_count"] == b["eval_count"]
            and all(record[key]["verified"] for key in ("short", "long"))
        )
        record["extra_wall_ms"] = a["wall_ms"] - b["wall_ms"]
        record["extra_ttft_ms"] = a["ttft_ms"] - b["ttft_ms"]
        result.append(record)
    ok = [r for r in result if r["eligible"]]
    summary = {"n": len(ok)}
    if ok:
        for key in ("extra_wall_ms", "extra_ttft_ms"):
            summary[key] = statistics.median(r[key] for r in ok)
    return {
        "schema": "hud-idle-residency-v1",
        "gap_s": idle,
        "results": result,
        "summary": summary,
    }


def listeners(proc):
    banners = queue.Queue()

    def read():
        for line in proc.stdout:
            port = re.search(r"http://127\.0\.0\.1:(\d+)", line)
            if port:
                banners.put(int(port.group(1)))

    threading.Thread(target=read, daemon=True).start()
    # A cold driver scan can take longer than a model request. Keep this
    # startup allowance outside the measured interval.
    direct = banners.get(timeout=180)
    hud = banners.get(timeout=180)
    if direct == hud or proc.poll() is not None:
        raise RuntimeError("Expected two independent listeners")
    health = get(hud, "/api/health")
    if health.get("engine") != "rust":
        raise RuntimeError("Unexpected server")
    return direct, hud, health


def start_guard(proc, hud):
    stop = threading.Event()
    danger = []

    def monitor():
        low = 0
        while not stop.wait(0.5):
            try:
                snap = get(hud, "/api/snapshot", timeout=3)
                mem = (snap.get("win") or {}).get("mem") or {}
                free = mem.get("avail")
                low = low + 1 if free is not None and free < 1024 * 1024 * 1024 else 0
                hot = any((g.get("temp") or 0) >= 85 for g in snap.get("gpus", []))
                if low >= 2 or hot or (free is not None and free < 640 * 1024**2):
                    danger.append("memory/temperature safety stop")
                    proc.terminate()
                    return
            except (OSError, http.client.HTTPException, ValueError):
                if proc.poll() is not None:
                    return

    threading.Thread(target=monitor, daemon=True).start()
    return stop, danger


def run(args, proc):
    direct, hud, health = listeners(proc)
    caps = get(hud, "/api/lab/capabilities", timeout=80)
    host = caps["hardware"]
    model = next(m for m in caps["models"] if m["name"] == args.model)
    if not model["local"]:
        raise ValueError("Local weight required")
    available = host["available_mib"] + max(
        0, (host.get("vram_mib") or 0) - (host.get("gpu_used_mib") or 0) - 512
    )
    if host["available_mib"] < 1800 or available < model["size_bytes"] / 2**20 + 2536:
        raise RuntimeError("Not enough free memory for a conservative probe")
    prompt = next(t["prompt"] for t in caps["tasks"] if t["id"] == "copy")
    req = {
        "stream": True,
        "model": args.model,
        "prompt": prompt,
        "keep_alive": "10m",
        "options": {"temperature": 0, "seed": 42, "num_predict": 96, "num_ctx": 2048},
    }
    if model["thinking"]:
        req["think"] = False
    connections = {
        k: http.client.HTTPConnection("127.0.0.1", p, timeout=240)
        for k, p in (("direct", direct), ("proxy", hud))
    }
    paths = {"direct": "/api/generate", "proxy": "/ollama/api/generate"}
    stop, danger = start_guard(proc, hud)
    try:
        machine = {
            "at": datetime.now(timezone.utc).isoformat(),
            "hardware": host,
            "ollama": caps["ollama_version"],
            "backend": caps["backend_version"],
            "hud": health["version"],
            "model": model,
            "settings": req,
        }
        if args.idle_test:
            req.pop("keep_alive")
            return dict(machine, **idle_test(direct, model, req, args.pairs, danger))
        for arm in ("direct", "proxy", "proxy", "direct"):
            generate(connections[arm], paths[arm], req)
        original = get(direct, "/api/ps")["models"]
        if len(original) != 1 or original[0]["digest"] != model["digest"]:
            raise RuntimeError("Wrong runner model")
        records = []
        for i in range(args.pairs):
            data = {"pair": i + 1, "order": "AB" if i % 2 == 0 else "BA"}
            for arm in ("direct", "proxy") if i % 2 == 0 else ("proxy", "direct"):
                data[arm] = generate(connections[arm], paths[arm], req)
            a, b = data["direct"], data["proxy"]
            data["same_text"] = a["output_hash"] == b["output_hash"]
            data["eligible"] = data["same_text"] and all(
                a.get(k) is not None and a.get(k) == b.get(k)
                for k in ("eval_count", "prompt_eval_count", "prompt_eval_cached_count")
            )
            data["overhead_ms"] = b["wall_ms"] - a["wall_ms"]
            data["overhead_pct"] = 100 * data["overhead_ms"] / a["wall_ms"]
            data["ttft_delta_ms"] = b["ttft_ms"] - a["ttft_ms"]
            if all(r.get("total_duration") is not None for r in (a, b)):
                data["backend_delta_ms"] = (b["total_duration"] - a["total_duration"]) / 1e6
                data["residual_delta_ms"] = data["overhead_ms"] - data["backend_delta_ms"]
            records.append(data)
        valid = [r for r in records if r["eligible"]]
        if not valid:
            raise RuntimeError("No equal-output/equal-cache pairs")
        med = lambda k: statistics.median(r[k] for r in valid)
        stats = {
            "n": len(valid),
            "overhead_ms": med("overhead_ms"),
            "overhead_pct": med("overhead_pct"),
            "range_ms": [
                min(r["overhead_ms"] for r in valid),
                max(r["overhead_ms"] for r in valid),
            ],
            "attributed": sum(
                r["proxy"].get("drafts", {}).get("status") == "measured" for r in valid
            ),
        }
        for key in ("ttft_delta_ms", "backend_delta_ms", "residual_delta_ms"):
            if all(key in r for r in valid):
                stats[key] = med(key)
        # Exercise actual recording and task endpoints only after timing is over.
        get(hud, "/api/record/start", {})
        sample = generate(connections["proxy"], paths["proxy"], req)
        evidence = sample.get("drafts", {})
        if evidence.get("status") != "measured":
            raise RuntimeError(
                "The proxy could not attribute this controlled request: "
                + str(evidence.get("reason"))
            )
        end = int(time.time() * 1000)
        flight = {
            "start": end - round(sample["wall_ms"]),
            "end": end,
            "requestId": sample["request_id"],
            "model": args.model,
            "drafts": evidence,
            "decoded": sample["eval_count"],
            "port": sample["runner_port"] if "runner_port" in sample else evidence.get("port"),
            "ttft": sample["ttft_ms"] / 1000,
            "wallMs": sample["wall_ms"],
            "doneReason": sample["done_reason"],
        }
        get(hud, "/api/flights", flight)
        time.sleep(1.25)
        get(hud, "/api/record/stop", {})
        history = get(hud, "/api/drafts")
        rec = get(hud, "/api/record/export")
        if not any(
            f.get("requestId") == flight["requestId"] and f.get("drafts") == evidence
            for f in rec["flights"]
        ):
            raise RuntimeError("Measured flight did not survive record export")
        if prompt in json.dumps(rec, ensure_ascii=False):
            raise RuntimeError("Unexpected prompt exposure")
        check = {
            "recorded_frames": len(rec["frames"]),
            "measured_flight": True,
            "task_count": len(history["tasks"]),
            "drafts": evidence,
        }
        if danger:
            raise RuntimeError(danger[0])
        return {
            **machine,
            "schema": "hud-path-overhead-v1",
            "results": records,
            "summary": stats,
            "record_check": check,
        }
    finally:
        stop.set()
        for conn in connections.values():
            conn.close()


@contextmanager
def private_directory():
    folder = tempfile.TemporaryDirectory(prefix="hud-probe-")
    try:
        yield folder.name
    finally:
        # Closing the Windows job schedules the descendants' teardown. A
        # process can hold a short-lived lock on its working directory.
        for attempt in range(41):
            try:
                folder.cleanup()
                break
            except PermissionError:
                if os.name != "nt" or attempt == 40:
                    raise
                time.sleep(0.05)


@contextmanager
def private_engine(args, speculative):
    with private_directory() as tmp:
        cmd = [
            str(args.hud.resolve()),
            "launch",
            "--parallel",
            "1",
            *(["--speculative"] if speculative else []),
            "--lab-dir",
            tmp,
        ]
        if args.models:
            cmd += ["--models", str(args.models.resolve())]
        p = subprocess.Popen(
            cmd,
            env={**os.environ, "TEMP": tmp, "TMP": tmp, "TMPDIR": tmp},
            stdin=subprocess.DEVNULL,
            stdout=subprocess.PIPE,
            stderr=subprocess.DEVNULL,
            cwd=tmp,
            text=True,
            encoding="utf-8",
            errors="replace",
            creationflags=subprocess.CREATE_NO_WINDOW if os.name == "nt" else 0,
        )
        try:
            yield p
        finally:
            if p.poll() is None:
                if os.name == "nt":
                    p.terminate()
                else:
                    p.send_signal(signal.SIGINT)
                try:
                    p.wait(10)
                except subprocess.TimeoutExpired:
                    p.kill()
                    p.wait(5)


def main():
    parser = argparse.ArgumentParser(description=__doc__)
    parser.add_argument("--hud", type=Path, required=True)
    parser.add_argument("--models", type=Path)
    parser.add_argument("--model", default="qwen3:0.6b")
    parser.add_argument("--pairs", type=int, default=12, choices=range(2, 51))
    parser.add_argument(
        "--idle-test",
        action="store_true",
        help="Compare 30s and 90s TTL with a 35s idle gap (70s+ per pair)",
    )
    parser.add_argument("--out", type=Path, required=True)
    args = parser.parse_args()
    if args.out.exists():
        raise FileExistsError(args.out)
    with private_engine(args, True) as p:
        result = run(args, p)
        with args.out.open("x", encoding="utf-8") as f:
            json.dump(result, f, ensure_ascii=False, indent=2)
        print(result["summary"])


if __name__ == "__main__":
    main()
