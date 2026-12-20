"""Negative controls for the standalone auditor. These do not run a model."""

import unittest

from audit_lab import check_sources, counters, verify_request


class DraftAudit(unittest.TestCase):
    def test_independent_sources_cannot_be_outvoted(self):
        def report(accepted):
            return {"status": "measured", "accepted": accepted, "proposed": 48}

        evidence = {
            "task_log": report(34),
            "metrics_delta": report(34),
            "statistics_delta": report(35),
        }
        check_sources({"status": "ambiguous"}, evidence)
        for a in (34, 35):
            with (
                self.subTest(accepted=a),
                self.assertRaisesRegex(ValueError, "conflicting"),
            ):
                check_sources({"status": "measured", "accepted": a, "generated": 48}, evidence)

    def test_accepted_count_must_match_the_source(self):
        evidence = {"response": {"status": "measured", "accepted": 4, "proposed": 9}}
        with self.assertRaisesRegex(ValueError, "differ from their evidence"):
            check_sources({"status": "measured", "accepted": 5, "generated": 9}, evidence)

    def test_unknown_omits_zeros_and_rates(self):
        for status in ("unavailable", "ambiguous"):
            self.assertEqual(counters({"status": status}), (None, None))
            for field in (
                "accepted",
                "generated",
                "rejected",
                "acceptance",
                "rejection",
                "contribution",
            ):
                with (
                    self.subTest(field=field, status=status),
                    self.assertRaises(ValueError),
                ):
                    counters({"status": status, field: 0})

    def test_zero_proposals_and_full_rejection(self):
        d = {
            "status": "measured",
            "accepted": 0,
            "generated": 0,
            "rejected": 0,
            "acceptance": None,
            "rejection": None,
        }
        self.assertEqual(counters(d), (0, 0))
        with self.assertRaises(ValueError):
            counters(dict(d, acceptance=0))
        rejected = dict(d, generated=9, rejected=9, acceptance=0, rejection=1)
        self.assertEqual(counters(rejected), (0, 9))
        with self.assertRaises(ValueError):
            counters(dict(rejected, rejection=None))

    def test_only_an_exercised_idle_batch_can_prove_zero(self):
        proof = {
            "status": "measured",
            "accepted": 0,
            "proposed": 0,
            "both_idle": True,
            "predicted": [610, 866],
            "batch_output": 256,
            "counters": {"acceptances": [203, 203], "proposals": [1435, 1435], "steps": [50, 50]},
        }
        record = {
            "workload": "free",
            "arm": "on",
            "status": "ok",
            "verified": True,
            "parallel": 2,
            "wall_ms": 1000,
            "drafts": {
                "status": "measured",
                "source": "batch_zero",
                "generated": 0,
                "accepted": 0,
                "rejected": 0,
                "acceptance": None,
                "rejection": None,
            },
        }

        def audit(**edits):
            verify_request(dict(record, draft_evidence={"batch_zero": dict(proof, **edits)}), {})

        audit()
        for change in (
            {"both_idle": False},
            {"batch_output": 255},
            {"counters": dict(proof["counters"], proposals=[0, 0])},
            {"counters": dict(proof["counters"], proposals=[1435, 1436])},
            {"counters": dict(proof["counters"], steps=[50, 0])},
        ):
            with self.subTest(change=change), self.assertRaises(ValueError):
                audit(**change)

    def test_trace_is_not_silently_rescaled(self):
        record = {
            "status": "measured",
            "accepted": 4,
            "generated": 8,
            "rejected": 4,
            "acceptance": 0.5,
            "rejection": 0.5,
            "verification_steps": 2,
            "steps": [{"accepted": 1, "generated": 3}, {"accepted": 3, "generated": 5}],
            "accepted_by_position": [2, 1, 1],
            "accepted_length_histogram": [0, 1, 0, 1],
        }
        self.assertEqual(counters(record), (4, 8))
        for patch in (
            {"accepted_by_position": [1, 2, 1]},
            {"verification_steps": 3},
            {"steps": []},
        ):
            with self.subTest(patch=patch), self.assertRaises(ValueError):
                counters(dict(record, **patch))


if __name__ == "__main__":
    unittest.main()
