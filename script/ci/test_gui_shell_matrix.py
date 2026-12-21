"""Regression tests for the shell runner without starting an application."""

import subprocess
import tempfile
import unittest
from pathlib import Path
from unittest.mock import patch

import gui_shell_matrix as matrix


class TestShellMatrix(unittest.TestCase):
    def test_driver_success_requires_a_step_and_tags(self):
        with tempfile.TemporaryDirectory() as work:
            tags = Path(work) / "tags.json"
            step = b"Test step 'Run echo' succeeded."
            self.assertEqual(matrix.outcome(0, step, tags), "incomplete")
            tags.write_text("{}")
            self.assertEqual(matrix.outcome(0, b"", tags), "incomplete")
            self.assertEqual(matrix.outcome(0, b"Skipping test ...", tags), "skipped")
            self.assertEqual(
                matrix.outcome(0, step + b" canceled, running on_finish", tags),
                "canceled",
            )
            self.assertEqual(matrix.outcome(127, step, tags), "failed")
            self.assertEqual(matrix.outcome(0, step, tags), "passed")

    def test_multiline_steps_count_once(self):
        output = b"Test step 'cat <<EOF\ntext\nEOF' succeeded after 2 attempts.\nTest step 'echo' succeeded."
        self.assertEqual(len(matrix.SUCCESS_STEP.findall(output)), 2)

    def test_shell_override_and_environment_isolation(self):
        captured = []

        def check(command, **kwargs):
            self.assertEqual(command[0], "/usr/bin/sandbox-exec")
            self.assertIn("deny network-outbound", command[2])
            env = kwargs["env"]
            self.assertEqual(env["WARP_SHELL_PATH"], "/bin/bash")
            self.assertEqual(env["SHELL"], "/bin/bash")
            self.assertEqual(kwargs["cwd"], env["HOME"])
            self.assertNotIn("OWNTERM_API_KEY", env)
            self.assertNotIn("SSH_AUTH_SOCK", env)
            captured.append(Path(env["HOME"]))
            Path(env["RUNTIME_TAGS_OUTPUT_FILE"]).write_text("{}")
            return subprocess.CompletedProcess(
                command, 0, stdout=b"Test step 'Wait for bootstrapping' succeeded."
            )

        with (
            patch.dict(
                "os.environ", {"OWNTERM_API_KEY": "fixture", "SSH_AUTH_SOCK": "fixture"}
            ),
            patch.object(matrix.subprocess, "run", side_effect=check),
        ):
            for _ in range(2):
                result = matrix.run(
                    Path("/integration"), Path("/bin/bash"), "test_single_command"
                )
                self.assertEqual(result["status"], "passed")
        self.assertNotEqual(*captured)
        self.assertFalse(any(path.exists() for path in captured))

    def test_case_names_are_registered(self):
        source = (
            Path(__file__).resolve().parents[2]
            / "crates/integration/src/bin/integration.rs"
        ).read_text()
        for cases in [*matrix.CASES.values(), *matrix.SPECIAL.values()]:
            for case in cases:
                self.assertIn(f"register_test!({case});", source)


if __name__ == "__main__":
    unittest.main()
