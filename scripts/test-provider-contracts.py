"""Offline checks for coverage, isolation and evidence in the versioned report."""
import importlib.util
from pathlib import Path
import subprocess
import unittest
from unittest.mock import patch

spec = importlib.util.spec_from_file_location("contracts", Path(__file__).with_name("provider-contracts.py"))
contracts = importlib.util.module_from_spec(spec)
spec.loader.exec_module(contracts)


class ContractTests(unittest.TestCase):
    def test_matrix_records_every_preset_exactly_once(self):
        rows = [line.strip("|").split("|") for line in contracts.MATRIX.read_text().splitlines()
                if line.startswith("| `")]
        names = [row[0].strip(" `") for row in rows]
        self.assertEqual(names, list(contracts.presets()))
        for name, row in zip(names, rows):
            self.assertEqual(len(row), 9)
            self.assertIn(f"mock-{name}-a", row[1])
            self.assertEqual(row[3].strip(), "simulado")
            for status in row[4:]:
                self.assertIn(status.strip(), {"simulado", "pendiente"})
            if name not in {"compatible", "anthropic", "openai-responses"}:
                self.assertTrue(all(cell.strip() == "pendiente" for cell in row[4:]))

    def test_zero_tests_does_not_count_as_evidence(self):
        empty = subprocess.CompletedProcess([], 0, stdout="test result: ok. 0 passed", stderr="")
        with patch.object(contracts.subprocess, "run", return_value=empty):
            with self.assertRaisesRegex(RuntimeError, "incomplete adapter tests"):
                contracts.adapter("unused", contracts.CHAT)

    def test_child_does_not_inherit_credentials_or_proxy(self):
        with patch.dict(contracts.os.environ, {"OPENAI_API_KEY": "synthetic",
                                              "HTTPS_PROXY": "unreachable",
                                              "OWNTERM_BASE_URL": "unreachable"}):
            env = contracts.isolated(Path("/tmp/example"))
        self.assertEqual(env["OWNTERM_LOCAL_ONLY"], "1")
        self.assertEqual(env["NO_PROXY"], "*")
        self.assertFalse({"OPENAI_API_KEY", "HTTPS_PROXY", "OWNTERM_BASE_URL"} & env.keys())

    def test_message_and_azure_credentials_are_exclusive(self):
        oauth = contracts.auth("anthropic", contracts.MESSAGES, "sk-ant-oat-synthetic")
        self.assertIn("authorization", oauth)
        self.assertIn("anthropic-beta", oauth)
        self.assertNotIn("x-api-key", oauth)
        self.assertEqual(contracts.auth("azure", contracts.CHAT, "fixture"), {"api-key": "fixture"})


if __name__ == "__main__":
    unittest.main()
