"""Check the full locked graph and fail closed on unexpected inputs."""

import hashlib
import unittest
from pathlib import Path

from release_sbom import generate


class ReleaseInventory(unittest.TestCase):
    def setUp(self):
        self.lock = Path("Cargo.lock").read_bytes()
        self.inputs = ("v1.2.3", "example/ownterm", "a" * 40)

    def test_graph(self):
        bom = generate(self.lock, *self.inputs)
        self.assertEqual(bom, generate(self.lock, *self.inputs))
        components = bom["components"]
        refs = {item["bom-ref"] for item in components}
        self.assertEqual(len(refs), len(components))
        self.assertEqual(len(components), self.lock.count(b"[[package]]"))
        refs.add("ownterm")
        self.assertEqual(refs, {item["ref"] for item in bom["dependencies"]})
        for entry in bom["dependencies"]:
            self.assertTrue(set(entry["dependsOn"]) <= refs)
        self.assertEqual(
            bom["metadata"]["properties"][1]["value"],
            hashlib.sha256(self.lock).hexdigest(),
        )

    def test_invalid_inputs(self):
        with self.assertRaises(ValueError):
            generate(self.lock, "master", *self.inputs[1:])
        for bad in (
            self.lock.replace(b'checksum = "', b'checksum = "bad#', 1),
            b'[[package]]\nname="foo"\nversion="1"\nsource="git+https://example.com"',
        ):
            with self.assertRaises(ValueError):
                generate(bad, *self.inputs)


if __name__ == "__main__":
    unittest.main()
