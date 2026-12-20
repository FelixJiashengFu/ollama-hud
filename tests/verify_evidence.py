"""Validate the published Windows Lab archive without Ollama or third-party libraries.

Run from this checkout with Python 3.10+. Validates the internal manifest,
checks the embedded replay study byte for byte, redoes the arithmetic, and
recreates the summary tables. An internal manifest detects file inconsistencies.
It does not authenticate the machine or validate generated prose.
"""

import argparse
import csv
import hashlib
import io
import json
import re
import statistics
import subprocess
import sys
import tempfile
import zipfile
from pathlib import Path

from audit_lab import audit, check, same

ROOT = Path(__file__).resolve().parents[1]
PUBLIC = ROOT / "docs" / "benchmarks"
SAFE_NAME = re.compile(r"(?:[a-zA-Z0-9_-]+/)?[a-zA-Z0-9_-]+\.(?:csv|json|md|sha256)")
LOCAL_INFO = re.compile(
    rb"(?:\b[A-Za-z]:\\+|/(?:Users|home)/|\.cockpit-key|Bearer\s+[A-Za-z0-9._-]{12,}|"
    rb"(?:api[_-]?key|authorization|access[_-]?token|password)[\"']?\s*[:=]\s*[\"']?\S{8,})",
    re.IGNORECASE,
)


def check_proxy(data):
    values = []
    for row in data["results"]:
        a, b = row["direct"], row["proxy"]
        diff = b["wall_ms"] - a["wall_ms"]
        same(row["overhead_ms"], diff, "proxy wall delta")
        same(row["overhead_pct"], 100 * diff / a["wall_ms"], "proxy %")
        if "residual_delta_ms" in row:
            server = (b["total_duration"] - a["total_duration"]) / 1e6
            same(row["residual_delta_ms"], diff - server, "proxy residual")
        matched = all(
            k in a and a[k] is not None and a[k] == b.get(k)
            for k in (
                "output_hash",
                "eval_count",
                "prompt_eval_count",
                "prompt_eval_cached_count",
            )
        )
        check(matched == row["eligible"], "proxy pairing")
        if matched:
            values.append(row)
    summary = data["summary"]
    check(summary["n"] == len(values) > 0, "no comparable proxy requests")
    for key in ("overhead_ms", "overhead_pct", "residual_delta_ms"):
        if key in summary:
            same(summary[key], statistics.median(p[key] for p in values), key)
    attributed = sum(v["proxy"].get("drafts", {}).get("status") == "measured" for v in values)
    check(attributed == summary["attributed"], "attribution count")
    check(data["record_check"]["measured_flight"], "recording check")


def check_idle(data):
    valid = []
    for row in data["results"]:
        a, b = row["short"], row["long"]
        for q in (a, b):
            observed = bool(q["resident_after_idle"]) == (q["requested_s"] > q["elapsed_idle_s"])
            check(
                q["verified"]
                == (observed and abs(q["observed_remaining_s"] - q["requested_s"]) < 5),
                "keep-alive residency",
            )
        x = a["after_idle"]
        y = b["after_idle"]
        eligible = (
            x["output_hash"] == y["output_hash"]
            and x["eval_count"] == y["eval_count"]
            and a["verified"]
            and b["verified"]
        )
        check(row["eligible"] == eligible, "idle comparison eligibility")
        if eligible:
            for key in ("wall_ms", "ttft_ms"):
                same(row["extra_" + key], x[key] - y[key], "idle " + key)
            valid.append(row)
    check(len(valid) == data["summary"]["n"], "idle count")
    if valid:
        for key in ("extra_wall_ms", "extra_ttft_ms"):
            same(data["summary"][key], statistics.median(r[key] for r in valid), key)


def check_observer(data):
    """Independently reconstruct control eligibility and observation cost."""
    rows = {r["id"]: r for r in data["records"]}
    pairs = data["pairs"]
    check(len(rows) == len(data["records"]) == 2 * len(pairs), "observer row count")
    used = set()
    for p in pairs:
        a, b = rows[p["control_id"]], rows[p["monitored_id"]]
        check(
            a["observer_enabled"] is False and b["observer_enabled"] is True,
            "monitor condition",
        )
        check(
            a["round"] == b["round"] == p["round"] and p["workload"] == a["workload"],
            "observer task",
        )
        check(p["order"] == ("AB" if p["round"] % 2 else "BA"), "observer order")
        check(
            (a["started_ms"] < b["started_ms"]) == (p["order"] == "AB"),
            "observed start order",
        )
        used.update([a["id"], b["id"]])
        same_input = all(
            a.get(k) is not None and a[k] == b.get(k)
            for k in (
                "workload",
                "digest",
                "prompt_hash",
                "params",
                "load_id",
                "decoded",
                "cached_tokens",
                "prompt_tokens",
                "output_hash",
            )
        )
        monitor = b["observer"]
        recorded = (
            monitor["tracking"] == "tracking"
            and monitor["observed_runner"]
            and all(monitor[k] > 0 for k in ("frames", "broadcasts", "recent_tasks"))
        )
        check(
            p["matched"] == same_input and p["observed"] == recorded,
            "observer identity",
        )
        check(
            p["eligible"]
            == (
                same_input
                and recorded
                and all(r["verified"] and r["status"] == "ok" for r in (a, b))
            ),
            "observer verification",
        )
        same(p["extra_ms"], b["wall_ms"] - a["wall_ms"], "observer time")
        same(p["extra_pct"], 100 * p["extra_ms"] / a["wall_ms"], "observer relative time")
        same(p["extra_ttft_ms"], b["ttft_ms"] - a["ttft_ms"], "observer first text")
    check(set(rows) == used, "observer rows reused")
    for i in range(1, data["config"]["repeats"] + 1):
        for enabled in (False, True):
            block = sorted(
                (r for r in rows.values() if r["round"] == i and r["observer_enabled"] == enabled),
                key=lambda r: r["started_ms"],
            )
            check(
                [r["workload"] for r in block] == data["config"]["workloads"],
                "task order differs from configured block",
            )
    for task in data["config"]["workloads"]:
        valid = [p for p in pairs if p["workload"] == task and p["eligible"]]
        for k in ("extra_ms", "extra_ttft_ms", "extra_pct"):
            stats = data["summary"][task][k]
            check(stats["n"] == len(valid), "observer sample count")
            same(
                stats["median"],
                statistics.median(p[k] for p in valid) if valid else None,
                "observer median",
            )


def check_recording(record):
    real = (ROOT / "demo" / "draft-flights.json").read_bytes()
    check(not LOCAL_INFO.search(real), "review alternate recording paths")
    replay = json.loads(real)
    check(record["frames"] == len(replay["frames"]) == 71, "recorded frames")

    def counts(data):
        return {
            r["requestId"]: {k: v for k, v in r["drafts"].items() if v is not None}
            for r in data["flights"]
        }

    check(
        counts(record) == counts(replay) and len(counts(record)) == 4,
        "recording differs from browser",
    )
    for f in replay["frames"]:
        check(not f["log"]["path"] and not f["ollama"], "endpoints in recording")
        check(
            all(not r["cmd"] and not r["modelBlob"] for r in f["runners"]),
            "runner details in recording",
        )
        check(
            all(not p.get("cmd") for p in (f.get("win") or {}).get("procs", [])),
            "commands in recording",
        )


def check_line_endings(name, data):
    """Check full hashes. Leave the original edit-script attribution intact."""
    expected = {t["id"]: t["expected"] for t in data["tasks"] if "expected" in t}
    for row in data["records"]:
        work = row["workload"]
        if work not in expected or row["status"] != "ok":
            continue
        original = expected[work]
        if not isinstance(original, str) or "\n" not in original:
            continue
        if name in ("plain-256", "plain-direct", "plain-direct-12"):
            q = row["quality"]
            check(
                hashlib.sha256(original.encode()).hexdigest() == row["output_hash"],
                "20-line answer",
            )
            n = row["edit_pct"] // 5
            check(
                q["rows_aligned"] and q["correct_target_rows"] == q["requested_rows"] == n,
                "controlled edit rows",
            )
            check(
                q["passed"] and q["other_rows_changed"] == 0 and row["decoded"] == 140,
                "complete edits",
            )
            continue
        if name == "edit-direct":
            if row["arm"] == "on":
                d = row["drafts"]
                check(
                    d["accepted"] == 0 and d["generated"] > 0 and d["rejected"] == d["generated"],
                    "measured rejection",
                )
                check(len(d["steps"]) == d["verification_steps"], "native step count")
                for src in (
                    "response",
                    "task_log",
                    "metrics_delta",
                    "statistics_delta",
                ):
                    evidence = row["draft_evidence"][src]
                    check(
                        evidence["proposed"] == d["generated"] and evidence["accepted"] == 0,
                        "native source " + src,
                    )
            check(
                hashlib.sha256(original.replace("\n", "  \n").encode()).hexdigest()
                == row["output_hash"],
                "native LF hash",
            )
            continue
        if name in ("code-format", "code-8b-recheck"):
            definition = work == "strict_code"
            content = original if definition else original.split("\n")[1].strip()
            check(
                hashlib.sha256(content.encode()).hexdigest() == row["output_hash"],
                "function response",
            )
            q = row["quality"]
            check(
                q["missing_definition"] == (not definition) and q["passed"] == definition,
                "function validation",
            )
            check(
                q["tests_run"] == (8 if definition else 0)
                and q["tests_passed"] == (8 if definition else None),
                "fixed code cases",
            )
            continue
        if name == "line-check":
            plain = work == "plain_5"
            text = original if plain else original.replace("\n", "  \n")
            check(
                hashlib.sha256(text.encode()).hexdigest() == row["output_hash"],
                "controlled row response",
            )
            q = row["quality"]
            check(
                q["target_correct"] and q["correct_target_rows"] == q["requested_rows"] == 1,
                "controlled value",
            )
            check(
                q["passed"] == plain and q["other_rows_changed"] == (0 if plain else 18),
                "controlled other rows",
            )
            check(q["unexpected_edits"] == (0 if plain else 38), "trailing spaces")
            continue
        if name in ("cache-cold", "cache-warm"):
            check(work == "mutate_5", "cache fixture changed")
        elif name == "format-8b" and work in ("strict_copy", "strict_edit"):
            check(
                hashlib.sha256(original.encode()).hexdigest() == row["output_hash"],
                "plain-text hash",
            )
            check(row["quality"]["passed"] is True, "plain-text verdict")
            continue
        elif name not in ("cap-256", "cap-512", "format-8b") or work not in (
            "copy",
            "edit",
        ):
            continue
        padded = original.replace("\n", "  \n")
        check(
            hashlib.sha256(padded.encode()).hexdigest() == row["output_hash"],
            "line endings in " + name,
        )
        check(row["quality"]["passed"] is False, "strict validation in " + name)
        check(
            row["quality"]["edit_distance"] == len(padded) - len(original),
            "distance in " + name,
        )


def check_edit_transition(name, study):
    edge = study["summary"].get("edit_transition")
    if name != "plain-direct":
        check(edge is None, "unsubstantiated edit transition in " + name)
        return
    check(
        edge is not None and edge["edit_pct"] == [60, 80],
        "native empirical edit bracket",
    )
    check(
        edge["pairs_per_endpoint"] == 6
        and edge["input_tokens"] == 220
        and edge["output_tokens"] == 140,
        "endpoint workload",
    )
    check(len(edge["observations"]) == 2, "expected two measured endpoints")
    for pct, point in zip([60, 80], edge["observations"]):
        task = f"plain_{pct}"
        links = [p for p in study["summary"]["pairs"] if p["workload"] == task]
        rows = [r for r in study["records"] if r["workload"] == task]
        check(
            len(rows) == 12 and len(links) == 6 and point["workload"] == task,
            "native endpoint sample",
        )
        check(
            all(r["prompt_tokens"] == 220 and r["quality"]["passed"] for r in rows),
            "endpoint checks",
        )
        ratios = [p["speedup"] for p in links]
        check(min(ratios) > 1 if pct == 60 else max(ratios) < 1, "endpoint direction")
        same(point["speedup"], statistics.median(ratios), "endpoint median")
        same(point["ci95"][0], min(ratios), "endpoint low")
        same(point["ci95"][1], max(ratios), "endpoint high")
        same(
            point["acceptance_pct"],
            100 * sum(p["accepted"] for p in links) / sum(p["proposed"] for p in links),
            "endpoint acceptance",
        )


def check_dual(archive):
    """Check same-model isolation, slot evidence and original endpoint medians."""
    first = json.loads(archive.read("supplement/dual-before.json"))
    last = json.loads(archive.read("supplement/dual-after.json"))
    check(not first["checked"] and last["checked"], "expected pre-fix and post-fix states")
    check(first["model"]["digest"] == last["model"]["digest"], "changed two-service model")
    for phase in ("before", "after"):
        check(
            first[phase]["shared_runners"] == 2 and not first[phase]["verified"],
            "expected pre-fix overlap",
        )
        check(
            last[phase]["shared_runners"] == 0 and last[phase]["verified"],
            "remaining cross-host overlap",
        )
        for i, arm in enumerate(("off", "on")):
            old = first[phase][arm]
            check(
                old["history_status"] == "ambiguous" and len(old["runners"]) == 2,
                "original attribution",
            )
            live = last[phase][arm]
            check(
                live["history_status"] == "tracking" and len(live["runners"]) == 1, "wrong service"
            )
            runner = live["runners"][0]
            check(
                runner["slot_ok"] and runner["slot_count"] == runner["declared_slots"] == 1,
                "unconfirmed slot count",
            )
            check(runner["ctx"] == live["model_ctx"] == 2048, "wrong observed context")
            check(
                runner["slot_speculative"] is runner["sample_speculative"] is bool(i),
                "wrong observed mode",
            )
            check(runner["implementation"] == ("ngram-simple" if i else None), "load proof")
    for row in first["proxy"]:
        check(row["drafts"]["status"] == "ambiguous", "expected missing pre-fix ownership")
    off, on = last["proxy"]
    check(
        off["output_hash"] == on["output_hash"] and off["eval_count"] == on["eval_count"],
        "dual copy mismatch",
    )
    check(on["drafts"]["accepted"] == on["drafts"]["generated"] == 113, "dual count")
    check(off["drafts"]["status"] == "unavailable", "missing OFF report")
    reports = [last["legacy"], json.loads(archive.read("supplement/legacy-spec.json"))["report"]]
    for report in reports:
        check(report["model"] == last["model"]["name"], "legacy model")
        check(set(report["workloads"]) == {"copy", "edit", "free"}, "legacy task set")
        for task in report["workloads"].values():
            check([r["pair"] for r in task["runs"]] == list(range(1, 6)), "legacy repetitions")
            for arm, values in task["medians"].items():
                for field, value in values.items():
                    same(
                        value,
                        statistics.median(r[arm][field] for r in task["runs"]),
                        "legacy median",
                    )


def check_counter_repeats(archive):
    """Recheck the Ornith source conflict without choosing an acceptance value."""
    observations = {}
    for name, trace, rounds in (
        ("ornith-evidence", True, 1),
        ("ornith-no-trace", False, 2),
    ):
        data = json.loads(archive.read(f"studies/{name}.json"))
        check(data["config"]["trace"] is trace, "unexpected tracing setting")
        tasks = data["config"]["workloads"]
        check(len(tasks) == 6 and len(data["records"]) == 12 * rounds, "counter controls")
        for task in tasks:
            rows = [r for r in data["records"] if r["arm"] == "on" and r["workload"] == task]
            check(len(rows) == rounds, "counter check coverage")
            for row in rows:
                check(
                    row["status"] == "ok" and row["verified"],
                    "unverified counter request",
                )
                proof = row["draft_evidence"]
                signature = tuple(
                    row[k] for k in ("digest", "prompt_hash", "output_hash", "decoded")
                )
                for source in ("task_log", "metrics_delta", "statistics_delta"):
                    value = proof[source]
                    signature += (value["status"], value["accepted"], value["proposed"])
                observations.setdefault(task, []).append(signature)
                final = row["drafts"]
                if task == "free":
                    check(
                        final["generated"] == 0 and final["acceptance"] is None,
                        "no proposals",
                    )
                elif task == "copy":
                    check(
                        final["accepted"] == final["generated"] == 114,
                        "unanimous copy report",
                    )
                else:
                    check(
                        final["status"] == "ambiguous"
                        and final["reason"] == "counter_disagreement",
                        "counter conflict lost",
                    )
                    a, b = proof["metrics_delta"], proof["statistics_delta"]
                    check(
                        a["accepted"] == proof["task_log"]["accepted"] < b["accepted"]
                        and a["proposed"] == b["proposed"] == proof["task_log"]["proposed"],
                        "missing conflict in independent counts",
                    )
    for task, rows in observations.items():
        check(
            len(rows) == 3 and len(set(rows)) == 1,
            f"tracing comparison differs on {task}",
        )


def check_regression(archive):
    """Audit the two published single-axis, six-repeat comparisons directly."""
    for left, right in [("on", "off"), ("off", "on")]:
        name = f"supplement/regression-{left}-to-regression-{right}"
        report = json.loads(archive.read(name + ".json"))
        check(
            report["schema"] == "ollama-hud-regression-v1",
            "unexpected comparison schema",
        )
        check(
            report["comparable"]
            and not report["descriptive_only"]
            and report["changes"] == ["speculative"],
            "regression axis",
        )
        baseline, candidate = [
            json.loads(archive.read(f"studies/regression-{side}.json")) for side in (left, right)
        ]
        check(
            baseline["id"] == report["baseline_source_id"]
            and candidate["id"] == report["candidate_source_id"],
            "comparison provenance",
        )
        check(
            baseline["hardware"]["fingerprint"] == candidate["hardware"]["fingerprint"],
            "comparison machine",
        )
        check(report["threshold_pct"] == 10, "expected screening threshold")
        csv_rows = list(
            csv.DictReader(io.StringIO(archive.read(name + ".csv").decode("utf-8-sig")))
        )
        metrics = report["metrics"]
        names = (
            "decode_tps",
            "ttft_ms",
            "wall_ms",
            "peak_memory_mib",
            "energy_j",
            "acceptance_pct",
            "consistent_pct",
            "error_pct",
        )
        keys = {(task, m) for task in ("correction", "json", "markdown") for m in names}
        check(len(csv_rows) == len(metrics) == len(keys) == 24, "regression rows")
        for i, m in enumerate(metrics):
            tag = m["metric"]
            check(
                (m["workload"], tag) in keys,
                "unexpected or duplicate regression metric",
            )
            keys.remove((m["workload"], tag))
            check((m["baseline_arm"], m["arm"]) == (left, right), "reversed arms")
            cells = csv_rows[i]
            for k in ("baseline_source_id", "candidate_source_id"):
                check(cells[k] == report[k], "comparison CSV identity")
            for k in ("workload", "metric", "baseline_arm", "arm", "unit", "status"):
                check(cells[k] == m[k], "comparison CSV " + k)
            for k in ("baseline", "candidate", "change_pct"):
                same(float(cells[k]) if cells[k] else None, m[k], "comparison CSV " + k)
            observed = []
            for field, data, arm in (
                ("baseline", baseline, left),
                ("candidate", candidate, right),
            ):
                rows = [r for r in data["records"] if r["workload"] == m["workload"]]
                check(
                    len(rows) == 6
                    and all(
                        r["verified"] and r["status"] == "ok" and r["arm"] == arm for r in rows
                    ),
                    "regression sample basis",
                )
                if tag == "acceptance_pct":
                    values = [
                        100 * r["drafts"]["accepted"] / r["drafts"]["generated"]
                        for r in rows
                        if r["drafts"].get("generated")
                    ]
                elif tag == "error_pct":
                    values = [0] * len(rows)
                elif tag == "consistent_pct":
                    check(
                        len({r["output_hash"] for r in rows}) == 1,
                        "published repeatability",
                    )
                    values = [100] * (len(rows) // 2)
                else:
                    values = [r[tag] for r in rows]
                check(len(values) == m["n_" + field], "regression count")
                center = statistics.median(values) if values else None
                same(m[field], center, "regression center")
                observed.append(values)
            a, b = observed
            if tag == "acceptance_pct":
                check(
                    m["status"] == "unavailable" and m["change_pct"] is None,
                    "no OFF acceptance baseline",
                )
            elif tag in ("consistent_pct", "error_pct"):
                check(
                    m["status"] == "inconclusive" and m["change_pct"] == 0,
                    "small rate sample",
                )
            else:
                check(m["unit"] == "%", "expected relative difference")
                expected = 100 * (statistics.median(b) / statistics.median(a) - 1)
                same(m["change_pct"], expected, "regression relative change")
                lo, hi = 100 * (min(b) / max(a) - 1), 100 * (max(b) / min(a) - 1)
                same(m["change_bounds"][0], lo, "directional lower bound")
                same(m["change_bounds"][1], hi, "directional upper bound")
                outcome = "stable" if lo >= -10 and hi <= 10 else "inconclusive"
                if lo > 10 or hi < -10:
                    outcome = "regression" if (lo > 10) == (tag != "decode_tps") else "improvement"
                check(outcome == m["status"], "regression verdict")


def verify(archive, extracted=None):
    entries = archive.infolist()
    names = {f.filename for f in entries}
    check(len(names) == len(entries) <= 512, "duplicate or excess ZIP members")
    check(sum(f.file_size for f in entries) <= 256 * 1024**2, "oversized archive")
    for f in entries:
        check(
            SAFE_NAME.fullmatch(f.filename) and f.file_size <= 40 * 1024**2,
            "unexpected filename or size",
        )
    manifest = archive.read("manifest.sha256").decode("ascii").splitlines()
    check(len(manifest) == len(names) - 1, "incorrect manifest length")
    seen = set()
    for line in manifest:
        digest, filename = line.split("  ", 1)
        check(
            filename not in seen and filename != "manifest.sha256",
            "duplicate manifest entry",
        )
        seen.add(filename)
        raw = archive.read(filename)
        check(hashlib.sha256(raw).hexdigest() == digest, f"{filename} checksum")
        if extracted is not None:
            check(
                (extracted / filename).read_bytes() == raw,
                f"unpacked file differs in {filename}",
            )
        check(not LOCAL_INFO.search(raw), f"review potential local data in {filename}")
        if filename.startswith("supplement/") and filename.endswith(".json"):
            sample = json.loads(raw)
            if sample.get("schema") == "hud-path-overhead-v1":
                check_proxy(sample)
            if sample.get("schema") == "hud-idle-residency-v1":
                check_idle(sample)
            if sample.get("schema") == "hud-observer-overhead-v1":
                check_observer(sample)
            if sample.get("schema") == "hud-live-browser-v1":
                check_recording(sample)
    check(seen == names - {"manifest.sha256"}, "manifest coverage")
    if extracted is not None:
        check(
            (extracted / "manifest.sha256").read_bytes() == archive.read("manifest.sha256"),
            "unpacked manifest",
        )
    if "supplement/regression-off-to-regression-on.json" in names:
        check_regression(archive)
    if "supplement/dual-after.json" in names:
        check_dual(archive)
    if "studies/ornith-no-trace.json" in names:
        check_counter_repeats(archive)
    for tag in ("ab", "input", "format", "edits", "rejected"):
        name = {"edits": "plain-256", "rejected": "edit-direct"}.get(tag, tag + "-8b")
        for ext in ("json", "csv"):
            fixture = PUBLIC / f"rtx2080-{tag}.{ext}"
            # A standalone data directory contains the original studies, but
            # not the repository's additional copies for the static web site.
            if extracted is not None and not PUBLIC.exists():
                fixture = extracted / "studies" / f"{name}.{ext}"
            check(
                archive.read(f"studies/{name}.{ext}") == fixture.read_bytes(),
                f"the {tag} replay fixture differs from its bundled version",
            )
    meta = json.loads(archive.read("provenance.json"))
    table = list(
        csv.DictReader(io.StringIO(archive.read("tables/studies.csv").decode("utf-8-sig")))
    )
    ids = [r["study"] for r in table]
    check(
        set(ids) == {p[8:-5] for p in names if p.startswith("studies/") and p.endswith(".json")},
        "study table coverage",
    )
    check(set(ids) == set(meta["studies"]), "missing collection build metadata")
    with tempfile.TemporaryDirectory(prefix="hud-proof-") as temp:
        root = Path(temp)
        exports = []
        for name in ids:
            check(re.fullmatch(r"[a-z0-9_-]+", name), "invalid study ID")
            raw = archive.read("studies/" + name + ".json")
            data = json.loads(raw)
            check_line_endings(name, data)
            check_edit_transition(name, data)
            check(
                data["config"] == json.loads(archive.read("configs/" + name + ".json")),
                "rerun configuration differs from measurements",
            )
            check(data["id"] == meta["studies"][name]["id"], "provenance ID mismatch")
            # Write only expected JSON and CSV into our scratch directory.
            path = root / (name + ".json")
            path.write_bytes(raw)
            path.with_suffix(".csv").write_bytes(archive.read("studies/" + name + ".csv"))
            audit(path, 0, 6 if name in ("ab-8b", "matched-4b") else 0, True)
            exports.append(path)
        out = root / "recomputed"
        subprocess.run(
            [
                sys.executable,
                str(Path(__file__).resolve().with_name("lab_summary.py")),
                "--out",
                str(out),
                *map(str, exports),
            ],
            check=True,
        )
        for f in out.iterdir():
            check(
                f.read_bytes() == archive.read("tables/" + f.name),
                f"summary differs in {f.name}",
            )
    print(f"Validated {len(ids)} experiments and {len(seen)} manifest entries.")


if __name__ == "__main__":
    parser = argparse.ArgumentParser(description=__doc__)
    parser.add_argument("archive", nargs="?", type=Path, default=PUBLIC / "windows-lab-v1.zip")
    parser.add_argument(
        "--extracted",
        type=Path,
        help="Also compare every file with an extracted directory",
    )
    args = parser.parse_args()
    with zipfile.ZipFile(args.archive) as bundle:
        verify(bundle, args.extracted)
