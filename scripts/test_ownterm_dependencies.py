import os
import tomllib
import unittest
from pathlib import Path
from unittest.mock import patch

import ownterm_dependencies as deps


class TestDependencies(unittest.TestCase):
    def test_time_dependencies_use_the_maintained_implementations(self):
        packages = tomllib.loads((deps.ROOT / "Cargo.lock").read_text())["package"]
        adapters = [p for p in packages if p["name"] == "chrono"]
        self.assertEqual(len(adapters), 1)
        self.assertNotIn("source", adapters[0])
        self.assertEqual(adapters[0]["dependencies"], ["sad-chrono"])
        names = {p["name"] for p in packages}
        self.assertNotIn("humantime", names)
        self.assertIn("awhile", names)

    def test_graph_keeps_repeated_edges_and_features(self):
        node = "firebase v0.1.0 (crates/firebase)"
        graph = deps.summarize(
            [
                "0|warp v1|default,tui",
                "1|auth v1|",
                f"2|firebase v0.1.0 ({deps.ROOT}/crates/firebase)|a",
                "1|auth v2|",
                f"2|firebase v0.1.0 ({deps.ROOT}/crates/firebase)|b (*)",
                f"1|firebase v0.1.0 ({deps.ROOT}/crates/firebase)|a (*)",
            ]
        )
        self.assertEqual(graph["package_count"], 4)
        self.assertEqual(graph["direct_count"], 3)
        self.assertEqual(graph["edge_count"], 5)
        self.assertEqual(graph["packages"][node]["features"], ["a", "b"])
        self.assertEqual(graph["review"][node]["path"], ["warp v1", node])
        self.assertEqual(
            graph["review"][node]["parents"], ["auth v1", "auth v2", "warp v1"]
        )

    def test_rejects_malformed_tree(self):
        for tree in ([], ["0|a|", "2|b|"], ["0|a|", "0|b|"]):
            with self.assertRaises(ValueError):
                deps.summarize(tree)

    def test_deltas_require_matching_build(self):
        before = {
            "binary": "ownterm",
            "target": "mac",
            "packages": {"a": {}, "b": {}},
            "edge_count": 1,
            "release_build": {"elapsed_seconds": 12.3, "size_bytes": 50},
        }
        after = {
            **before,
            "packages": {"a": {}},
            "edge_count": 0,
            "release_build": {"elapsed_seconds": 11.8, "size_bytes": 25},
        }
        self.assertEqual(
            deps.compare(before, after),
            {
                "packages_removed": ["b"],
                "packages_added": [],
                "edge_count": -1,
                "elapsed_seconds": -0.5,
                "size_bytes": -25,
            },
        )
        with self.assertRaises(ValueError):
            deps.compare(before, {**after, "target": "windows"})
        del after["release_build"]
        with self.assertRaises(ValueError):
            deps.compare(before, after)

    def test_measure_never_uses_workspace_target(self):
        target = deps.TARGETS[0]
        paths = []

        def fake_build(command, *, env, **kwargs):
            self.assertIn("--frozen", command)
            self.assertIn("--release", command)
            self.assertIn("warp_tui", command)
            path = Path(env["CARGO_TARGET_DIR"])
            self.assertFalse(path.is_relative_to(deps.ROOT / "target"))
            self.assertEqual(path, Path(env["CARGO_BUILD_BUILD_DIR"]))
            self.assertEqual(env["CARGO_PROFILE_RELEASE_DEBUG"], "0")
            paths.append(path)

        with (
            patch.dict(os.environ, {"CARGO_TARGET_DIR": str(deps.ROOT / "target")}),
            patch.object(deps.subprocess, "run", side_effect=fake_build),
            patch.object(deps, "inspect", return_value={"size_bytes": 12}),
        ):
            for _ in range(2):
                self.assertEqual(deps.measure("ownterm-tui", target)["size_bytes"], 12)
        self.assertNotEqual(*paths)
        self.assertFalse(any(path.exists() for path in paths))


if __name__ == "__main__":
    unittest.main()
