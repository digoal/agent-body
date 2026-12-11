import datetime as dt
import importlib.util
import json
import os
import sqlite3
import subprocess
import sys
import tempfile
import unittest
from pathlib import Path

ROOT = Path(__file__).resolve().parents[2]
SCRIPT_PATH = ROOT / "scripts" / "canary_feedback_tally.py"

_SPEC = importlib.util.spec_from_file_location("canary_feedback_tally", SCRIPT_PATH)
assert _SPEC is not None and _SPEC.loader is not None
canary = importlib.util.module_from_spec(_SPEC)
_SPEC.loader.exec_module(canary)


def _run_cli(*args: str, env: dict[str, str] | None = None) -> subprocess.CompletedProcess[str]:
    merged_env = None
    if env is not None:
        merged_env = os.environ.copy()
        merged_env.update(env)
    return subprocess.run(
        [sys.executable, str(SCRIPT_PATH), *args],
        cwd=ROOT,
        capture_output=True,
        text=True,
        env=merged_env,
    )


class CanaryFeedbackTallyTests(unittest.TestCase):
    def test_sanitize_text_redacts_paths_secrets_and_private_ips(self) -> None:
        raw = (
            "Host paths /Users/alice/repo /home/bob/work /root/.agent-body/body.db; "
            "keys sk-proj12345678 ghp_AbCdEfGhIj1234 github_pat_11ABCDEFGH_xyz "
            "AKIA1234567890ABCDEF Bearer eyJhbGciOiJIUzI1NiJ9.token; "
            "ips 10.20.30.40 192.168.1.42 172.16.0.9 172.31.255.1 public 8.8.8.8"
        )
        redacted = canary.sanitize_text(raw)
        for leaked in (
            "/Users/alice",
            "/home/bob",
            "/root/",
            "sk-proj12345678",
            "ghp_AbCdEfGhIj1234",
            "github_pat_11ABCDEFGH_xyz",
            "AKIA1234567890ABCDEF",
            "eyJhbGciOiJIUzI1NiJ9.token",
            "10.20.30.40",
            "192.168.1.42",
            "172.16.0.9",
            "172.31.255.1",
        ):
            self.assertNotIn(leaked, redacted)
        self.assertIn("8.8.8.8", redacted)
        self.assertIn("Bearer [REDACTED_TOKEN]", redacted)

    def test_draft_with_eval_reports_roundtrips_through_tally(self) -> None:
        with tempfile.TemporaryDirectory() as tmp:
            tmp_dir = Path(tmp)
            uncached_rep = tmp_dir / "uncached.json"
            ci_rep = tmp_dir / "cache_inclusive.json"
            uncached_rep.write_text(
                json.dumps(
                    {
                        "track": "cross_session",
                        "token_metric": "uncached",
                        "passed": False,
                        "total_runs": 16,
                        "baseline_success_rate": 1.0,
                        "success_rate": 1.0,
                        "token_reduction_actual": 0.24,
                        "treatment_vs_control": {
                            "uncached_token_reduction_actual": 0.24,
                            "turns_reduction_actual": 0.33,
                            "latency_reduction_actual": 0.15,
                        },
                    }
                ),
                encoding="utf-8",
            )
            ci_rep.write_text(
                json.dumps(
                    {
                        "track": "cross_session",
                        "token_metric": "cache_inclusive",
                        "passed": True,
                        "total_runs": 16,
                        "baseline_success_rate": 1.0,
                        "success_rate": 1.0,
                        "cache_inclusive_token_reduction_actual": 0.45,
                        "treatment_vs_control": {
                            "cache_inclusive_token_reduction_actual": 0.45,
                            "turns_reduction_actual": 0.33,
                            "latency_reduction_actual": 0.15,
                        },
                    }
                ),
                encoding="utf-8",
            )
            draft_file = tmp_dir / "draft.md"
            res = _run_cli(
                "draft",
                "--skip-preflight",
                "--version",
                "v1.2.2",
                "--platform",
                "linux-x86_64",
                "--client",
                "claude-code",
                "--profile",
                "core",
                "--days",
                "7",
                "--workflow",
                "Multi-day refactor in /home/dev/private-proj",
                "--friction",
                "Minor lock friction on 192.168.10.5",
                "--eval-report",
                str(uncached_rep),
                "--eval-report-alt",
                str(ci_rep),
                "--confirm-sanitized",
                "--out",
                str(draft_file),
            )
            self.assertEqual(res.returncode, 0, res.stderr)
            draft_md = draft_file.read_text(encoding="utf-8")
            self.assertNotIn("/home/dev", draft_md)
            self.assertNotIn("192.168.10.5", draft_md)
            self.assertIn("uncached=+24.00% reduction", draft_md)
            self.assertIn("cache_inclusive=+45.00% reduction", draft_md)

            issues = [
                {
                    "number": 101,
                    "title": "[Canary-30D] External tester A",
                    "state": "open",
                    "user": {"login": "ext-dev-a"},
                    "body": draft_md,
                }
            ]
            report = canary.tally_issues(
                issues,
                exclude_authors={"digoal"},
                min_days=5,
                min_testers=3,
                window_end=dt.date(2027, 1, 8),
                as_of=dt.date(2026, 12, 15),
            )
            self.assertEqual(report["qualified_external_testers"], 1)
            self.assertEqual(report["dual_metric_qualified_testers"], 1)
            self.assertEqual(report["verdict"], "IN_PROGRESS")

    def test_tally_excludes_maintainer_dedupes_authors_and_enforces_rules(self) -> None:
        valid_body = (
            "### OS / Architecture\n\nmacos-arm64\n\n"
            "### Agent Body Version / Commit\n\nv1.2.2\n\n"
            "### Primary MCP / CLI Client\n\ncursor\n\n"
            "### MCP Tool Profile Used\n\ncore (default 10 tools)\n\n"
            "### Consecutive / Active Trial Days\n\n6 days\n\n"
            "### Real Workload & Cross-Session Usage Summary\n\nMulti-day Rust service.\n\n"
            "### Optional Quantitative Observations (Dual-Metric Preferred)\n\n_No response_\n\n"
            "### Friction, Bugs, False Positives, or Safety Blocks Encountered\n\nInitial hook setup question.\n\n"
            "### Sanitization Checklist\n\n- [x] I confirm this report contains no secrets.\n"
        )
        issues = [
            # Maintainer excluded (case-insensitive)
            {"number": 1, "user": {"login": "Digoal"}, "body": valid_body},
            # PR skipped
            {"number": 2, "pull_request": {"url": "x"}, "user": {"login": "ext-1"}, "body": valid_body},
            # Valid tester 1 (two submissions should deduplicate to 1)
            {"number": 3, "user": {"login": "ext-alice"}, "body": valid_body},
            {"number": 4, "user": {"login": "ext-alice"}, "body": valid_body.replace("6 days", "8 days")},
            # Incomplete: days < 5
            {"number": 5, "user": {"login": "ext-short"}, "body": valid_body.replace("6 days", "3 days")},
            # Incomplete: missing friction (_No response_) + unchecked privacy
            {
                "number": 6,
                "user": {"login": "ext-bad"},
                "body": valid_body.replace("Initial hook setup question.", "_No response_").replace("- [x]", "- [ ]"),
            },
        ]
        report = canary.tally_issues(
            issues,
            exclude_authors={"digoal"},
            min_days=5,
            min_testers=3,
            window_end=dt.date(2027, 1, 8),
            as_of=dt.date(2026, 12, 20),
        )
        self.assertEqual(report["pull_requests_skipped"], 1)
        self.assertEqual(len(report["excluded_author_issues"]), 1)
        self.assertEqual(report["qualified_external_testers"], 1)
        self.assertEqual(report["unique_external_authors"], 3)
        self.assertEqual(report["testers"][0]["max_days_used"], 8)
        self.assertEqual(report["testers"][0]["issue_numbers"], [3, 4])

        rejected = {d["author"]: d["rejection_reasons"] for d in report["disqualified_external_authors"]}
        self.assertIn("days<5 (got 3)", rejected["ext-short"])
        self.assertIn("missing_friction", rejected["ext-bad"])
        self.assertIn("privacy_unchecked", rejected["ext-bad"])

    def test_verdict_states_and_strict_exit_codes(self) -> None:
        def make_issue(num: int, login: str) -> dict[str, object]:
            return {
                "number": num,
                "user": {"login": login},
                "body": (
                    "### OS / Architecture\n\nlinux-x86_64\n\n"
                    "### Agent Body Version / Commit\n\nv1.2.2\n\n"
                    "### Primary MCP / CLI Client\n\nclaude-code\n\n"
                    "### MCP Tool Profile Used\n\ncore (default 10 tools)\n\n"
                    "### Consecutive / Active Trial Days\n\n5 days\n\n"
                    "### Real Workload & Cross-Session Usage Summary\n\nDaily backend work.\n\n"
                    "### Optional Quantitative Observations (Dual-Metric Preferred)\n\n"
                    "uncached -28%, cache_inclusive -41%\n\n"
                    "### Friction, Bugs, False Positives, or Safety Blocks Encountered\n\nDocs wording unclear.\n\n"
                    "### Sanitization Checklist\n\n- [x] Confirmed\n"
                ),
            }

        with tempfile.TemporaryDirectory() as tmp:
            tmp_dir = Path(tmp)
            two_path = tmp_dir / "two.json"
            three_path = tmp_dir / "three.json"
            two_path.write_text(json.dumps([make_issue(1, "u1"), make_issue(2, "u2")]), encoding="utf-8")
            three_path.write_text(
                json.dumps({"issues": [make_issue(1, "u1"), make_issue(2, "u2"), make_issue(3, "u3")]}),
                encoding="utf-8",
            )

            # IN_PROGRESS (--strict -> 2)
            r_prog = _run_cli(
                "tally",
                "--input",
                str(two_path),
                "--window-end",
                "2027-01-08",
                "--as-of",
                "2026-12-20",
                "--format",
                "json",
                "--strict",
            )
            self.assertEqual(r_prog.returncode, 2)
            self.assertEqual(json.loads(r_prog.stdout)["verdict"], "IN_PROGRESS")

            # PIVOT_REQUIRED (--strict -> 2, markdown output check)
            r_pivot = _run_cli(
                "tally",
                "--input",
                str(two_path),
                "--window-end",
                "2027-01-08",
                "--as-of",
                "2027-01-09",
                "--format",
                "markdown",
                "--strict",
            )
            self.assertEqual(r_pivot.returncode, 2)
            self.assertIn("`PIVOT_REQUIRED`", r_pivot.stdout)
            self.assertIn("`u1`", r_pivot.stdout)

            # GO (--strict -> 0)
            r_go = _run_cli(
                "tally",
                "--input",
                str(three_path),
                "--window-end",
                "2027-01-08",
                "--as-of",
                "2027-01-09",
                "--format",
                "json",
                "--strict",
            )
            self.assertEqual(r_go.returncode, 0, r_go.stderr)
            parsed = json.loads(r_go.stdout)
            self.assertEqual(parsed["verdict"], "GO")
            self.assertEqual(parsed["qualified_external_testers"], 3)
            self.assertEqual(parsed["dual_metric_qualified_testers"], 3)

    def test_draft_appends_readonly_local_db_aggregates_without_leaking_content(self) -> None:
        with tempfile.TemporaryDirectory() as tmp:
            tmp_dir = Path(tmp)
            db_path = tmp_dir / "body.db"
            conn = sqlite3.connect(db_path)
            conn.execute(
                "CREATE TABLE memories (id TEXT PRIMARY KEY, content TEXT, created_at TEXT)"
            )
            conn.execute(
                "CREATE TABLE body_checkpoints (checkpoint_id TEXT PRIMARY KEY, created_at TEXT)"
            )
            conn.execute(
                "INSERT INTO memories VALUES ('m1', 'secret sk-secret1234567890 in /home/alice/private', '2026-12-01T10:00:00Z')"
            )
            conn.execute(
                "INSERT INTO memories VALUES ('m2', 'another secretBearer', '2026-12-10T12:00:00Z')"
            )
            conn.execute(
                "INSERT INTO body_checkpoints VALUES ('cp1', '2026-12-10T13:00:00Z')"
            )
            conn.commit()
            conn.close()

            draft_file = tmp_dir / "draft_db.md"
            res = _run_cli(
                "draft",
                "--skip-preflight",
                "--version",
                "v1.2.4",
                "--platform",
                "linux-x86_64",
                "--client",
                "claude-code",
                "--profile",
                "core",
                "--days",
                "10",
                "--out",
                str(draft_file),
                env={"AGENT_BODY_HOME": str(tmp_dir)},
            )
            self.assertEqual(res.returncode, 0, res.stderr)
            draft_md = draft_file.read_text(encoding="utf-8")
            self.assertIn("Local DB evidence (read-only aggregates):", draft_md)
            self.assertIn("memories=2", draft_md)
            self.assertIn("checkpoints=1", draft_md)
            self.assertIn("span=2026-12-01..2026-12-10", draft_md)
            self.assertNotIn("sk-secret1234567890", draft_md)
            self.assertNotIn("/home/alice/private", draft_md)


if __name__ == "__main__":
    unittest.main()
