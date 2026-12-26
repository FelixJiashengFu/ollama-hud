"""Independently check offline batch plans against the bundled Lab archive."""

import argparse
import json
import math
import statistics
import subprocess
import tempfile
import zipfile
from collections import Counter
from pathlib import Path

ARCHIVE = Path(__file__).resolve().parents[1] / "docs/benchmarks/windows-lab-v1.zip"
REQUESTS = 100


def verify(study, plan):
    cfg = study["config"]
    expected = {
        (m, w, ctx)
        for m in cfg["models"]
        for w in cfg["workloads"]
        for ctx in cfg["contexts"]
    }
    for group in plan["groups"]:
        key = (group["model"], group["workload"], group["ctx"])
        expected.remove(key)
        rows = [
            r for r in study["records"]
            if (r["model"], r["workload"], r["ctx"]) == key
        ]
        if group["net_saved_ms"] is None:
            assert group["decision"] == "retest", key
            continue
        assert cfg["parallel"] == 1 and len(rows) == 2 * cfg["repeats"], key
        assert all(
            r["status"] == "ok" and r["verified"] and r["quality"]["passed"]
            and not r["limit_reached"] for r in rows
        ), key
        on = {r["pair"]: r for r in rows if r["arm"] == "on"}
        off = {r["pair"]: r for r in rows if r["arm"] == "off"}
        assert on.keys() == off.keys() and len(on) == cfg["repeats"] >= 5, key
        savings = [off[k]["wall_ms"] - r["wall_ms"] for k, r in on.items()]
        setup = [
            r["startup_ms"] + sum(w["wall_ms"] for w in r["observed"]["warmups"])
            for r in on.values()
        ]
        net = REQUESTS * statistics.median(savings) - statistics.median(setup)
        assert math.isclose(group["net_saved_ms"], net, abs_tol=1e-5), key
        if group["decision"] == "on":
            assert net > 0 and REQUESTS * min(savings) > max(setup), key
            assert sum(r["drafts"]["accepted"] for r in on.values()) > 0, key
            assert group["on"]["passed"] == group["on"]["total"] == len(on), key
    assert not expected


def audit(binary):
    decisions, counts, details = Counter(), Counter(), []
    with tempfile.TemporaryDirectory() as tmp, zipfile.ZipFile(ARCHIVE) as files:
        source = Path(tmp) / "study.json"
        for name in files.namelist():
            if not name.startswith(("studies/", "supplement/")) or not name.endswith(".json"):
                continue
            raw = files.read(name)
            study = json.loads(raw)
            if not isinstance(study, dict) or study.get("mode") != "ab":
                continue
            source.write_bytes(raw)
            proc = subprocess.run(
                [binary, "lab", "--plan", source, "--requests", str(REQUESTS)],
                capture_output=True, timeout=30,
            )
            item = {"archive": name, "status": study["status"]}
            details.append(item)
            if study["status"] != "completed":
                assert proc.returncode != 0 and not proc.stdout, name
                counts["incomplete_rejected"] += 1
                item["rejected"] = True
                continue
            assert proc.returncode == 0, (name, proc.stderr.decode())
            plan = json.loads(proc.stdout)
            verify(study, plan)
            counts["completed"] += 1
            counts["requests"] += len(study["records"])
            item["requests"] = len(study["records"])
            item["decisions"] = Counter(g["decision"] for g in plan["groups"])
            decisions.update(item["decisions"])
    assert counts["completed"] and counts["incomplete_rejected"]
    assert set(decisions) == {"on", "off", "retest"}
    return dict(source=ARCHIVE.name, requests_per_task=REQUESTS, start="off",
                counts=counts, decisions=decisions, details=details)


if __name__ == "__main__":
    parser = argparse.ArgumentParser(description=__doc__)
    parser.add_argument("binary", type=Path)
    args = parser.parse_args()
    if not __debug__:
        parser.error("Run the audit with Python assertions enabled")
    print(json.dumps(audit(args.binary.resolve(strict=True)), indent=2))
