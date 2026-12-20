"""Opt-in isolation check using two private one-slot services with the same 0.5B model.

Both runners stay loaded. Requests are sent sequentially. The existing perf_spec.py
is optionally repeated between two verified snapshots. Only sandboxed benchmark
data and typed evidence are written. The script does not use a running daemon.
"""

import argparse
import http.client
import json
import subprocess
import sys
import time
from contextlib import ExitStack
from datetime import datetime, timezone
from pathlib import Path

from perf_hud_proxy import generate, get, listeners, private_engine, start_guard

MODEL = "qwen2.5:0.5b"


def snapshot(servers, digest):
    rows = []
    identities = []
    for direct, hud in servers:
        ps = get(direct, "/api/ps")["models"]
        if len(ps) != 1 or ps[0]["digest"] != digest:
            raise RuntimeError("Wrong or missing model on a private server")
        snap = get(hud, "/api/snapshot")
        history = get(hud, "/api/drafts")
        views = snap["runners"]
        identities.append({(r["pid"], r["port"]) for r in views})
        public = []
        for v in views:
            params = v.get("params") or {}
            public.append(
                {
                    "slot_ok": v["slotOk"],
                    "slot_count": v.get("slotCount", (v.get("props") or {}).get("total_slots")),
                    "declared_slots": (v.get("props") or {}).get("total_slots"),
                    "ctx": v.get("nCtx"),
                    "slot_speculative": v.get("slotSpeculative", params.get("speculative")),
                    "sample_speculative": params.get("speculative"),
                    "slot_types": params.get("speculative_types"),
                    "implementation": (v.get("load") or {}).get("speculative"),
                    "status": v.get("draftStatus"),
                    "recent_tasks": len(v.get("recentTasks", [])),
                }
            )
        rows.append(
            {
                "runners": public,
                "history_status": history["status"],
                "model_ctx": ps[0]["context_length"],
            }
        )
    overlap = len(identities[0] & identities[1])
    ok = overlap == 0
    for flag, row in enumerate(rows):
        ok &= (
            len(row["runners"]) == 1
            and row["history_status"] == "tracking"
            and row["model_ctx"] == 2048
        )
        for v in row["runners"]:
            ok &= v["slot_ok"] and v["slot_count"] == 1 and v["ctx"] == 2048
            ok &= (
                v["slot_speculative"] is v["sample_speculative"] is bool(flag)
                and v["status"] == "tracking"
            )
            ok &= v["implementation"] == ("ngram-simple" if flag else None)
    return {"off": rows[0], "on": rows[1], "shared_runners": overlap, "verified": ok}


def run(args):
    with ExitStack() as stack:
        services = []
        guards = []
        data = {"schema": "hud-dual-service-v1", "at": datetime.now(timezone.utc).isoformat()}
        for flag in (False, True):
            proc = stack.enter_context(private_engine(args, flag))
            direct, hud, health = listeners(proc)
            services.append((direct, hud))
            stop, danger = start_guard(proc, hud)
            stack.callback(stop.set)
            guards.append(danger)
            caps = get(hud, "/api/lab/capabilities", timeout=80)
            host = caps["hardware"]
            model = next(m for m in caps["models"] if m["name"] == MODEL)
            if not model["local"] or model["size_bytes"] > 600_000_000:
                raise RuntimeError("A local Qwen2.5 0.5B <600 MB is required")
            if (
                host["available_mib"] < 2900
                or (host.get("vram_mib") or 0) - (host.get("gpu_used_mib") or 0) < 2700
            ):
                raise RuntimeError("Requires RAM and measured GPU headroom for two private runners")
            if get(direct, "/api/ps")["models"]:
                raise RuntimeError("Expected an empty private instance")
            if flag and model["digest"] != data["model"]["digest"]:
                raise RuntimeError("Different model files")
            data.update(
                hud=health["version"],
                model=model,
                hardware=host,
                ollama=caps["ollama_version"],
                backend=caps["backend_version"],
            )
        if len({port for service in services for port in service}) != 4:
            raise RuntimeError("Expected four independent listeners")
        prompt = next(t["prompt"] for t in caps["tasks"] if t["id"] == "copy")
        options = {"num_ctx": 2048, "num_predict": 128, "temperature": 0, "seed": 42}
        body = {
            "model": MODEL,
            "prompt": prompt,
            "stream": True,
            "options": options,
            "keep_alive": "10m",
        }
        data["settings"] = options
        data["task"] = "copy"

        def issue(port, path):
            conn = http.client.HTTPConnection("127.0.0.1", port, timeout=240)
            try:
                result = generate(conn, path, body)
                result.pop("runner_port", None)
                return result
            finally:
                conn.close()

        data["priming"] = [issue(direct, "/api/generate") for direct, _ in services]
        # Let both dashboards see successive process and log updates.
        time.sleep(3)
        data["before"] = snapshot(services, model["digest"])
        print("Initial service evidence", data["before"], flush=True)
        data["proxy"] = [issue(hud, "/ollama/api/generate") for _, hud in services]
        if args.spec and data["before"]["verified"]:
            script = Path(__file__).resolve().with_name("perf_spec.py")
            data["legacy"] = json.loads(
                subprocess.check_output(
                    [
                        sys.executable,
                        str(script),
                        "--baseline",
                        str(services[0][0]),
                        "--spec",
                        str(services[1][0]),
                        "--model",
                        MODEL,
                        "--pairs",
                        "5",
                    ],
                    timeout=600,
                )
            )
        time.sleep(2)
        data["after"] = snapshot(services, model["digest"])
        data["checked"] = (
            data["before"]["verified"]
            and data["after"]["verified"]
            and data["proxy"][0]["output_hash"] == data["proxy"][1]["output_hash"]
            and data["proxy"][1].get("drafts", {}).get("status") == "measured"
            and (data["proxy"][1]["drafts"].get("generated") or 0) > 0
        )
        if any(guards):
            raise RuntimeError("A resource guard stopped the test")
        return data


def main():
    parser = argparse.ArgumentParser(description=__doc__)
    parser.add_argument("--hud", required=True, type=Path)
    parser.add_argument("--models", type=Path)
    parser.add_argument("--out", required=True, type=Path)
    parser.add_argument(
        "--spec", action="store_true", help="Repeat the original five-pair speculation script"
    )
    args = parser.parse_args()
    if args.out.exists():
        raise FileExistsError(args.out)
    result = run(args)
    with args.out.open("x", encoding="utf8") as stream:
        json.dump(result, stream, ensure_ascii=False, indent=2)
    print("Final service evidence", result["after"])
    if not result["checked"]:
        raise SystemExit(
            "Private engine isolation or response proof incomplete. Review the output."
        )


if __name__ == "__main__":
    main()
