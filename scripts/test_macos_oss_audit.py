"""Portable checks of the macOS guard's negative controls and event parsing."""

import json
import tempfile
import unittest
from pathlib import Path
from unittest.mock import patch

import macos_oss_audit as audit


class AuditTests(unittest.TestCase):
    def test_database_probe_rejects_stale_logs_mutation_and_links(self):
        with tempfile.TemporaryDirectory() as work:
            home = Path(work).resolve()
            db = home / "warp.sqlite"
            db.write_bytes(audit.INVALID_DB)
            evidence = audit.DB_ERROR + audit.DB_FALLBACK
            audit.verify_database_failure(home, db, evidence)
            for log in (
                b"",
                audit.DB_ERROR,
                audit.DB_FALLBACK,
                audit.DB_FALLBACK + audit.DB_ERROR,
            ):
                with self.assertRaises(RuntimeError):
                    audit.verify_database_failure(home, db, log)
            for kind in ("-wal", "-journal", ".pre-migration"):
                sidecar = home / ("warp.sqlite" + kind)
                sidecar.touch()
                with self.assertRaises(RuntimeError):
                    audit.verify_database_failure(home, db, evidence)
                sidecar.unlink()
            db.write_bytes(b"changed")
            with self.assertRaises(RuntimeError):
                audit.verify_database_failure(home, db, evidence)
            other = db.rename(home / "other")
            db.symlink_to(other)
            with self.assertRaises(RuntimeError):
                audit.database_files(home)

    def test_database_probe_restores_only_the_fixture_and_detects_replay(self):
        with tempfile.TemporaryDirectory() as work:
            home = Path(work).resolve()
            db = home / "warp.sqlite"
            stages = []

            def simulate(binary, root, case, tag, idle):
                self.assertEqual(root, home)
                self.assertEqual(case, "quit")
                stages.append(tag)
                log = root / "Library/Logs/warp-cli/ownterm-tui.log"
                log.parent.mkdir(parents=True, exist_ok=True)
                self.assertFalse(log.exists())
                if tag == "db_baseline":
                    conn = audit.sqlite3.connect(db)
                    conn.execute("CREATE TABLE healthy(id INTEGER)")
                    conn.close()
                    log.write_bytes(b"normal")
                elif tag == "db_restored":
                    self.assertTrue(db.read_bytes().startswith(b"SQLite format 3"))
                    log.write_bytes(b"normal")
                else:
                    log.write_bytes(audit.DB_ERROR + audit.DB_FALLBACK)

            with patch.object(audit, "tui", simulate):
                audit.exercise_database(simulate, None, home, "db", 1)
            self.assertEqual(
                stages, ["db_baseline", "db_invalid", "db_retry", "db_restored"]
            )
            self.assertEqual((home / "rejected.db").read_bytes(), audit.INVALID_DB)

    def test_power_events_require_delivery_and_no_hosted_callbacks(self):
        sleep = b"System is going to sleep..."
        wake = b"System has returned from sleep"
        step = b"Test step 'Deliver AppKit sleep and wake without starting cloud handoff' succeeded."
        success = sleep + wake + step
        audit.verify_power_events(success)
        for log in (
            b"",
            sleep + wake,
            wake + sleep + step,
            sleep + success,
            success + wake,
            success + b"auto handoff: skipping",
            success + b"Hosted authentication is disabled",
        ):
            with self.assertRaises(RuntimeError):
                audit.verify_power_events(log)

    def test_recovery_requires_matching_crash_and_unique_profiles(self):
        audit.validate_cases(audit.CASES)
        for restart, crash in audit.RESTARTS.items():
            audit.validate_cases([crash, restart])
            for cases in ([restart], [restart, crash], [crash, crash, restart]):
                with self.assertRaises(ValueError):
                    audit.validate_cases(cases)
            home = Path("/tmp/mock-home")
            self.assertEqual(
                audit.environment(home, restart), audit.environment(home, crash)
            )
            self.assertIn("SENTRY_DSN", audit.environment(home, restart))

    def test_crash_requires_observed_matching_signal(self):
        for case, expected in audit.CRASH_SIGNALS.items():
            audit.verify_signal(case, int(expected))
            audit.verify_signal(case, expected.name[3:].lower())
            audit.verify_signal(case, str(int(expected)))
            for actual in (0, 1, 128 + int(expected), "", "term", "bogus"):
                with self.assertRaises(RuntimeError):
                    audit.verify_signal(case, actual)

    def events(self):
        for name in ("before", "after"):
            for kind, destination in (
                ("ip", "remote:*:29995"),
                ("ip", "remote:*:29996"),
                ("dns", audit.DNS),
            ):
                yield json.dumps(
                    {
                        "eventMessage": f"Sandbox: Python(1001) deny(1) network-outbound {destination}\ntoken-{name}-{kind}"
                    }
                )

    def test_controls_require_all_destinations_before_and_after(self):
        counts = audit.events(self.events(), "token")
        self.assertEqual(audit.validate(counts, {"before", "after"}), [])
        for record in counts:
            truncated = counts.copy()
            del truncated[record]
            with self.assertRaises(RuntimeError):
                audit.validate(truncated, {"before", "after"})

    def test_two_partial_controls_never_make_a_complete_one(self):
        rows = list(self.events())[3:]
        split = [
            row.replace("-after-", f"-after_{1 if i else 2}-")
            for i, row in enumerate(rows)
        ]
        counts = audit.events(split, "token")
        for attempt in (1, 2):
            with self.assertRaises(RuntimeError):
                audit.validate(counts, {f"after_{attempt}"}, {"after_1", "after_2"})
        counts.update(audit.events(rows, "token"))
        counts["after_1", "ip", "probe", "7777"] = 1
        counts["gui_quit", "ip", "ownterm", "29995"] = 1
        unexpected = audit.validate(counts, {"after"}, {"after_1", "after_2"})
        self.assertEqual({row["port"] for row in unexpected}, {"7777", "29995"})

    def test_attempts_are_attributed_even_on_the_same_port(self):
        records = [
            *self.events(),
            json.dumps(
                {
                    "eventMessage": "Sandbox: ownterm-tui(1002) deny(1) network-outbound remote:*:29995\ntoken-tui_restart-ip"
                }
            ),
        ]
        unexpected = audit.validate(audit.events(records, "token"), {"before", "after"})
        self.assertEqual(
            unexpected,
            [
                {
                    "case": "tui_restart",
                    "process": "ownterm-tui",
                    "port": "29995",
                    "kind": "ip",
                    "records": 1,
                }
            ],
        )

    def test_explicit_activity_cannot_hide_background_traffic(self):
        counts = {
            ("explicit", "ip", "ownterm-tui", "29997"): 1,
            ("command", "ip", "zsh", "29998"): 1,
            ("gui_legacy", "ip", "ownterm", "29997"): 1,
        }
        for extra in (
            ("command", "ip", "ownterm", "29998"),
            ("explicit", "dns", "ownterm-tui", "-"),
        ):
            with self.assertRaises(RuntimeError):
                audit.verify_explicit({**counts, extra: 1})
        audit.verify_explicit(counts)
        self.assertEqual(list(counts), [("gui_legacy", "ip", "ownterm", "29997")])

    def test_allowed_catalog_exception_is_single_port_and_opt_in(self):
        self.assertNotIn("allow network-outbound", audit.guard("name")[-1])
        self.assertIn('remote ip "localhost:43001"', audit.guard("name", 43001)[-1])
        for port in (0, -1, 65536, "*"):
            with self.assertRaises(ValueError):
                audit.guard("name", port)

    def test_unknown_record_is_an_error(self):
        with self.assertRaises(RuntimeError):
            audit.events(
                [json.dumps({"eventMessage": "token network-outbound unrecognized"})],
                "token",
            )

    def test_project_requires_both_markers_and_no_server_start(self):
        with tempfile.TemporaryDirectory() as work:
            home = Path(work).resolve()
            self.assertFalse(audit.project_ready(home))
            (home / "resumed").write_text("resumed\n")
            (home / "root").write_text(str(home / "project"))
            self.assertFalse(audit.project_ready(home))
            (home / "root").write_text(str(home / "repository") + "\n")
            self.assertTrue(audit.project_ready(home))
            (home / "unexpected").touch()
            with self.assertRaisesRegex(RuntimeError, "unapproved"):
                audit.project_ready(home)

    def test_project_inherits_all_network_tripwires(self):
        env = audit.environment(Path("/tmp/fixture"), "project")
        for key, value in (audit.SYNTHETIC | audit.EXPIRED | audit.SERVERS).items():
            self.assertEqual(env[key], value)

    def test_profile_is_synthetic(self):
        with (
            tempfile.TemporaryDirectory() as work,
            patch.dict(
                "os.environ", {"SSH_AUTH_SOCK": "private", "OPENAI_API_KEY": "private"}
            ),
        ):
            home = Path(work) / "test"
            audit.profile(home, "legacy")
            self.assertTrue((home / ".ownterm/session-model").is_file())
            for case in audit.CASES:
                env = audit.environment(home, case)
                self.assertNotIn("private", env.values())
                self.assertEqual(env["HOME"], env["CFFIXED_USER_HOME"])
                self.assertEqual(env["HOME"], str(home))
                self.assertNotIn("OWNTERM_LOCAL_ONLY", env)


if __name__ == "__main__":
    unittest.main()
