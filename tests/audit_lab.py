"""Independently check arithmetic and provenance links in Lab v1 experiment JSON.

Uses only the Python standard library. Does not contact Ollama, execute generated
output, authenticate captures or grade semantic quality. Exit nonzero on failure.
"""

import argparse
import csv
import hashlib
import json
import math
import statistics
import sys
from collections import defaultdict
from itertools import pairwise, product
from pathlib import Path


def check(condition, message):
    if not condition:
        raise ValueError(message)


def number(value):
    return type(value) in (int, float) and math.isfinite(value)


def same(actual, expected, field):
    if expected is None:
        check(actual is None, f"{field} should be unavailable")
    else:
        check(
            number(actual) and math.isclose(actual, expected, rel_tol=1e-8, abs_tol=1e-8),
            f"incorrect {field}",
        )


def complete_schedule(e):
    status = e.get("status")
    if status == "imported":
        status = e.get("source_status")
    if status != "completed" or (e.get("coverage") or {}).get("schedule_complete") is False:
        return False
    n = len(e["records"])
    if any(e.get("progress", {}).get(k, n) != n for k in ("done", "total")):
        return False
    c = e["config"]
    if e["mode"] in ("ab", "compare", "context") and not e.get("source_ids"):
        arms = 2 if e["mode"] == "ab" else 1
        size = math.prod(len(c[k]) for k in ("models", "workloads", "contexts"))
        return n == size * c["repeats"] * c["parallel"] * arms
    return True


def energy_source(r):
    source, joules = r.get("energy_source"), r.get("energy_j")
    if (
        r.get("parallel") == 1
        and number(joules)
        and joules > 0
        and isinstance(source, str)
        and source.strip()
    ):
        return source
    return None


def verify_energy_total(summary, rows):
    ok = [r for r in rows if r["status"] == "ok"]
    measured = [r for r in ok if energy_source(r)]
    sources = {r["energy_source"] for r in measured}
    check(summary["energy_n"] == len(measured), "energy coverage")
    source = next(iter(sources)) if len(sources) == 1 else None
    check(summary["energy_source"] == source, "study energy scope")
    total = None
    efficiency = None
    if source and len(measured) == len(ok):
        total = math.fsum(r["energy_j"] for r in measured)
        if all(number(r.get("decoded")) and r["decoded"] >= 0 for r in ok):
            efficiency = sum(r["decoded"] for r in ok) / total
    same(summary["energy_j"], total, "study energy total")
    same(summary["tokens_per_joule"], efficiency, "study tokens per joule")


def counters(d):
    if d.get("status") != "measured":
        check(
            all(
                d.get(k) is None
                for k in (
                    "generated",
                    "accepted",
                    "rejected",
                    "acceptance",
                    "rejection",
                    "contribution",
                )
            ),
            "unconfirmed counts or rates leaked into a request",
        )
        return None, None
    a, p = d["accepted"], d["generated"]
    check(type(a) is int and type(p) is int and 0 <= a <= p, "invalid draft counts")
    check(d["rejected"] == p - a, "draft counts do not reconcile")
    same(d["acceptance"], a / p if p else None, "raw acceptance")
    same(d["rejection"], (p - a) / p if p else None, "raw rejection")
    steps = d.get("steps")
    if steps is not None:
        check(
            all(0 <= step["accepted"] <= step["generated"] for step in steps),
            "a step accepted more tokens than it generated",
        )
        check(sum(step["accepted"] for step in steps) == a, "step acceptance sum")
        check(sum(step["generated"] for step in steps) == p, "step proposal sum")
        if d.get("verification_steps") is not None:
            check(d["verification_steps"] == len(steps), "verification count")
    positions = d.get("accepted_by_position")
    if positions is not None:
        check(sum(positions) == a, "per-position sum")
        check(
            all(x >= y >= 0 for x, y in pairwise(positions)),
            "accepted prefix counts must not rise with position",
        )
    histogram = d.get("accepted_length_histogram")
    if histogram is not None:
        check(sum(i * n for i, n in enumerate(histogram)) == a, "accepted-length sum")
        if d.get("verification_steps") is not None:
            check(sum(histogram) == d["verification_steps"], "accepted-length counts")
    return a, p


def check_sources(draft, evidence):
    """Reconcile only independently reported per-request counts, never runner totals."""
    reports = set()
    for source in evidence.values():
        if source.get("status") != "measured":
            continue
        a, p = source["accepted"], source["proposed"]
        check(type(a) is int and type(p) is int and 0 <= a <= p, "invalid source counts")
        reports.add((a, p))
    if len(reports) > 1:
        check(draft["status"] == "ambiguous", "conflicting per-request sources")
    if draft["status"] == "measured":
        check(
            reports == {(draft["accepted"], draft["generated"])},
            "draft counts differ from their evidence",
        )


def controls(r):
    return {k: v for k, v in (r.get("params") or {}).items() if k != "speculative"}


def stratum(r):
    fields = (
        "model",
        "digest",
        "architecture",
        "parameters",
        "size_bytes",
        "workload",
        "prompt_hash",
        "template",
        "edit_pct",
        "ctx",
        "max_tokens",
        "parallel",
        "seed",
        "temperature",
        "quantization",
        "phase",
    )
    return tuple(r.get(k) for k in fields) + (json.dumps(controls(r), sort_keys=True),)


def verify_request(row, prompts):
    if row["workload"] in prompts:
        check(
            row["prompt_hash"] == prompts[row["workload"]],
            "stored prompt digest mismatch",
        )
    if row["status"] != "ok":
        return
    wall = row["wall_ms"]
    check(number(wall) and wall > 0, "invalid request time")
    runner = row.get("observed") or {}
    for key in ("slot_context", "n_ctx_slot"):
        if row.get("verified") and runner.get(key) is not None:
            check(
                runner[key] == row.get("ctx"),
                "actual context differs from requested limit",
            )
    if row.get("verified") and runner.get("slot_speculative") is not None:
        check(
            runner["slot_speculative"] == (row["arm"] == "on"),
            "wrong observed speculation flag",
        )
    if row.get("drafts"):
        counters(row["drafts"])
        if row.get("draft_evidence"):
            check_sources(row["drafts"], row["draft_evidence"])
        if "batch_zero" in row["drafts"].get("source", "").split("+"):
            proof = row["draft_evidence"]["batch_zero"]
            check(
                row["parallel"] > 1 and row["verified"] and proof["both_idle"],
                "unsafe batch-zero claim",
            )
            check(
                row["drafts"]["generated"] == 0 and row["drafts"]["accepted"] == 0,
                "positive count from a shared counter",
            )
            for key in ("proposals", "acceptances", "steps"):
                x, y = proof["counters"][key]
                check(x == y and (key == "acceptances" or x > 0), "zero-delta evidence")
            x, y = proof["predicted"]
            check(y - x == proof["batch_output"] > 0, "batch output delta mismatch")
    if row.get("ttft_ms") is not None:
        check(0 <= row["ttft_ms"] <= wall, "first text outside request")
    if row.get("output") is not None:
        text = row["output"]
        check(
            hashlib.sha256(text.encode()).hexdigest() == row["output_hash"],
            "output digest",
        )
        check(len(text) == row["quality"]["chars"], "visible character count")
        check(len(text.encode()) == row["quality"]["bytes"], "visible byte count")
    raw = row.get("raw_timings") or {}
    for field, ns, ms in [
        ("prefill_ms", "prompt_eval_duration", "prompt_ms"),
        ("decode_ms", "eval_duration", "predicted_ms"),
    ]:
        if number(raw.get(ns)):
            same(row.get(field), raw[ns] / 1e6, field)
        elif number(raw.get(ms)):
            same(row.get(field), raw[ms], field)
    for count, duration, rate in [
        ("decoded", "decode_ms", "decode_tps"),
        ("processed_tokens", "prefill_ms", "prefill_tps"),
    ]:
        if number(row.get(count)) and row.get(duration):
            same(row.get(rate), 1000 * row[count] / row[duration], rate)
    if row.get("energy_j") is not None:
        check(energy_source(row), "unattributed or invalid request energy")
        same(row["power_w"], 1000 * row["energy_j"] / wall, "integrated mean power")
        if "cpu_j" in row or "gpu_j" in row:
            same(
                row["energy_j"],
                (row.get("cpu_j") or 0) + (row.get("gpu_j") or 0),
                "available energy channels",
            )


def verify_csv(path, rows, pairs):
    csv.field_size_limit(2 * 1024 * 1024)
    paired = {p["on_id"]: p for p in pairs}
    ids = set()
    with path.open(encoding="utf-8-sig", newline="") as stream:
        for record in csv.DictReader(stream):
            key = record["id"]
            check(key not in ids and key in rows, "CSV duplicate or unknown request")
            ids.add(key)
            original = rows[key]
            for name in ("model", "arm", "workload", "status", "digest"):
                check(record[name] == original[name], f"CSV {name} mismatch")
            for name in ("drafts", "draft_evidence"):
                if name in record:
                    value = json.loads(record[name]) if record[name] else None
                    check(value == original.get(name), f"CSV {name} evidence mismatch")
            for name in ("status", "source", "confidence"):
                field = "drafts." + name
                if field in record:
                    actual = (original.get("drafts") or {}).get(name) or ""
                    check(record[field] == actual, f"CSV {field} mismatch")
            for name in (
                "wall_ms",
                "ttft_ms",
                "decoded",
                "decode_tps",
                "energy_j",
                "batch_tps",
                "batch_wall_ms",
                "startup_ms",
                "drafts.accepted",
                "drafts.generated",
                "drafts.rejected",
                "drafts.acceptance",
                "drafts.rejection",
                "drafts.contribution",
                "drafts.verification_steps",
                "drafts.task_id",
                "drafts.slot_id",
                "speedup",
            ):
                if name not in record and name == "startup_ms":
                    continue  # Initial v1 builds combined startup and model loading.
                expected = paired.get(key, {}) if name == "speedup" else original
                for part in name.split("."):
                    expected = (expected or {}).get(part)
                same(
                    float(record[name]) if record[name] else None,
                    expected,
                    f"CSV {name}",
                )
    check(ids == set(rows), "CSV missing requests")


def verify_pair(p, rows):
    a, b = rows[p["off_id"]], rows[p["on_id"]]
    check(a["pair"] == p["pair"] == b["pair"], "mismatched pair ID")
    check(a.get("segment_id") == b.get("segment_id"), "pair spans an interruption")
    check(a["arm"] == "off" and b["arm"] == "on", "incorrect arm")
    check(a["verified"] is True and b["verified"] is True, "unverified settings in pair")
    check(a["status"] == "ok" and b["status"] == "ok", "unsuccessful pair")
    check(
        a["implementation"] == "none" and b["implementation"] == "ngram-simple",
        "unconfirmed implementation",
    )
    check(stratum(a) == stratum(b) == stratum(p), "mismatched workload or settings")
    for k in (
        "lane",
        "offloaded_layers",
        "total_layers",
        "round",
        "order",
        "template",
        "cache_action",
        "cached_tokens",
        "prompt_tokens",
        "sampling_observed",
    ):
        if a.get(k) is not None and b.get(k) is not None:
            check(a[k] == b[k], f"{k} differs across arms")
    off, on = a["wall_ms"], b["wall_ms"]
    check(off > 0 and on > 0, "wall times must be positive")
    for k, v in {
        "off_ms": off,
        "on_ms": on,
        "speedup": off / on,
        "saved_ms": off - on,
        "latency_reduction_pct": 100 * (off - on) / off,
    }.items():
        same(p[k], v, k)
    x, y = a.get("decode_tps"), b.get("decode_tps")
    same(p["throughput_speedup"], y / x if x and y else None, "decode speedup")
    x, y = a.get("ttft_ms"), b.get("ttft_ms")
    same(p["ttft_change_ms"], y - x if number(x) and number(y) else None, "TTFT change")
    same_text = None
    if a.get("output_hash") and b.get("output_hash"):
        same_text = a["output_hash"] == b["output_hash"]
    check(p["same_text"] is same_text, "output consistency")
    same_length = None
    if all(type(r.get("decoded")) is int and r["decoded"] >= 0 for r in (a, b)):
        same_length = a["decoded"] == b["decoded"]
    check(p["same_length"] is same_length, "output length consistency")
    for arm, row in (("off", a), ("on", b)):
        quality = row.get("quality") or {}
        check(p[f"{arm}_quality"] is quality.get("passed"), "task check mismatch")
        check(
            p[f"{arm}_constraints"] is quality.get("constraints_met"),
            "constraint mismatch",
        )
        check(p[f"{arm}_capped"] is row.get("limit_reached"), "token cap mismatch")
    d = b.get("drafts") or {}
    accepted, proposed = counters(d)
    check(p["accepted"] == accepted and p["proposed"] == proposed, "paired draft counts")
    same(
        p["acceptance_pct"],
        100 * accepted / proposed if proposed else None,
        "acceptance %",
    )
    same(
        p["rejection_pct"],
        100 * (proposed - accepted) / proposed if proposed else None,
        "rejection %",
    )
    if d.get("contribution") is None:
        check(p["contribution_pct"] is None, "unconfirmed draft contribution")
    else:
        same(p["contribution_pct"], 100 * accepted / b["decoded"], "contribution %")
    steps = d.get("verification_steps")
    same(
        p["accepted_per_step"],
        accepted / steps if accepted is not None and steps else None,
        "accepted tokens per verification",
    )
    source = energy_source(a)
    if source != energy_source(b):
        source = None
    check(p["energy_source"] == source, "paired energy scope")
    saving = per_token = None
    if source:
        ratio = b["energy_j"] / a["energy_j"]
        saving = 100 * (1 - ratio)
        if all(number(r.get("decoded")) and r["decoded"] > 0 for r in (a, b)):
            per_token = 100 * (1 - ratio * a["decoded"] / b["decoded"])
    same(p["energy_saving_pct"], saving, "energy saving")
    same(p["energy_per_token_saving_pct"], per_token, "per-token energy saving")


def verify_advice(g, pairs, rows, finished):
    direction = g["recommendation"]
    if direction == "insufficient_evidence":
        return
    check(finished, "unfinished study issued setting advice")
    check(g["parallel"] == 1 and len(pairs) >= 5, "insufficient independent observations")
    check(not g.get("order_conflict"), "opposing order evidence")
    open_text = g["workload"] in ("free", "science", "translation", "summary")
    for p in pairs:
        check(
            p["same_length"] is True and p["proposed"] is not None,
            "incomplete work or counts",
        )
        for r in (rows[p["on_id"]], rows[p["off_id"]]):
            q = r.get("quality") or {}
            check(q.get("passed") is not False, "failed task check")
            check(q.get("constraints_met") is not False, "failed output constraint")
            if open_text:
                check(q.get("constraints_met") is True, "unknown output constraints")
                check(
                    r.get("limit_reached") is False and p["same_text"],
                    "unconfirmed open text",
                )
            else:
                check(q.get("passed") is True, "unknown task check")
            check(
                type(r.get("cached_tokens")) is int and r["cached_tokens"] >= 0,
                "unknown cache",
            )
            free = r.get("min_available_mib")
            check(not number(free) or free >= 1024, "low-memory recommendation")
            check(r.get("thermal_pressure") is not True, "thermal pressure")
    stats = g["speedup"]
    low, high = stats["ci95"] or [stats["min"], stats["max"]]
    if direction == "recommended":
        check(any(p["accepted"] > 0 for p in pairs), "no accepted tokens")
        check(stats["median"] > 1.03 and low > 1, "unconfirmed gain")
    else:
        check(direction == "not_recommended", "unknown recommendation")
        check(
            all(p["proposed"] == 0 for p in pairs)
            or (stats["median"] < 1 / 1.03 and high < 1)
            or (low >= 1 / 1.03 and high <= 1.03),
            "unconfirmed negative recommendation",
        )


def verify_group(g, pairs, rows, finished):
    check(len(pairs) == g["n"] > 0, "wrong group size")
    ratios = [p["speedup"] for p in pairs]
    stats = g["speedup"]
    for name, expected in {
        "mean": statistics.mean(ratios),
        "median": statistics.median(ratios),
        "min": min(ratios),
        "max": max(ratios),
        "sd": statistics.stdev(ratios) if len(ratios) > 1 else None,
    }.items():
        same(stats[name], expected, f"speedup {name}")
    if len(pairs) < 6 or g["parallel"] > 1:
        check(
            stats["ci95"] is None,
            "interval without sufficient independent observations",
        )
    else:
        # Exact integer binomial tail, independent of the engine's log recurrence.
        n = len(ratios)
        ordered = sorted(ratios)
        tail = 0
        k = -1
        for i in range(n // 2):
            tail += math.comb(n, i)
            if tail * 40 > 2**n:
                break
            k = i
        check(
            k >= 0 and isinstance(stats["ci95"], list) and len(stats["ci95"]) == 2,
            "missing median bounds",
        )
        same(stats["ci95"][0], ordered[k], "lower median bound")
        same(stats["ci95"][1], ordered[-1 - k], "upper median bound")
    same(
        g["ratio_of_medians"],
        statistics.median(p["off_ms"] for p in pairs)
        / statistics.median(p["on_ms"] for p in pairs),
        "ratio of medians",
    )
    if "order_ab" in g or "order_ba" in g:
        medians = {}
        for order in ("AB", "BA"):
            values = [p["speedup"] for p in pairs if p.get("order") == order]
            subset = g["order_" + order.lower()]
            check(subset["n"] == len(values), f"wrong {order} count")
            same(
                subset["median"],
                statistics.median(values) if values else None,
                f"{order} speedup median",
            )
            if values:
                medians[order] = statistics.median(values)
        same(
            g["order_ratio"],
            medians["AB"] / medians["BA"] if len(medians) == 2 else None,
            "order ratio",
        )
        conflict = None
        if g["parallel"] == 1 and min(g["order_ab"]["n"], g["order_ba"]["n"]) >= 2:
            conflict = max(medians.values()) > 1.03 and min(medians.values()) < 1 / 1.03
        check(g["order_conflict"] is conflict, "inconsistent order conflict flag")
    known = [p for p in pairs if p["proposed"] is not None]
    proposed = sum(p["proposed"] for p in known)
    accepted = sum(p["accepted"] for p in known)
    check(g["no_draft"] == sum(p["proposed"] == 0 for p in known), "zero-proposal count")
    check(g["missing_draft"] == len(pairs) - len(known), "missing proposal count")
    same(
        g["weighted_acceptance_pct"],
        100 * accepted / proposed if proposed else None,
        "weighted acceptance",
    )
    rates = [p["acceptance_pct"] for p in known if p["proposed"]]
    same(
        g["acceptance_pct"]["mean"],
        statistics.mean(rates) if rates else None,
        "mean acceptance",
    )
    scopes = {p["energy_source"] for p in pairs if p["energy_source"]}
    source = next(iter(scopes)) if len(scopes) == 1 else None
    check(g["energy_source"] == source, "comparison energy scope")
    for key in ("energy_saving_pct", "energy_per_token_saving_pct"):
        values = [p[key] for p in pairs if source and number(p[key])]
        check(g[key]["n"] == len(values), f"{key} coverage")
        same(g[key]["median"], statistics.median(values) if values else None, key)
    verify_advice(g, pairs, rows, finished)


def verify_tuning(e):
    t = e.get("tuning") or {}
    if not t.get("verified"):
        check(
            not t.get("recommended") and not t.get("command"),
            "unverified recommendation",
        )
        return
    check(complete_schedule(e), "unfinished study recommended a setting")
    goal = e["config"]["objective"]
    maximize = goal in ("throughput", "balanced", "energy")
    check(t["maximize"] == maximize, "objective direction")
    challenger = t["challenger"]
    check(challenger > 0, "baseline recommended as novel control")
    config = e["tuning_configs"][challenger]
    for k, v in config.items():
        if k not in ("mode", "repeats"):
            check(t["recommended"].get(k) == v, f"wrong recommended setting {k}")
    n = max(e["config"]["repeats"], 3)
    check(n == t["validation_pairs"], "incomplete independent validation")
    validation = defaultdict(list)
    search_ids = set()
    for r in e["records"]:
        if r["phase"] == "search":
            search_ids.add(r.get("load_id"))
        elif r["phase"] == "validation":
            check(r["status"] == "ok" and r["verified"], "invalid holdout")
            check(
                r["quality"].get("passed") is True or r["quality"].get("constraints_met") is True,
                "unchecked holdout answer",
            )
            validation[r["trial"], r["round"]].append(r)
    check(len(validation) == 2 * n, "wrong number of held-out batches")
    held_out_ids = set()

    def score(rows):
        base = rows[0]
        check(
            len(rows) == base["parallel"] and len({r["lane"] for r in rows}) == len(rows),
            "incomplete validation batch",
        )
        check(len({r["load_id"] for r in rows}) == 1, "inconsistent load identity")
        check(
            base["load_id"] not in search_ids | held_out_ids,
            "reused load during validation",
        )
        held_out_ids.add(base["load_id"])
        if goal in ("throughput", "balanced"):
            return 1000 * sum(r["decoded"] for r in rows) / base["batch_wall_ms"]
        if goal == "memory":
            return max(r["peak_memory_mib"] for r in rows)
        if goal == "energy":
            check(len(rows) == 1 and base["energy_source"], "ineligible energy comparison")
            return base["decoded"] / base["energy_j"]
        return statistics.median(r["ttft_ms" if goal == "ttft" else "wall_ms"] for r in rows)

    a, b, ratios = [], [], []
    for i in range(1, n + 1):
        left, right = validation[0, i], validation[challenger, i]
        check(left and right, "missing validation round")
        check(
            len({r.get("segment_id") for r in left + right}) == 1,
            "interrupted holdout pair",
        )
        a.append(score(left))
        b.append(score(right))
        ratios.append(b[-1] / a[-1] if maximize else a[-1] / b[-1])
        same(t["validation_ratios"][i - 1], ratios[-1], "validation gain")
    same(t["default_score"], statistics.median(a), "validation baseline")
    same(t["challenger_score"], statistics.median(b), "validation alternative")
    same(
        t["validation_stats"]["median"],
        statistics.median(ratios),
        "paired validation gain",
    )
    check(
        statistics.median(ratios) > 1.03 and sum(x > 1 for x in ratios) * 5 >= 4 * n,
        "insufficient independent improvement",
    )


def verify_stress(e):
    s = e["summary"].get("stress") or {}
    if not s.get("continuous"):
        check(s.get("decay_pct") is None, "mixed stress sessions")
        return
    rows = [r for r in e["records"] if r["status"] == "ok"]
    for key in ("wall_ms", "ttft_ms"):
        values = sorted(r[key] for r in rows if number(r.get(key)))
        if values:
            for label, q in (
                ("median", 0.5),
                ("p90", 0.9),
                ("p95", 0.95),
                ("p99", 0.99),
            ):
                rank = (len(values) - 1) * q
                low = math.floor(rank)
                expected = values[low] + (values[math.ceil(rank)] - values[low]) * (rank - low)
                same(s[key][label], expected, f"stress {key} {label}")
    if s.get("decay_pct") is not None:
        n = max(3, len(rows) // 4)
        first = statistics.median(r["decode_tps"] for r in rows[:n])
        last = statistics.median(r["decode_tps"] for r in rows[-n:])
        same(s["decay_pct"], 100 * (1 - last / first), "stress decay")


def audit(path, minimum, per_group=0, with_csv=False):
    e = json.loads(path.read_text(encoding="utf-8-sig"))
    check(e["schema_version"] == 1, "expected experiment schema v1")
    rows = {r["id"]: r for r in e["records"]}
    check(len(rows) == len(e["records"]), "duplicate request ID")
    prompts = {
        task["id"]: hashlib.sha256(task["prompt"].encode()).hexdigest()
        for task in e.get("tasks", [])
        if isinstance(task.get("prompt"), str)
    }
    summary = e["summary"]
    check(summary["total"] == len(rows), "wrong request count")
    if e["mode"] == "tune":
        verify_tuning(e)
    if e["mode"] == "stress":
        verify_stress(e)
    for r in rows.values():
        verify_request(r, prompts)
        if r.get("arm") == "off" and r.get("verified"):
            _, n = counters(r.get("drafts") or {})
            check(n in (None, 0), "verified OFF arm proposed tokens")
    verify_energy_total(summary, rows.values())
    for proof_row in (
        r for r in rows.values() if (r.get("draft_evidence") or {}).get("batch_zero")
    ):
        batch = [r for r in rows.values() if r.get("batch_id") == proof_row["batch_id"]]
        proof = proof_row["draft_evidence"]["batch_zero"]
        check(
            len(batch) == proof_row["parallel"] and all(r["verified"] for r in batch),
            "batch proof missing lanes",
        )
        check(
            sum(r["decoded"] for r in batch) == proof["batch_output"],
            "wrong batch output sum",
        )
    for g in summary["groups"]:
        if g.get("source_mode") in ("stress", "tune"):
            check(g.get("experiment_id"), "dependent group lost its source ID")
            check(
                all(
                    stat.get("ci95") is None
                    for stat in g.values()
                    if isinstance(stat, dict) and "median" in stat
                ),
                "dependent source pooled as independent trials",
            )
        if g["arm"] == "off":
            check(
                g["no_draft"] == g["missing_draft"] == 0,
                "OFF arm included in ON draft tallies",
            )
            check(
                g["proposed"] is None and g["weighted_acceptance_pct"] is None,
                "draft aggregate for inactive arm",
            )
    regression = e.get("regression") or {}
    if regression.get("descriptive_only"):
        for metric in regression.get("metrics", []):
            check(
                metric["status"] in ("unavailable", "inconclusive")
                and metric.get("change_bounds") is None,
                "descriptive comparison reported an inferential verdict",
            )
    pairs = summary["pairs"]
    check(len(pairs) >= minimum, f"fewer than {minimum} eligible pairs")
    if with_csv:
        verify_csv(path.with_suffix(".csv"), rows, pairs)
    grouped = defaultdict(list)
    seen = set()
    for p in pairs:
        check(p["pair"] not in seen, "duplicate reported pair")
        seen.add(p["pair"])
        verify_pair(p, rows)
        grouped[stratum(p)].append(p)
    excluded = set()
    for ex in summary["excluded_pairs"]:
        check(ex["pair"] not in seen, "duplicate or included exclusion")
        seen.add(ex["pair"])
        excluded.add(ex["pair"])
    check(
        seen == {r["pair"] for r in rows.values() if r.get("pair")},
        "unaccounted pair IDs",
    )
    dropped = defaultdict(set)
    for row in rows.values():
        if row.get("pair") in excluded:
            dropped[stratum(row)].add(row["pair"])
    if per_group:
        c = e["config"]
        # Parallel lanes share a batch. Count only complete independent rounds.
        observed = defaultdict(lambda: defaultdict(set))
        for p in pairs:
            key = (p["model"], p["workload"], p["ctx"])
            row = rows[p["on_id"]]
            observed[key][row["round"]].add(row.get("lane", 0))
        for key in product(c["models"], c["workloads"], c["contexts"]):
            complete = sum(len(lanes) == c["parallel"] for lanes in observed[key].values())
            check(complete >= per_group, f"{key} has only {complete} complete rounds")
    finished = complete_schedule(e)
    for g in summary["comparisons"]:
        key = stratum(g)
        count = len(dropped[key])
        if "excluded_n" in g:
            check(g["excluded_n"] == count, "group exclusion count")
        if count:
            check(
                g["recommendation"] == "insufficient_evidence",
                "excluded requests in advice",
            )
        verify_group(g, grouped.pop(key, []), rows, finished)
    check(not grouped, "some pairs have no comparison group")
    print(
        f"{path.name}  {len(rows)} requests, {len(pairs)} matched pairs, "
        f"{len(summary['excluded_pairs'])} exclusions. Arithmetic checks passed."
    )


def main():
    parser = argparse.ArgumentParser(description=__doc__)
    parser.add_argument("files", nargs="+", type=Path)
    parser.add_argument("--min-pairs", type=int, default=0, help="Minimum eligible pairs per file")
    parser.add_argument(
        "--min-per-group",
        type=int,
        default=0,
        help="Minimum complete A/B rounds per requested model, task and context",
    )
    parser.add_argument(
        "--with-csv",
        action="store_true",
        help="Also check matching Rust CSV exports beside each JSON",
    )
    args = parser.parse_args()
    for path in args.files:
        try:
            audit(path, args.min_pairs, args.min_per_group, args.with_csv)
        except (
            OSError,
            KeyError,
            TypeError,
            ValueError,
            ArithmeticError,
            csv.Error,
        ) as exc:
            print(f"{path.name} audit failed: {exc}", file=sys.stderr)
            return 1
    return 0


if __name__ == "__main__":
    raise SystemExit(main())
