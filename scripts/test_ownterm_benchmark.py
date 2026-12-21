"""Synthetic fixtures only. No desktop, process timing or real GPU needed."""

import copy
import hashlib
import json
import platform
import subprocess
import tempfile
import unittest
from contextlib import contextmanager
from pathlib import Path
from types import SimpleNamespace
from unittest.mock import patch

import ownterm_benchmark as bench
import ownterm_x11 as x11


def setup():
    settings = dict.fromkeys(bench.FIELDS, "fixture")
    settings.update(
        shell="/bin/bash fixture",
        os=platform.platform(),
        resolution="1920 1080",
        layout={
            "splits": [["ctrl+shift+d"]] * 9,
            "scroll": "Prior",
            "find": "ctrl+shift+f",
            "targets": {
                label: [[], "after"] for label in ("key", "bulk", "scroll", "search")
            },
        },
    )
    return settings


def document():
    samples = {
        mode: [dict.fromkeys(bench.METRICS, index + 1) for index in range(30)]
        for mode in bench.MODES
    }
    return {
        "schema": 1,
        "setup": setup(),
        "version": "fixture",
        "source": "fixture",
        "corpus_sha256": "a" * 64,
        "driver_sha256": "b" * 64,
        "binary_sha256": "c" * 64,
        "samples": samples,
    }


class BenchTests(unittest.TestCase):
    def test_known_median_and_nearest_rank_p95(self):
        data = document()
        self.assertEqual(
            bench.summary(data["samples"]["cold"][::-1], "scroll_ms"), (15.5, 29)
        )
        self.assertEqual(bench.report(data, data)[1], [])

    def test_slow_tail_only_and_strict_threshold(self):
        data = document()
        after = copy.deepcopy(data)
        for row in after["samples"]["warm"][-2:]:
            row["search_ms"] = 100
        report, issues = bench.report(after, data)
        self.assertEqual(issues, ["warm/search_ms"])
        self.assertIn("fixture", report)
        self.assertFalse(bench.change(100, 110)[1])
        self.assertTrue(bench.change(100, 110.001)[1])
        self.assertTrue(bench.change(0, 0.1)[1])
        self.assertFalse(bench.change(0, 0)[1])

    def test_reject_cross_machine_or_invalid_series(self):
        for mutation in [
            lambda d: d["setup"].update(machine="another"),
            lambda d: d["samples"]["cold"].pop(),
            lambda d: d["samples"]["cold"][0].update(key_pixel_ms=float("nan")),
            lambda d: d["samples"]["warm"][0].update(gpu_pct=101),
            lambda d: d["samples"]["warm"][0].pop("ten_cpu_pct"),
            lambda d: d.update(source="measured"),
            lambda d: d.update(corpus_sha256="d" * 64),
            lambda d: d.update(driver_sha256="d" * 64),
        ]:
            data = document()
            mutation(data)
            with self.assertRaises(ValueError):
                bench.report(data, document())

    def test_corpus(self):
        data = b"".join(bench.corpus())
        self.assertEqual(data.count(b"OWNTERM_NEEDLE"), 1)
        self.assertEqual(data.count(b"\n"), 100001)
        self.assertEqual(
            hashlib.sha256(data).hexdigest(),
            "c92eaff354eb0232046f7c55d84416ea1adedd46808bc2ecedf5fd38c67a45fd",
        )

    def test_collection_order_and_clean_homes(self):
        with tempfile.TemporaryDirectory() as work:
            root = Path(work)
            config = root / "setup.json"
            config.write_text(json.dumps(setup()))
            args = SimpleNamespace(
                binary=config,
                driver=config,
                setup=config,
                output=root / "report.json",
                version="fixture",
            )
            called, homes = [], set()

            def fake(command, **kwargs):
                called.append(command[-2])
                homes.add(kwargs["cwd"])
                self.assertEqual(kwargs["env"]["HOME"], str(kwargs["cwd"]))
                self.assertNotIn("OWNTERM_API_KEY", kwargs["env"])
                return subprocess.CompletedProcess(
                    command, 0, json.dumps(dict.fromkeys(bench.METRICS, 1)), ""
                )

            with (
                patch.object(bench.subprocess, "run", side_effect=fake),
                patch("builtins.print"),
            ):
                bench.collect(args)
            self.assertEqual(called, ["cold", "warm", "warm", "cold"] * 15)
            self.assertEqual(len(homes), 60)
            bench.validate(json.loads(args.output.read_text()))
            with self.assertRaises(ValueError):
                bench.collect(args)

    def test_driver_validates_visual_transitions_and_primes_warm_only(self):
        @contextmanager
        def fake_launch(*args):
            launches.append(True)
            yield SimpleNamespace(pid=12), "123", 8

        for mode, count in (("cold", 1), ("warm", 2)):
            launches = []
            with (
                patch.object(x11.sys, "platform", "linux"),
                patch.object(x11, "validate_layout"),
                patch.object(x11, "launch", fake_launch),
                patch.object(x11, "frame", return_value="before") as frame,
                patch.object(x11, "wait_frame") as wait,
                patch.object(x11.time, "sleep"),
                patch.object(
                    x11,
                    "xdo",
                    side_effect=lambda *a: (
                        "1920 1080" if a[0] == "getdisplaygeometry" else "123"
                    ),
                ),
                patch.object(
                    x11,
                    "idle",
                    return_value={"idle_cpu_pct": 0, "gpu_pct": 1, "rss_mib": 2},
                ),
            ):
                sample = x11.measure("binary", "bulk", mode, setup())
                bench.validate_sample(sample)
                self.assertEqual(len(launches), count)
                self.assertEqual(
                    [call.args[0] for call in wait.call_args_list],
                    ["key", "bulk", "scroll", "find", "prefix", "search", "ten"],
                )
                frame.return_value = "after"
                with self.assertRaisesRegex(RuntimeError, "visible before trigger"):
                    x11.measure("binary", "bulk", mode, setup())


if __name__ == "__main__":
    unittest.main()
