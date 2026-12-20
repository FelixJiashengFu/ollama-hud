"""Make compact, independently inspectable tables from individual Lab exports.

Python standard library only. Counts measurements, not UI cards. This module
never reclassifies an incomplete/failed observation as a successful result.
"""

import argparse
import csv
import hashlib
import json
from collections import Counter
from pathlib import Path
from statistics import median


def valid(v):
    return isinstance(v, (int, float)) and not isinstance(v, bool)


def agg(rows, key, op=median):
    values = [r[key] for r in rows if valid(r.get(key))]
    return op(values) if values else None


def workload_groups(study, rows, summary):
    by_id = {r["id"]: r for r in rows}
    for group in summary["comparisons"]:
        # Preserve every matched stratum, including unlike settings in one file.
        facets = (
            "model",
            "digest",
            "ctx",
            "workload",
            "prompt_hash",
            "max_tokens",
            "parallel",
            "params",
            "seed",
            "temperature",
            "template",
            "phase",
        )
        pairs = [p for p in summary["pairs"] if all(p.get(k) == group.get(k) for k in facets)]
        if len(pairs) != group["n"]:
            raise ValueError("Pair grouping mismatch in " + study)
        left, right = [[by_id[p[key]] for p in pairs] for key in ("off_id", "on_id")]
        weighted = group["weighted_acceptance_pct"]
        row = {
            "study": study,
            "model": group["model"],
            "quantization": group["quantization"],
            "workload": group["workload"],
            "ctx": group["ctx"],
            "cap": group["max_tokens"],
            "width": group["parallel"],
            "pairs": len(pairs),
            "proposed": group["proposed"],
            "accepted": group["accepted"],
            "rejected": group["rejected"],
            "weighted_pct": weighted,
            "avg_pct": group["acceptance_pct"]["mean"],
            "rejected_pct": 100 * group["rejected"] / group["proposed"]
            if group["proposed"]
            else None,
            "contribution_pct": agg(pairs, "contribution_pct"),
            "accepted_per_verification": agg(pairs, "accepted_per_step"),
            "accepted_per_second": agg(pairs, "accepted_per_s"),
            "missing": group["missing_draft"],
            "zero": group["no_draft"],
            "speedup": agg(pairs, "speedup"),
            "min_speedup": agg(pairs, "speedup", min),
            "max_speedup": agg(pairs, "speedup", max),
            "ratio_of_medians": group["ratio_of_medians"],
            "ab": agg([p for p in pairs if p.get("order") == "AB"], "speedup"),
            "ba": agg([p for p in pairs if p.get("order") == "BA"], "speedup"),
            "ttft_delta_ms": agg(pairs, "ttft_change_ms"),
            "saved_ms": agg(pairs, "saved_ms"),
            "decode_ratio": agg(pairs, "throughput_speedup"),
            "latency_reduction_pct": agg(pairs, "latency_reduction_pct"),
            "speedup_mean": group["speedup"]["mean"],
            "speedup_sample_sd": group["speedup"]["sd"],
            "quality_basis": group.get("quality_basis"),
            "order_conflict": group.get("order_conflict"),
            "matched_text": sum(p.get("same_text") is True for p in pairs),
            "matched_length": sum(p.get("same_length") is True for p in pairs),
            "same_text_n": sum(type(p.get("same_text")) is bool for p in pairs),
            "energy_delta_pct": agg(pairs, "energy_saving_pct"),
            "energy_per_token_delta_pct": agg(pairs, "energy_per_token_saving_pct"),
            "energy_pairs": sum(valid(p.get("energy_saving_pct")) for p in pairs),
            "conclusion": group["conclusion"],
            "recommendation": group["recommendation"],
        }
        ci = group["speedup"]["ci95"]
        row["ci95_low"], row["ci95_high"] = ci or (None, None)
        for prefix, arm in (("off", left), ("on", right)):
            for field in [
                "wall_ms",
                "decode_tps",
                "prefill_tps",
                "ttft_ms",
                "prompt_tokens",
                "prefill_ms",
                "decode_ms",
                "decoded",
                "cached_tokens",
                "chars_per_s",
                "bytes_per_s",
                "energy_j",
                "gpu_pct",
                "batch_tps",
                "batch_wall_ms",
            ]:
                row[prefix + "_" + field] = agg(arm, field)
            row[prefix + "_checked"] = sum(
                type(r.get("quality", {}).get("passed")) is bool for r in arm
            )
            row[prefix + "_matching_line_ends"] = (
                sum(r.get("quality", {}).get("line_ends_match") is True for r in arm)
                if any("line_ends_match" in r.get("quality", {}) for r in arm)
                else None
            )
            row[prefix + "_passed"] = sum(r.get("quality", {}).get("passed") is True for r in arm)
            row[prefix + "_capped"] = sum(r.get("limit_reached") is True for r in arm)
        yield row


def describe(study, data):
    rows = data["records"]
    ok = [r for r in rows if r["status"] == "ok"]
    summary = data["summary"]
    info = data["model_info"]
    loads = {r["load_id"]: r for r in ok if r.get("load_id")}
    gpu = data["hardware"].get("gpu")
    return {
        "study": study,
        "id": data["id"],
        "status": data["status"],
        "quality": data["data_quality"],
        "mode": data["mode"],
        "model": " | ".join(m["name"] for m in info),
        "gpu": gpu,
        "backend": data["config"].get("backend"),
        "created": data["created_at"],
        "elapsed_s": data["progress"].get("elapsed_s"),
        "requests": len(rows),
        "ok": len(ok),
        "verified": sum(r.get("verified") is True for r in ok),
        "pairs": len(summary["pairs"]),
        "excluded": len(summary["excluded_pairs"]),
        "first_text_ms": agg(ok, "ttft_ms"),
        "wall_ms": agg(ok, "wall_ms"),
        "decode_tps": agg(ok, "decode_tps"),
        "chars_per_s": agg(ok, "chars_per_s"),
        "bytes_per_s": agg(ok, "bytes_per_s"),
        "output_tokens": agg(ok, "decoded", sum),
        "loads": len(loads),
        "startup_ms": agg(loads.values(), "startup_ms"),
        "max_startup_ms": agg(loads.values(), "startup_ms", max),
        "load_ms": agg(loads.values(), "load_ms"),
        "peak_rss_mib": agg(ok, "peak_memory_mib", max),
        "peak_board_mib": agg(ok, "peak_gpu_mib", max),
        "min_free_mib": agg(ok, "min_available_mib", min),
        "peak_temp_c": agg(ok, "gpu_temp_c", max),
        "min_swap_mib": agg(ok, "swap_mib", min),
        "max_swap_mib": agg(ok, "swap_mib", max),
        "energy_samples": sum(valid(r.get("energy_j")) for r in ok),
        "verified_outputs": sum(r.get("quality", {}).get("passed") is True for r in ok),
        "failed_outputs": sum(r.get("quality", {}).get("passed") is False for r in ok),
        "error": data.get("error"),
    }


def safe(v):
    if isinstance(v, str) and v.lstrip().startswith(("=", "+", "-", "@")):
        return "'" + v
    return v


def table(file, rows):
    if not rows:
        return
    with file.open("x", encoding="utf-8-sig", newline="") as f:
        writer = csv.DictWriter(f, fieldnames=list(rows[0]))
        writer.writeheader()
        for r in rows:
            writer.writerow({k: safe(v) for k, v in r.items()})


def main():
    parser = argparse.ArgumentParser(description=__doc__)
    parser.add_argument("files", nargs="+", type=Path)
    parser.add_argument("--out", required=True, type=Path)
    args = parser.parse_args()
    args.out.mkdir(parents=True, exist_ok=True)
    experiments, groups, failures, sources = [], [], [], {}
    all_ids = set()
    for path in args.files:
        raw = path.read_bytes()
        data = json.loads(raw)
        if data.get("schema_version") != 1 or data.get("source_ids"):
            raise ValueError("Expected individual Lab experiments")
        if data["id"] in all_ids or path.name in sources:
            raise ValueError("Duplicate study ID or input filename")
        all_ids.add(data["id"])
        sources[path.name] = hashlib.sha256(raw).hexdigest()
        experiments.append(describe(path.stem, data))
        groups.extend(workload_groups(path.stem, data["records"], data["summary"]))
        reasons = Counter(
            r.get("error") or r["status"] for r in data["records"] if r["status"] != "ok"
        )
        for reason, count in reasons.items():
            failures.append(
                {
                    "study": path.stem,
                    "kind": "request",
                    "reason": reason,
                    "count": count,
                }
            )
        excluded = Counter(e["reason"] for e in data["summary"]["excluded_pairs"])
        for reason, count in excluded.items():
            failures.append(
                {
                    "study": path.stem,
                    "kind": "pair_excluded",
                    "reason": reason,
                    "count": count,
                }
            )
        if data.get("error"):
            failures.append(
                {
                    "study": path.stem,
                    "kind": "study",
                    "reason": data["error"],
                    "count": 1,
                }
            )
    table(args.out / "studies.csv", experiments)
    table(args.out / "workloads.csv", groups)
    table(args.out / "exceptions.csv", failures)
    with (args.out / "sources.sha256").open("x", encoding="ascii", newline="\n") as f:
        for name, digest in sources.items():
            f.write(digest + "  " + name + "\n")
    print(
        len(experiments),
        "studies,",
        sum(r["requests"] for r in experiments),
        "requests,",
        sum(r["pairs"] for r in experiments),
        "paired observations,",
        len(groups),
        "paired groups",
    )


if __name__ == "__main__":
    main()
