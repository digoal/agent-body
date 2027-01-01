import hashlib
import importlib.util
import json
import os
import re
import sqlite3
import struct
import subprocess
import sys
import tempfile
import unittest
import urllib.request
from pathlib import Path
from unittest import mock

ROOT = Path(__file__).resolve().parents[2]


def run_script(name: str, *args: str) -> subprocess.CompletedProcess[str]:
    return subprocess.run(
        [sys.executable, str(ROOT / "scripts" / name), *args],
        cwd=ROOT,
        capture_output=True,
        text=True,
    )


class RealTaskEvalTests(unittest.TestCase):
    def test_full_matrix_is_required(self) -> None:
        tasks = json.loads((ROOT / "tests/real_tasks/tasks.json").read_text(encoding="utf-8"))
        with tempfile.TemporaryDirectory() as tmp:
            runs = Path(tmp)
            for task in tasks:
                for model in ("model-a", "model-b"):
                    for client in ("client-a", "client-b"):
                        for repeat in (1, 2, 3):
                            record = {
                                "run_id": f"{task['id']}-{model}-{client}-{repeat}",
                                "task_id": task["id"],
                                "model": model,
                                "client": client,
                                "repeat": repeat,
                                "success": True,
                                "tokens": 100,
                                "disk_bytes": 0,
                                "corrections": 0,
                                "rework": 0,
                                "rollback": 0,
                                "latency_ms": 10,
                            }
                            (runs / f"{record['run_id']}.json").write_text(json.dumps(record), encoding="utf-8")
            args = (
                "report",
                "--runs-dir", tmp,
                "--tasks", "20",
                "--models", "2",
                "--clients", "2",
                "--repeat", "3",
            )
            complete = run_script("real_task_eval.py", *args)
            self.assertEqual(complete.returncode, 0, complete.stderr)
            self.assertTrue(json.loads(complete.stdout)["coverage_ok"])

            improved = run_script("real_task_eval.py", *args, "--baseline-tokens-median", "200")
            self.assertEqual(improved.returncode, 0, improved.stderr)
            self.assertTrue(json.loads(improved.stdout)["token_target_met"])
            regressed = run_script("real_task_eval.py", *args, "--baseline-tokens-median", "100")
            self.assertEqual(regressed.returncode, 1, regressed.stdout + regressed.stderr)
            self.assertIn("median token usage", regressed.stderr)

            next(runs.glob("*.json")).unlink()
            incomplete = run_script("real_task_eval.py", *args)
            self.assertEqual(incomplete.returncode, 2, incomplete.stdout + incomplete.stderr)
            self.assertIn("incomplete real-task coverage", incomplete.stderr)

    def test_paired_control_vs_treatment_evaluation(self) -> None:
        tasks = json.loads((ROOT / "tests/real_tasks/tasks.json").read_text(encoding="utf-8"))
        subset = tasks[:2]
        with tempfile.TemporaryDirectory() as tmp:
            manifest = Path(tmp) / "tasks.json"
            manifest.write_text(json.dumps(subset), encoding="utf-8")
            runs_dir = Path(tmp) / "runs"

            for task in subset:
                for arm, tokens, ok in (("control", 1000, True), ("treatment", 650, True)):
                    rec = run_script(
                        "real_task_eval.py",
                        "record",
                        "--runs-dir", str(runs_dir),
                        "--task-manifest", str(manifest),
                        "--arm", arm,
                        "--task-id", task["id"],
                        "--model", "model-a",
                        "--client", "client-a",
                        "--repeat", "1",
                        "--success" if ok else "--no-success",
                        "--tokens", str(tokens),
                        "--latency-ms", "120",
                    )
                    self.assertEqual(rec.returncode, 0, rec.stderr)

            base_args = (
                "report",
                "--runs-dir", str(runs_dir),
                "--task-manifest", str(manifest),
                "--tasks", "2",
                "--models", "1",
                "--clients", "1",
                "--repeat", "1",
                "--paired",
            )
            passed = run_script("real_task_eval.py", *base_args)
            self.assertEqual(passed.returncode, 0, passed.stdout + passed.stderr)
            payload = json.loads(passed.stdout)
            self.assertTrue(payload["paired_mode"])
            self.assertTrue(payload["passed"])
            self.assertEqual(payload["claim_scope"], "paired control vs treatment canary")
            self.assertEqual(payload["arms"]["control"]["tokens_median"], 1000.0)
            self.assertEqual(payload["arms"]["treatment"]["tokens_median"], 650.0)
            self.assertAlmostEqual(payload["token_reduction_actual"], 0.35, places=4)

            # Fails when target reduction cannot be met
            too_strict = run_script("real_task_eval.py", *base_args, "--token-reduction-target", "0.50")
            self.assertEqual(too_strict.returncode, 1, too_strict.stdout + too_strict.stderr)
            self.assertFalse(json.loads(too_strict.stdout)["passed"])

            # Fails with exit code 2 when control arm is incomplete under --paired
            for p in runs_dir.glob("control-*.json"):
                p.unlink()
                break
            missing_ctrl = run_script("real_task_eval.py", *base_args)
            self.assertEqual(missing_ctrl.returncode, 2, missing_ctrl.stdout + missing_ctrl.stderr)
            self.assertFalse(json.loads(missing_ctrl.stdout)["coverage_ok"])

    def test_real_tasks_manifest_is_mostly_external(self) -> None:
        import re

        tasks = json.loads((ROOT / "tests/real_tasks/tasks.json").read_text(encoding="utf-8"))
        self.assertEqual(len(tasks), 20)
        self.assertEqual(len({t["id"] for t in tasks}), 20)
        self.assertGreaterEqual(len({t["category"] for t in tasks}), 4)
        self_ref_pat = re.compile(
            r"(agent[-\s_]?body|Agent\s*本体|body_[a-z_]+|\bSPI\b|build\.rs|M0|core10|MemoryRecord|首轮复盘|MCP\s*tools/call|协作锁|Web\s*写端点|release\s*benchmark|verify_release|AGENT_BODY_REQUIRE|verify-ci|canonical\s*event\s*log|systemd)",
            re.I,
        )
        self_ref = [
            t["id"]
            for t in tasks
            if self_ref_pat.search(f"{t.get('prompt', '')} {t.get('acceptance', '')}")
        ]
        self.assertLessEqual(len(self_ref), 3, f"too many self-referential tasks: {self_ref}")

    def test_dual_track_cold_start_and_long_horizon_gates(self) -> None:
        tasks = json.loads((ROOT / "tests/real_tasks/tasks.json").read_text(encoding="utf-8"))
        subset = tasks[:2]

        def run_case(ctrl_tok: int, treat_tok: int, treat_ok: bool, extra_args: tuple[str, ...]) -> tuple[int, dict, str]:
            with tempfile.TemporaryDirectory() as tmp:
                manifest = Path(tmp) / "tasks.json"
                manifest.write_text(json.dumps(subset), encoding="utf-8")
                runs_dir = Path(tmp) / "runs"
                for task in subset:
                    for arm, tokens, ok in (("control", ctrl_tok, True), ("treatment", treat_tok, treat_ok)):
                        rec = run_script(
                            "real_task_eval.py",
                            "record",
                            "--runs-dir", str(runs_dir),
                            "--task-manifest", str(manifest),
                            "--arm", arm,
                            "--task-id", task["id"],
                            "--model", "model-a",
                            "--client", "client-a",
                            "--repeat", "1",
                            "--success" if ok else "--no-success",
                            "--tokens", str(tokens),
                            "--latency-ms", "100",
                        )
                        self.assertEqual(rec.returncode, 0, rec.stderr)
                proc = run_script(
                    "real_task_eval.py",
                    "report",
                    "--runs-dir", str(runs_dir),
                    "--task-manifest", str(manifest),
                    "--tasks", "2",
                    "--models", "1",
                    "--clients", "1",
                    "--repeat", "1",
                    "--paired",
                    *extra_args,
                )
                return proc.returncode, json.loads(proc.stdout), proc.stderr

        rc_cold_ok, cold_ok, _ = run_case(1000, 1034, True, ("--track", "cold_start"))
        self.assertEqual(rc_cold_ok, 0)
        self.assertTrue(cold_ok["passed"])
        self.assertTrue(cold_ok["overhead_guard_met"])
        self.assertIn("NOT a >=30% reduction claim", cold_ok["claim_scope"])

        rc_cold_boundary, cold_boundary, _ = run_case(1000, 1050, True, ("--track", "cold_start"))
        self.assertEqual(rc_cold_boundary, 0)
        self.assertTrue(cold_boundary["passed"])

        rc_cold_fail, cold_fail, cold_fail_err = run_case(1000, 1080, True, ("--track", "cold_start"))
        self.assertEqual(rc_cold_fail, 1)
        self.assertFalse(cold_fail["passed"])
        self.assertFalse(cold_fail["overhead_guard_met"])
        self.assertIn("overhead guard", cold_fail_err)

        rc_cold_sr_fail, cold_sr_fail, _ = run_case(1000, 1010, False, ("--track", "cold_start"))
        self.assertEqual(rc_cold_sr_fail, 1)
        self.assertFalse(cold_sr_fail["passed"])
        self.assertFalse(cold_sr_fail["success_rate_non_inferior"])

        rc_lh_ok, lh_ok, _ = run_case(1000, 650, True, ("--track", "long_horizon"))
        self.assertEqual(rc_lh_ok, 0)
        self.assertTrue(lh_ok["passed"])
        self.assertEqual(lh_ok["claim_scope"], "paired long-horizon/high-noise reduction benchmark")

        rc_lh_fail, lh_fail, _ = run_case(1000, 850, True, ("--track", "long_horizon"))
        self.assertEqual(rc_lh_fail, 1)
        self.assertFalse(lh_fail["passed"])

        rc_cs_ok, cs_ok, _ = run_case(1000, 680, True, ("--track", "cross_session"))
        self.assertEqual(rc_cs_ok, 0)
        self.assertTrue(cs_ok["passed"])
        self.assertEqual(cs_ok["claim_scope"], "paired cross-session continuity & warm-memory reduction benchmark")

        rc_cs_fail, cs_fail, _ = run_case(1000, 850, True, ("--track", "cross_session"))
        self.assertEqual(rc_cs_fail, 1)
        self.assertFalse(cs_fail["passed"])

    def test_track2_long_horizon_manifest_is_external(self) -> None:
        import re

        tasks = json.loads((ROOT / "tests/real_tasks/track2_long_horizon.json").read_text(encoding="utf-8"))
        self.assertEqual([t["id"] for t in tasks], ["lh-01", "lh-02", "lh-03", "lh-04"])
        self_ref_pat = re.compile(
            r"(agent[-\s_]?body|Agent\s*本体|body_[a-z_]+|\bSPI\b|build\.rs|M0|core10|MemoryRecord|首轮复盘|MCP\s*tools/call|协作锁|Web\s*写端点|release\s*benchmark|verify_release|AGENT_BODY_REQUIRE|verify-ci|canonical\s*event\s*log|systemd)",
            re.I,
        )
        self_ref = [
            t["id"]
            for t in tasks
            if self_ref_pat.search(f"{t.get('prompt', '')} {t.get('acceptance', '')}")
        ]
        self.assertEqual(self_ref, [], f"unexpected self-referential Track 2 tasks: {self_ref}")

    def test_track3_cross_session_manifest_is_external(self) -> None:
        import re

        tasks = json.loads((ROOT / "tests/real_tasks/track3_cross_session.json").read_text(encoding="utf-8"))
        self.assertEqual([t["id"] for t in tasks], ["cs-01", "cs-02", "cs-03", "cs-04"])
        self_ref_pat = re.compile(
            r"(agent[-\s_]?body|Agent\s*本体|body_[a-z_]+|\bSPI\b|build\.rs|M0|core10|MemoryRecord|首轮复盘|MCP\s*tools/call|协作锁|Web\s*写端点|release\s*benchmark|verify_release|AGENT_BODY_REQUIRE|verify-ci|canonical\s*event\s*log|systemd)",
            re.I,
        )
        self_ref = [
            t["id"]
            for t in tasks
            if self_ref_pat.search(f"{t.get('prompt', '')} {t.get('acceptance', '')}")
        ]
        self.assertEqual(self_ref, [], f"unexpected self-referential Track 3 tasks: {self_ref}")

    def test_dual_metric_cache_inclusive_and_workflow_telemetry(self) -> None:
        tasks = json.loads((ROOT / "tests/real_tasks/track3_cross_session.json").read_text(encoding="utf-8"))
        subset = tasks[:2]
        with tempfile.TemporaryDirectory() as tmp:
            manifest = Path(tmp) / "tasks.json"
            manifest.write_text(json.dumps(subset), encoding="utf-8")
            runs_dir = Path(tmp) / "runs"

            # Reject negative optional telemetry values
            bad_rec = run_script(
                "real_task_eval.py",
                "record",
                "--runs-dir", str(runs_dir),
                "--task-manifest", str(manifest),
                "--arm", "control",
                "--task-id", subset[0]["id"],
                "--model", "model-a",
                "--client", "client-a",
                "--repeat", "1",
                "--success",
                "--tokens", "10000",
                "--cache-read-tokens", "-1",
            )
            self.assertEqual(bad_rec.returncode, 2, bad_rec.stdout + bad_rec.stderr)

            # Paired dataset: uncached -17% (10000 -> 8300), cache_inclusive -40% (400000 -> 240000),
            # turns -35% (20 -> 13), latency -40% (60000 -> 36000)
            for task in subset:
                for arm, tokens, cache_read, turns, latency in (
                    ("control", 10000, 390000, 20, 60000),
                    ("treatment", 8300, 231700, 13, 36000),
                ):
                    rec = run_script(
                        "real_task_eval.py",
                        "record",
                        "--runs-dir", str(runs_dir),
                        "--task-manifest", str(manifest),
                        "--arm", arm,
                        "--task-id", task["id"],
                        "--model", "model-a",
                        "--client", "client-a",
                        "--repeat", "1",
                        "--success",
                        "--tokens", str(tokens),
                        "--cache-read-tokens", str(cache_read),
                        "--cache-creation-tokens", "0",
                        "--input-tokens", str(tokens - 2000),
                        "--output-tokens", "2000",
                        "--turns", str(turns),
                        "--turn1-input-tokens", "600",
                        "--latency-ms", str(latency),
                    )
                    self.assertEqual(rec.returncode, 0, rec.stderr)

            recorded = json.loads(next(runs_dir.glob("treatment-*.json")).read_text(encoding="utf-8"))
            self.assertEqual(recorded["cache_read_tokens"], 231700)
            self.assertEqual(recorded["turns"], 13)
            self.assertEqual(recorded["turn1_input_tokens"], 600)

            base_args = (
                "report",
                "--runs-dir", str(runs_dir),
                "--task-manifest", str(manifest),
                "--tasks", "2",
                "--models", "1",
                "--clients", "1",
                "--repeat", "1",
                "--paired",
                "--track", "cross_session",
            )

            # Default (--token-metric uncached): fails >=30% gate, while still emitting dual telemetry
            uncached_proc = run_script("real_task_eval.py", *base_args)
            self.assertEqual(uncached_proc.returncode, 1, uncached_proc.stdout + uncached_proc.stderr)
            uncached_payload = json.loads(uncached_proc.stdout)
            self.assertFalse(uncached_payload["passed"])
            self.assertEqual(uncached_payload["token_metric"], "uncached")
            self.assertTrue(uncached_payload["cache_coverage_ok"])
            self.assertAlmostEqual(uncached_payload["uncached_token_reduction_actual"], 0.17, places=4)
            self.assertAlmostEqual(uncached_payload["cache_inclusive_token_reduction_actual"], 0.40, places=4)
            self.assertAlmostEqual(uncached_payload["treatment_vs_control"]["turns_reduction_actual"], 0.35, places=4)
            self.assertAlmostEqual(uncached_payload["treatment_vs_control"]["latency_reduction_actual"], 0.40, places=4)

            # Explicit --token-metric cache_inclusive: passes >=30% gate with transparent uncached figure & scope
            ci_proc = run_script("real_task_eval.py", *base_args, "--token-metric", "cache_inclusive")
            self.assertEqual(ci_proc.returncode, 0, ci_proc.stdout + ci_proc.stderr)
            ci_payload = json.loads(ci_proc.stdout)
            self.assertTrue(ci_payload["passed"])
            self.assertEqual(ci_payload["token_metric"], "cache_inclusive")
            self.assertTrue(ci_payload["token_target_met"])
            self.assertFalse(ci_payload["uncached_token_target_met"])
            self.assertTrue(ci_payload["cache_coverage_ok"])
            self.assertAlmostEqual(ci_payload["token_reduction_actual"], 0.40, places=4)
            self.assertIn("cache-inclusive", ci_payload["claim_scope"])
            self.assertIn("uncached reported separately", ci_payload["claim_scope"])

            # Under --token-metric cache_inclusive, a <30% cache-inclusive delta still fails (rc=1)
            fail_runs_dir = Path(tmp) / "runs_ci_fail"
            for task in subset:
                for arm, tokens, cache_read in (("control", 10000, 390000), ("treatment", 9000, 311000)):
                    rec = run_script(
                        "real_task_eval.py",
                        "record",
                        "--runs-dir", str(fail_runs_dir),
                        "--task-manifest", str(manifest),
                        "--arm", arm,
                        "--task-id", task["id"],
                        "--model", "model-a",
                        "--client", "client-a",
                        "--repeat", "1",
                        "--success",
                        "--tokens", str(tokens),
                        "--cache-read-tokens", str(cache_read),
                        "--latency-ms", "50000",
                    )
                    self.assertEqual(rec.returncode, 0, rec.stderr)
            ci_fail_proc = run_script(
                "real_task_eval.py",
                "report",
                "--runs-dir", str(fail_runs_dir),
                "--task-manifest", str(manifest),
                "--tasks", "2",
                "--models", "1",
                "--clients", "1",
                "--repeat", "1",
                "--paired",
                "--track", "cross_session",
                "--token-metric", "cache_inclusive",
            )
            self.assertEqual(ci_fail_proc.returncode, 1, ci_fail_proc.stdout + ci_fail_proc.stderr)
            self.assertFalse(json.loads(ci_fail_proc.stdout)["passed"])

            # Anti-gaming: removing cache_read_tokens from one run fails --token-metric cache_inclusive with rc=2,
            # while default --token-metric uncached remains valid and marks cache_coverage_ok=False
            partial_path = next(runs_dir.glob("treatment-*.json"))
            partial_record = json.loads(partial_path.read_text(encoding="utf-8"))
            del partial_record["cache_read_tokens"]
            partial_path.write_text(json.dumps(partial_record), encoding="utf-8")

            missing_cache_proc = run_script("real_task_eval.py", *base_args, "--token-metric", "cache_inclusive")
            self.assertEqual(missing_cache_proc.returncode, 2, missing_cache_proc.stdout + missing_cache_proc.stderr)
            missing_cache_payload = json.loads(missing_cache_proc.stdout)
            self.assertFalse(missing_cache_payload["coverage_ok"])
            self.assertFalse(missing_cache_payload["passed"])
            self.assertIn("cache_read_tokens", " ".join(missing_cache_payload["coverage_errors"]))

            legacy_compat_proc = run_script("real_task_eval.py", *base_args, "--token-reduction-target", "0.15")
            self.assertEqual(legacy_compat_proc.returncode, 0, legacy_compat_proc.stdout + legacy_compat_proc.stderr)
            legacy_payload = json.loads(legacy_compat_proc.stdout)
            self.assertFalse(legacy_payload["cache_coverage_ok"])
            self.assertIsNone(legacy_payload["cache_inclusive_tokens_median"])


class ReleaseToolingTests(unittest.TestCase):
    def test_release_workflow_promotes_same_ci_run_artifacts(self) -> None:
        workflow = (ROOT / ".github/workflows/release.yml").read_text(encoding="utf-8")
        self.assertIn("outputs:\n      run-id: ${{ steps.ci.outputs.run-id }}", workflow)
        self.assertIn(".[0].id // empty", workflow)
        self.assertIn('if [ -z "$run_id" ] || [ "$run_id" = "null" ]; then', workflow)
        self.assertIn('echo "run-id=${run_id}" >> "$GITHUB_OUTPUT"', workflow)
        self.assertIn("run-id: ${{ needs.verify-ci.outputs.run-id }}", workflow)
        self.assertIn("github-token: ${{ secrets.GITHUB_TOKEN }}", workflow)
        self.assertIn(
            'select((.name | startswith("release-artifact-")) and (.expired == false))',
            workflow,
        )
        self.assertIn("re-run ci.yml for ${COMMIT_SHA}", workflow)

    def test_release_workflow_retries_cosign_operations(self) -> None:
        workflow = (ROOT / ".github/workflows/release.yml").read_text(encoding="utf-8")
        self.assertIn("sign_with_retry()", workflow)
        self.assertIn("verify_with_retry()", workflow)
        self.assertIn("cosign sign-blob --yes", workflow)
        self.assertIn("cosign verify-blob", workflow)
        self.assertIn("delays=(3 6 12 24 35)", workflow)
        self.assertIn("delays=(2 4 8 16)", workflow)
        self.assertIn("sleep 2", workflow)

    def test_package_is_deterministic(self) -> None:
        with tempfile.TemporaryDirectory() as tmp:
            digests = []
            for index in (1, 2):
                dist = Path(tmp) / str(index)
                dist.mkdir()
                binary = dist / "agent-body"
                binary.write_bytes(b"#!/bin/sh\necho agent-body\n")
                binary.chmod(0o755)
                os.utime(binary, (index * 1000, index * 1000))
                result = run_script(
                    "package_release.py",
                    "--dist", str(dist),
                    "--target", "test-target",
                    "--asset-name", "agent-body-test.tar.gz",
                    "--source-date-epoch", "1700000000",
                    "--binaries", "agent-body",
                )
                self.assertEqual(result.returncode, 0, result.stderr)
                digests.append(hashlib.sha256((dist / "agent-body-test.tar.gz").read_bytes()).hexdigest())
            self.assertEqual(digests[0], digests[1])

    def test_unsigned_and_signed_bundle_checks(self) -> None:
        with tempfile.TemporaryDirectory() as tmp:
            dist = Path(tmp)
            asset = dist / "agent-body-test.tar.gz"
            asset.write_bytes(b"tarball")
            checksum = hashlib.sha256(asset.read_bytes()).hexdigest()
            Path(f"{asset}.sha256").write_text(f"{checksum}  {asset.name}\n", encoding="utf-8")
            Path(f"{asset}.sbom.json").write_text(
                json.dumps(
                    {
                        "bomFormat": "CycloneDX",
                        "specVersion": "1.5",
                        "components": [
                            {"type": "library", "name": "agent-body", "version": "1.2.0-rc1"}
                        ],
                    }
                ),
                encoding="utf-8",
            )
            Path(f"{asset}.smoke.json").write_text(
                json.dumps({"asset": asset.name, "target": "test-target", "smoke_passed": True}),
                encoding="utf-8",
            )

            unsigned = run_script("verify_release.py", "--dist", tmp, "--unsigned")
            self.assertEqual(unsigned.returncode, 0, unsigned.stderr)
            signed = run_script("verify_release.py", "--dist", tmp)
            self.assertEqual(signed.returncode, 1, signed.stdout + signed.stderr)

            for suffix in (".sig", ".pem", ".sha256.sig", ".sha256.pem", ".sbom.json.sig", ".sbom.json.pem"):
                Path(f"{asset}{suffix}").write_text("dummy", encoding="utf-8")
            signed = run_script("verify_release.py", "--dist", tmp)
            self.assertEqual(signed.returncode, 0, signed.stderr)

            asset.unlink()
            missing = run_script("verify_release.py", "--dist", tmp, "--unsigned")
            self.assertEqual(missing.returncode, 1, missing.stdout + missing.stderr)
            self.assertNotIn("Traceback", missing.stderr)

    def test_verify_release_sbom_accepts_spdx_and_rejects_hollow_sboms(self) -> None:
        cases = [
            ({"spdxVersion": "SPDX-2.3", "packages": [{"name": "agent-body"}]}, 0),
            ({"bomFormat": "CycloneDX", "specVersion": "1.5", "components": []}, 1),
            ({"spdxVersion": "SPDX-2.3", "packages": []}, 1),
            ({"foo": "bar"}, 1),
        ]
        for sbom_payload, expected_rc in cases:
            with tempfile.TemporaryDirectory() as tmp:
                dist = Path(tmp)
                asset = dist / "agent-body-test.tar.gz"
                asset.write_bytes(b"tarball")
                checksum = hashlib.sha256(asset.read_bytes()).hexdigest()
                Path(f"{asset}.sha256").write_text(f"{checksum}  {asset.name}\n", encoding="utf-8")
                Path(f"{asset}.sbom.json").write_text(json.dumps(sbom_payload), encoding="utf-8")
                Path(f"{asset}.smoke.json").write_text(
                    json.dumps({"asset": asset.name, "target": "test-target", "smoke_passed": True}),
                    encoding="utf-8",
                )
                result = run_script("verify_release.py", "--dist", tmp, "--unsigned")
                self.assertEqual(
                    result.returncode,
                    expected_rc,
                    f"payload={sbom_payload} stdout={result.stdout} stderr={result.stderr}",
                )
                self.assertNotIn("Traceback", result.stderr)

    def test_ci_workflow_sbom_and_bundle_gate(self) -> None:
        ci_text = (ROOT / ".github/workflows/ci.yml").read_text(encoding="utf-8")
        self.assertIn("format: cyclonedx-json", ci_text)
        self.assertIn("path: sbom_input/", ci_text)
        self.assertIn("upload-artifact: false", ci_text)
        self.assertNotIn("path: dist/\n", ci_text)
        self.assertIn("python3 scripts/verify_release.py --dist dist --unsigned", ci_text)

    def test_ci_workflow_consolidates_macos_release_artifacts_and_skips_pr_artifacts(self) -> None:
        ci_text = (ROOT / ".github/workflows/ci.yml").read_text(encoding="utf-8")
        self.assertEqual(ci_text.count("macos-latest"), 1)

        rel_start = ci_text.index("  release-artifacts:")
        mac_start = ci_text.index("  macos-verify-and-release:")
        sec_start = ci_text.index("  security-audit:")
        release_block = ci_text[rel_start:mac_start]
        macos_block = ci_text[mac_start:sec_start]

        self.assertIn("if: ${{ success() && github.event_name != 'pull_request' }}", release_block)
        self.assertIn("x86_64-unknown-linux-gnu", release_block)
        self.assertIn("aarch64-unknown-linux-gnu", release_block)
        self.assertIn("name: release-artifact-${{ matrix.target }}", release_block)

        self.assertIn("runs-on: macos-latest", macos_block)
        self.assertIn(
            "needs: [quality-and-test, pg-integration, release-benchmark, webui-e2e, security-audit]",
            macos_block,
        )
        self.assertIn("targets: aarch64-apple-darwin,x86_64-apple-darwin", macos_block)
        self.assertIn("runner.arch == 'ARM64'", macos_block)
        self.assertIn("name: release-artifact-aarch64-apple-darwin", macos_block)
        self.assertIn("name: release-artifact-x86_64-apple-darwin", macos_block)
        self.assertIn("if: ${{ github.event_name != 'pull_request' }}", macos_block)

    def test_eval_default_ledger_path_is_persistent_and_synced(self) -> None:
        eval_text = (ROOT / "scripts/real_task_eval.py").read_text(encoding="utf-8")
        retro_text = (ROOT / "skills/agent-body-retrospective/scripts/retro_snapshot.py").read_text(encoding="utf-8")
        self.assertNotIn("new/tmp", eval_text)
        self.assertNotIn('/ "tmp" /', retro_text)
        expected_tail = 'Path.home() / ".agent-body" / "eval" / "real_tasks"'
        self.assertIn(expected_tail, eval_text)
        self.assertIn(expected_tail, retro_text)

    def test_html_decks_decoupled_by_default_with_opt_in_flag(self) -> None:
        evo_help = run_script("evolution_manifest.py", "--help")
        self.assertEqual(evo_help.returncode, 0, evo_help.stderr)
        self.assertIn("--include-decks", evo_help.stdout)

        cit_help = run_script("citizen_sync.py", "--help")
        self.assertEqual(cit_help.returncode, 0, cit_help.stderr)
        self.assertIn("--include-decks", cit_help.stdout)

        evo_chk = run_script("evolution_manifest.py", "--check")
        self.assertEqual(evo_chk.returncode, 0, evo_chk.stdout + evo_chk.stderr)

        cit_chk = run_script("citizen_sync.py", "--audit")
        self.assertEqual(cit_chk.returncode, 0, cit_chk.stdout + cit_chk.stderr)


class BackfillEmbeddingsTests(unittest.TestCase):
    @staticmethod
    def _load_module():
        spec = importlib.util.spec_from_file_location(
            "backfill_embeddings", ROOT / "scripts/backfill_embeddings.py"
        )
        assert spec is not None and spec.loader is not None
        mod = importlib.util.module_from_spec(spec)
        spec.loader.exec_module(mod)
        return mod

    def test_encode_embedding_blob_matches_rust_le_f32(self) -> None:
        mod = self._load_module()
        blob = mod.encode_embedding_blob([0.5, -1.25, 3.0])
        self.assertEqual(len(blob), 12)
        self.assertEqual(struct.unpack("<3f", blob), (0.5, -1.25, 3.0))

    def test_loopback_opener_bypasses_proxy(self) -> None:
        mod = self._load_module()
        with mock.patch.dict(os.environ, {"http_proxy": "http://127.0.0.1:22222"}):
            local_opener = mod._build_opener("http://127.0.0.1:11434")
            local_proxies = [h for h in local_opener.handlers if isinstance(h, urllib.request.ProxyHandler)]
            self.assertEqual(local_proxies, [])

            remote_opener = mod._build_opener("http://example.com")
            remote_proxies = [h for h in remote_opener.handlers if isinstance(h, urllib.request.ProxyHandler)]
            self.assertTrue(remote_proxies)

    def test_backfill_detects_zero_blob_writes_le_f32_and_filters_scopes(self) -> None:
        mod = self._load_module()
        conn = sqlite3.connect(":memory:")
        conn.executescript(
            """
            CREATE TABLE assets (
                id TEXT PRIMARY KEY,
                path TEXT UNIQUE NOT NULL,
                type TEXT NOT NULL,
                description TEXT,
                desc_kv TEXT DEFAULT '{}',
                status TEXT DEFAULT 'active',
                embedding TEXT DEFAULT '[]',
                updated_at TEXT DEFAULT '2026-12-05T00:00:00Z'
            );
            CREATE TABLE fact_nodes (
                id TEXT PRIMARY KEY,
                node_type TEXT NOT NULL,
                name TEXT NOT NULL,
                label TEXT NOT NULL,
                properties TEXT DEFAULT '{}',
                embedding TEXT DEFAULT '[]',
                updated_at TEXT DEFAULT '2026-12-05T00:00:00Z'
            );
            CREATE TABLE memories (
                id TEXT PRIMARY KEY,
                type TEXT NOT NULL,
                content TEXT NOT NULL,
                summary TEXT,
                status TEXT DEFAULT 'active',
                embedding TEXT DEFAULT '[]',
                updated_at TEXT DEFAULT '2026-12-05T00:00:00Z'
            );
            """
        )
        valid_blob = mod.encode_embedding_blob([0.1, 0.2, 0.3, 0.4])
        conn.execute(
            "INSERT INTO assets (id, path, type, description, desc_kv, status, embedding) VALUES (?, ?, ?, ?, ?, ?, ?)",
            ("a1", "/tmp/zero-blob.py", "script", "zero blob asset", '{"embedding_status":"pending"}', "active", b""),
        )
        conn.execute(
            "INSERT INTO assets (id, path, type, description, desc_kv, status, embedding) VALUES (?, ?, ?, ?, ?, ?, ?)",
            ("a2", "/tmp/stale-vec.py", "script", "stale vec asset", '{"embedding_status":"stale"}', "active", valid_blob),
        )
        conn.execute(
            "INSERT INTO assets (id, path, type, description, desc_kv, status, embedding) VALUES (?, ?, ?, ?, ?, ?, ?)",
            ("a3", "/tmp/missing.py", "script", "tombstone", '{}', "missing", b""),
        )
        conn.execute(
            "INSERT INTO fact_nodes (id, node_type, name, label, properties, embedding) VALUES (?, ?, ?, ?, ?, ?)",
            ("file:/tmp/f.py", "file", "f.py", "f.py", "{}", b""),
        )
        conn.execute(
            "INSERT INTO fact_nodes (id, node_type, name, label, properties, embedding) VALUES (?, ?, ?, ?, ?, ?)",
            ("term:ignored", "domain_term", "ignored", "ignored", "{}", b""),
        )
        conn.execute(
            "INSERT INTO memories (id, type, content, summary, status, embedding) VALUES (?, ?, ?, ?, ?, ?)",
            ("m1", "note", "active mem", "sum", "active", b""),
        )
        conn.execute(
            "INSERT INTO memories (id, type, content, summary, status, embedding) VALUES (?, ?, ?, ?, ?, ?)",
            ("m2", "note", "archived mem", "sum", "archived", b""),
        )
        conn.commit()

        fake_vec = [0.25, 0.5, -0.75, 1.0]
        with mock.patch.object(mod, "fetch_ollama_embedding", return_value=fake_vec) as mocked_fetch:
            upd_a, fail_a = mod.backfill_table(
                conn,
                "http://127.0.0.1:11434",
                "nomic-embed-text",
                "assets",
                "path",
                "COALESCE(type, '') || ' ' || COALESCE(path, '') || ' ' || COALESCE(description, '')",
                50,
                False,
            )
            upd_f, fail_f = mod.backfill_table(
                conn,
                "http://127.0.0.1:11434",
                "nomic-embed-text",
                "fact_nodes",
                "id",
                "COALESCE(node_type, '') || ' ' || COALESCE(name, '') || ' ' || COALESCE(properties, '')",
                50,
                False,
            )
            upd_m, fail_m = mod.backfill_table(
                conn,
                "http://127.0.0.1:11434",
                "nomic-embed-text",
                "memories",
                "id",
                "COALESCE(type, '') || ' ' || COALESCE(summary, '') || ' ' || COALESCE(content, '')",
                50,
                False,
            )

        self.assertEqual((upd_a, fail_a), (2, 0))
        self.assertEqual((upd_f, fail_f), (1, 0))
        self.assertEqual((upd_m, fail_m), (1, 0))
        self.assertEqual(mocked_fetch.call_count, 4)

        row_a1 = conn.execute("SELECT typeof(embedding), embedding, json_extract(desc_kv, '$.embedding_status') FROM assets WHERE id='a1'").fetchone()
        self.assertEqual(row_a1[0], "blob")
        self.assertEqual(row_a1[1], mod.encode_embedding_blob(fake_vec))
        self.assertEqual(row_a1[2], "ready")

        row_missing = conn.execute("SELECT length(embedding) FROM assets WHERE id='a3'").fetchone()
        self.assertEqual(row_missing[0], 0)

        row_term = conn.execute("SELECT length(embedding) FROM fact_nodes WHERE id='term:ignored'").fetchone()
        self.assertEqual(row_term[0], 0)

        row_arch = conn.execute("SELECT length(embedding) FROM memories WHERE id='m2'").fetchone()
        self.assertEqual(row_arch[0], 0)

        rem = mod.count_remaining_missing(conn)
        self.assertEqual(rem, (0, 0, 0))
        conn.close()

    def test_backfill_preflight_and_friendly_error_reporting(self) -> None:
        import urllib.error

        script_path = ROOT / "scripts/backfill_embeddings.py"
        spec = importlib.util.spec_from_file_location("backfill_embeddings_preflight", script_path)
        assert spec and spec.loader
        mod = importlib.util.module_from_spec(spec)
        spec.loader.exec_module(mod)

        # 1) Unreachable Ollama returns friendly Chinese guidance
        unreachable_opener = mock.MagicMock()
        unreachable_opener.open.side_effect = urllib.error.URLError(ConnectionRefusedError(61, "Connection refused"))
        with mock.patch.object(mod, "_build_opener", return_value=unreachable_opener):
            ok, msg = mod.preflight_ollama("http://127.0.0.1:11434", "nomic-embed-text")
        self.assertFalse(ok)
        self.assertIn("无法连接", msg)
        self.assertIn("ollama serve", msg)
        self.assertIn("--dry-run", msg)

        # 2) Missing model returns pull hint & installed list
        class _FakeResp:
            def __init__(self, payload: dict) -> None:
                self._raw = json.dumps(payload).encode("utf-8")

            def read(self) -> bytes:
                return self._raw

            def __enter__(self) -> "_FakeResp":
                return self

            def __exit__(self, *args: object) -> None:
                return None

        missing_model_opener = mock.MagicMock()
        missing_model_opener.open.return_value = _FakeResp({"models": [{"name": "qwen3.5:0.8b"}]})
        with mock.patch.object(mod, "_build_opener", return_value=missing_model_opener):
            ok, msg = mod.preflight_ollama("http://127.0.0.1:11434", "nomic-embed-text")
        self.assertFalse(ok)
        self.assertIn("ollama pull nomic-embed-text", msg)
        self.assertIn("qwen3.5:0.8b", msg)

        # 3) `<model>:latest` matches requested bare model name
        latest_model_opener = mock.MagicMock()
        latest_model_opener.open.return_value = _FakeResp({"models": [{"name": "nomic-embed-text:latest"}]})
        with mock.patch.object(mod, "_build_opener", return_value=latest_model_opener):
            ok, msg = mod.preflight_ollama("http://127.0.0.1:11434", "nomic-embed-text")
        self.assertTrue(ok)
        self.assertEqual(msg, "")

        # 4) Circuit-breaker stops after 3 consecutive connection failures instead of spamming all 6 rows
        with tempfile.TemporaryDirectory() as tmp:
            db_path = Path(tmp) / "body.db"
            conn = sqlite3.connect(db_path)
            conn.execute(
                "CREATE TABLE assets (id TEXT PRIMARY KEY, path TEXT UNIQUE, type TEXT, "
                "description TEXT, status TEXT, desc_kv TEXT, embedding BLOB, updated_at TEXT)"
            )
            conn.execute(
                "CREATE TABLE fact_nodes (id TEXT PRIMARY KEY, node_type TEXT, name TEXT, "
                "properties TEXT, embedding BLOB)"
            )
            conn.execute(
                "CREATE TABLE memories (id TEXT PRIMARY KEY, type TEXT, summary TEXT, "
                "content TEXT, status TEXT, embedding BLOB, updated_at TEXT)"
            )
            for i in range(6):
                conn.execute(
                    "INSERT INTO assets VALUES (?, ?, 'file', 'desc', 'active', '{}', NULL, '2026-12-20T00:00:00Z')",
                    (f"a{i}", f"/tmp/f{i}.rs"),
                )
            conn.commit()

            with mock.patch.object(
                mod,
                "fetch_ollama_embedding",
                side_effect=urllib.error.URLError(ConnectionRefusedError(61, "Connection refused")),
            ) as mocked_fetch:
                upd, fail = mod.backfill_table(
                    conn,
                    "http://127.0.0.1:11434",
                    "nomic-embed-text",
                    "assets",
                    "path",
                    "COALESCE(type, '') || ' ' || COALESCE(path, '')",
                    50,
                    False,
                    max_consecutive_conn_errors=3,
                )
            self.assertEqual((upd, fail), (0, 3))
            self.assertEqual(mocked_fetch.call_count, 3)
            conn.close()

            # 5) CLI fail-fast (exit 2) without misleading checkmark, and --dry-run exits 0
            fail_proc = run_script(
                "backfill_embeddings.py",
                "--db",
                str(db_path),
                "--ollama-url",
                "http://127.0.0.1:1",
            )
            self.assertEqual(fail_proc.returncode, 2, fail_proc.stdout + fail_proc.stderr)
            self.assertIn("无法连接", fail_proc.stderr)
            self.assertIn("ollama serve", fail_proc.stderr)
            self.assertNotIn("✅ 补齐完成", fail_proc.stdout)

            dry_proc = run_script(
                "backfill_embeddings.py",
                "--db",
                str(db_path),
                "--ollama-url",
                "http://127.0.0.1:1",
                "--dry-run",
            )
            self.assertEqual(dry_proc.returncode, 0, dry_proc.stdout + dry_proc.stderr)
            self.assertIn("ℹ️ 演练模式", dry_proc.stdout)

    @staticmethod
    def _parse_cli_commands() -> tuple[dict[str, dict[str, str | None]], dict[str, str | None]]:
        cli_sources = "\n".join(
            (ROOT / rel).read_text(encoding="utf-8")
            for rel in (
                "src/cli_args.rs",
                "src/cli_ops_args.rs",
                "src/cli_subcommands.rs",
                "src/cli_subcommands/ops.rs",
                "src/cli_subcommands/data.rs",
            )
        )

        def to_kebab(name: str) -> str:
            return re.sub(r"(?<!^)(?=[A-Z])", "-", name).lower()

        enum_variants: dict[str, dict[str, str | None]] = {}
        enum_pattern = re.compile(
            r"pub\(crate\)\s+enum\s+(\w+)\s*\{(.*?)\n\}",
            re.DOTALL,
        )
        for enum_name, body in enum_pattern.findall(cli_sources):
            variants: dict[str, str | None] = {}
            pending_name: str | None = None
            in_variant: str | None = None
            brace_depth = 0
            for raw_line in body.splitlines():
                line = raw_line.strip()
                if brace_depth == 0:
                    m_name = re.search(r'#\[command\([^]]*\bname\s*=\s*"([^"]+)"', line)
                    if m_name:
                        pending_name = m_name.group(1)
                    if not line or line.startswith("#[") or line.startswith("//"):
                        continue
                    m_var = re.match(r"^([A-Z][A-Za-z0-9_]*)\b(.*)$", line)
                    if m_var:
                        var_name = pending_name or to_kebab(m_var.group(1))
                        pending_name = None
                        rest = m_var.group(2)
                        variants[var_name] = None
                        if "{" in rest and "}" not in rest:
                            in_variant = var_name
                            brace_depth = rest.count("{") - rest.count("}")
                else:
                    m_sub = re.search(r"action\s*:\s*(\w+Commands)", line)
                    if m_sub and in_variant is not None:
                        variants[in_variant] = m_sub.group(1)
                    brace_depth += line.count("{") - line.count("}")
                    if brace_depth <= 0:
                        brace_depth = 0
                        in_variant = None
            enum_variants[enum_name] = variants

        top_commands = enum_variants.get("Commands", {})
        return enum_variants, top_commands

    def test_client_template_cli_commands_exist(self) -> None:
        enum_variants, top_commands = self._parse_cli_commands()
        self.assertIn("coordination", top_commands)
        self.assertIn("hooks", top_commands)

        template_files = (
            "src/hooks/client_gen.rs",
            "src/hooks/client_templates.rs",
            "src/hooks/client_templates_ext.rs",
        )
        cmd_re = re.compile(
            r'(?:`|"command":\s*")agent-body\s+([a-z][a-z0-9-]*)(?:\s+([a-z][a-z0-9-]*))?'
        )
        discovered: set[tuple[str, str | None]] = set()
        for rel in template_files:
            text = (ROOT / rel).read_text(encoding="utf-8")
            prod_text = re.split(
                r"\n#\[cfg\(test\)\]\s*\nmod\s+tests\b", text, maxsplit=1
            )[0]
            for top, sub in cmd_re.findall(prod_text):
                if top in top_commands and top_commands[top] is not None and sub:
                    discovered.add((top, sub))
                else:
                    discovered.add((top, None))

        self.assertGreater(len(discovered), 10)
        for top, sub in sorted(discovered):
            self.assertIn(
                top,
                top_commands,
                f"Template references unknown top-level command: agent-body {top}",
            )
            sub_enum = top_commands[top]
            if sub_enum is not None:
                self.assertIsNotNone(
                    sub,
                    f"Template invokes subcommand-grouped CLI without subcommand: {top}",
                )
                self.assertIn(
                    sub,
                    enum_variants.get(sub_enum, {}),
                    f"Template references unknown subcommand: agent-body {top} {sub}",
                )

        bin_candidates = [
            ROOT / "target/release/agent-body",
            ROOT / "target/debug/agent-body",
        ]
        bin_path = next((p for p in bin_candidates if p.is_file()), None)
        if bin_path is not None:
            for top, sub in sorted(discovered):
                args = [str(bin_path), top]
                if sub is not None:
                    args.append(sub)
                args.append("--help")
                proc = subprocess.run(
                    args,
                    capture_output=True,
                    text=True,
                    timeout=15,
                    check=False,
                )
                self.assertEqual(
                    proc.returncode,
                    0,
                    f"`{' '.join(args)}` failed ({proc.returncode}): {proc.stderr}",
                )

    def test_eval_docs_cli_commands_exist(self) -> None:
        enum_variants, top_commands = self._parse_cli_commands()
        eval_docs = (
            "docs/eval/OUTREACH-KIT.md",
            "docs/eval/CANARY-RECRUITMENT.md",
            "docs/eval/CANARY-30D.md",
        )
        cmd_re = re.compile(
            r"(?:^|[\s$`(])agent-body\s+([a-z][a-z0-9-]*)(?:\s+([a-z][a-z0-9-]*))?"
        )
        discovered: set[tuple[str, str | None, str]] = set()
        for rel in eval_docs:
            text = (ROOT / rel).read_text(encoding="utf-8")
            for lineno, line in enumerate(text.splitlines(), 1):
                for top, sub in cmd_re.findall(line):
                    if top in top_commands and top_commands[top] is not None and sub:
                        discovered.add((top, sub, f"{rel}:{lineno}"))
                    else:
                        discovered.add((top, None, f"{rel}:{lineno}"))

        self.assertGreater(len(discovered), 5)
        for top, sub, loc in sorted(discovered):
            self.assertIn(
                top,
                top_commands,
                f"{loc} references unknown top-level command: agent-body {top}",
            )
            sub_enum = top_commands[top]
            if sub_enum is not None:
                self.assertIsNotNone(
                    sub,
                    f"{loc} invokes subcommand-grouped CLI without subcommand: {top}",
                )
                self.assertIn(
                    sub,
                    enum_variants.get(sub_enum, {}),
                    f"{loc} references unknown subcommand: agent-body {top} {sub}",
                )

    def test_issue_39_client_templates_avoid_redundant_startup_handoff_resume(self) -> None:
        client_gen = (ROOT / "src/hooks/client_gen.rs").read_text(encoding="utf-8")
        self.assertIn("`SessionStart` automatically injects active capsules", client_gen)
        self.assertIn('do **not** call `body_state(action="handoff_resume")` when startup already injected context', client_gen)
        self.assertIn("`SessionStart` auto-injects active capsules (consumed on first prompt)", client_gen)

    def test_issue_36_release_workflow_attestation_and_retro_release_health(self) -> None:
        wf = (ROOT / ".github/workflows/release.yml").read_text(encoding="utf-8")
        self.assertIn("actions/attest-build-provenance@v2", wf)
        self.assertNotIn("actions/attest-build-provenance@v1", wf)
        attest_pos = wf.index("actions/attest-build-provenance@v2")
        cosign_pos = wf.index("cosign sign-blob")
        self.assertLess(
            attest_pos,
            cosign_pos,
            "build provenance attestation must run before cosign loop",
        )
        self.assertIn("gh attestation verify", wf)

        script_path = ROOT / "skills/agent-body-retrospective/scripts/retro_snapshot.py"
        spec = importlib.util.spec_from_file_location("retro_snapshot", script_path)
        assert spec and spec.loader
        mod = importlib.util.module_from_spec(spec)
        spec.loader.exec_module(mod)

        health = mod.analyze_release_health(
            remote_tags=[
                {"name": "v1.2.6", "sha": "abc1234"},
                {"name": "v1.2.5", "sha": "def5678"},
            ],
            releases_summary=[{"tag_name": "v1.2.5", "published_at": "2026-12-09T00:00:00Z"}],
            runs_summary=[
                {
                    "name": "Release",
                    "status": "completed",
                    "conclusion": "failure",
                    "head_branch": "v1.2.6",
                    "created_at": "2026-12-10T01:00:00Z",
                    "html_url": "https://example.invalid/runs/1",
                }
            ],
        )
        self.assertEqual(health["unreleased_tags"], ["v1.2.6"])
        self.assertTrue(health["latest_tag_missing_release"])
        self.assertTrue(health["latest_release_workflow_failed"])

    def test_retro_snapshot_handler_arms_and_ghost_cli_no_false_positives(self) -> None:
        script_path = ROOT / "skills/agent-body-retrospective/scripts/retro_snapshot.py"
        spec = importlib.util.spec_from_file_location("retro_snapshot_parity", script_path)
        assert spec and spec.loader
        mod = importlib.util.module_from_spec(spec)
        spec.loader.exec_module(mod)

        mcp_surface = mod.collect_mcp_surface()
        self.assertEqual(
            mcp_surface["body_state_handler_arms"],
            mcp_surface["body_state_action_count"],
        )
        self.assertEqual(mcp_surface["body_state_handler_arms"], 101)
        self.assertEqual(mod._scan_onboarding_cli_ghost_commands(), [])

    def test_retro_snapshot_scans_skills_and_cc8_skills_guard_clean(self) -> None:
        script_path = ROOT / "skills/agent-body-retrospective/scripts/retro_snapshot.py"
        spec = importlib.util.spec_from_file_location("retro_snapshot_skills", script_path)
        assert spec and spec.loader
        retro_mod = importlib.util.module_from_spec(spec)
        spec.loader.exec_module(retro_mod)
        self.assertIn("skills/*/SKILL.md", retro_mod.DOC_CLI_SCAN_GLOBS)
        self.assertIn("skills/*/references/*.md", retro_mod.DOC_CLI_SCAN_GLOBS)

        cs_path = ROOT / "scripts/citizen_sync.py"
        cs_spec = importlib.util.spec_from_file_location("citizen_sync_cc8", cs_path)
        assert cs_spec and cs_spec.loader
        cs_mod = importlib.util.module_from_spec(cs_spec)
        cs_spec.loader.exec_module(cs_mod)
        audit = cs_mod.run_cross_citizen_audit()
        self.assertEqual(audit["checks"]["CC-8_cross_platform_and_skills_guard"], [])


class ToolingAntiDriftGateTests(unittest.TestCase):
    def test_canary_30d_ab_eval_pipeline_executes(self) -> None:
        with tempfile.TemporaryDirectory() as tmp:
            tmp_path = Path(tmp)
            runs_dir = tmp_path / "runs"
            manifest = tmp_path / "manifest.json"
            manifest.write_text(
                json.dumps([{"id": "T-01", "title": "smoke", "domain": "cli"}]),
                encoding="utf-8",
            )
            for arm, tokens in (("control", 1000), ("treatment", 500)):
                res = run_script(
                    "real_task_eval.py",
                    "record",
                    "--runs-dir",
                    str(runs_dir),
                    "--task-manifest",
                    str(manifest),
                    "--arm",
                    arm,
                    "--task-id",
                    "T-01",
                    "--model",
                    "test-model",
                    "--client",
                    "claude-code",
                    "--repeat",
                    "1",
                    "--success",
                    "--tokens",
                    str(tokens),
                    "--cache-read-tokens",
                    "100",
                )
                self.assertEqual(res.returncode, 0, msg=res.stderr)

            uncached_json = tmp_path / "uncached.json"
            cache_json = tmp_path / "cache.json"
            for metric, out_json in (("uncached", uncached_json), ("cache_inclusive", cache_json)):
                rep = run_script(
                    "real_task_eval.py",
                    "report",
                    "--runs-dir",
                    str(runs_dir),
                    "--task-manifest",
                    str(manifest),
                    "--tasks",
                    "1",
                    "--models",
                    "1",
                    "--clients",
                    "1",
                    "--repeat",
                    "1",
                    "--paired",
                    "--track",
                    "cross_session",
                    "--token-metric",
                    metric,
                    "--json-out",
                    str(out_json),
                )
                self.assertEqual(rep.returncode, 0, msg=rep.stderr)
                self.assertTrue(out_json.exists())

            draft_md = tmp_path / "draft.md"
            draft = run_script(
                "canary_feedback_tally.py",
                "draft",
                "--skip-preflight",
                "--eval-report",
                str(uncached_json),
                "--eval-report",
                str(cache_json),
                "--out",
                str(draft_md),
            )
            self.assertEqual(draft.returncode, 0, msg=draft.stderr)
            self.assertTrue(draft_md.exists())

            missing = run_script(
                "canary_feedback_tally.py",
                "draft",
                "--skip-preflight",
                "--eval-report",
                str(tmp_path / "nonexistent-report.json"),
            )
            self.assertNotEqual(missing.returncode, 0)
            self.assertNotIn("Traceback", missing.stderr)

    def test_readme_and_manual_cli_and_contrib_counts_match(self) -> None:
        cli_src = (ROOT / "src/cli_args.rs").read_text(encoding="utf-8")
        enum_match = re.search(r"pub\(crate\) enum Commands\s*\{(.*?)\n\}", cli_src, re.S)
        self.assertIsNotNone(enum_match)
        enum_body = enum_match.group(1)
        # Count top-level enum variants (lines indented by 4 spaces starting with an uppercase identifier)
        cli_variants = re.findall(r"(?m)^    ([A-Z][A-Za-z0-9_]*)(?:\s*\{|\s*\(|,)", enum_body)
        contrib_count = len(list((ROOT / "contrib").glob("*/Cargo.toml")))

        readme = (ROOT / "README.md").read_text(encoding="utf-8")
        self.assertNotIn("31 CLI", readme)
        self.assertNotIn("31 组 CLI", readme)
        self.assertNotIn("32 CLI", readme)
        self.assertNotIn("11 contrib/", readme)
        self.assertIn(f"{len(cli_variants)} CLI", readme)
        self.assertIn(f"{contrib_count}", readme)

        cli_ref = (ROOT / "docs/manual/03-cli-reference.md").read_text(encoding="utf-8")
        self.assertIn("distill", cli_ref)

        eval_readme = (ROOT / "docs/eval/README.md").read_text(encoding="utf-8")
        self.assertNotIn("即将发布", eval_readme)

        hooks_doc = (ROOT / "docs/manual/09-hooks-integration.md").read_text(encoding="utf-8")
        section_nums = re.findall(r"(?m)^## ([一二三四五六七八九十]+)、", hooks_doc)
        expected = ["一", "二", "三", "四", "五", "六", "七", "八", "九"]
        self.assertEqual(section_nums[: len(expected)], expected)

    def test_eval_docs_mirror_pipeline_syntax(self) -> None:
        for rel in ("docs/eval/CANARY-RECRUITMENT.md", "docs/eval/CANARY-30D.md"):
            text = (ROOT / rel).read_text(encoding="utf-8")
            self.assertNotRegex(
                text,
                r"AGENT_BODY_MIRROR=\S+\s+curl\b",
                f"{rel} must pass AGENT_BODY_MIRROR to sh on the right side of the pipe",
            )

    def test_real_task_eval_skips_report_json_in_runs_dir(self) -> None:
        manifest = ROOT / "tests/real_tasks/track3_cross_session.json"
        with tempfile.TemporaryDirectory() as tmpdir:
            runs_dir = Path(tmpdir)
            for arm, tokens, cache_tokens in (("control", 30000, 100000), ("treatment", 20000, 60000)):
                subprocess.run(
                    [
                        "python3",
                        str(ROOT / "scripts/real_task_eval.py"),
                        "record",
                        "--task-manifest",
                        str(manifest),
                        "--arm",
                        arm,
                        "--task-id",
                        "cs-01",
                        "--model",
                        "test-model",
                        "--client",
                        "claude-code",
                        "--repeat",
                        "1",
                        "--success",
                        "--tokens",
                        str(tokens),
                        "--cache-read-tokens",
                        str(cache_tokens),
                        "--latency-ms",
                        "1000",
                        "--runs-dir",
                        str(runs_dir),
                    ],
                    check=True,
                    capture_output=True,
                    text=True,
                )
            first_report = runs_dir / "report-ci.json"
            second_report = runs_dir / "report-uncached.json"
            for metric, out_path in (("cache_inclusive", first_report), ("uncached", second_report)):
                subprocess.run(
                    [
                        "python3",
                        str(ROOT / "scripts/real_task_eval.py"),
                        "report",
                        "--track",
                        "cross_session",
                        "--token-metric",
                        metric,
                        "--task-manifest",
                        str(manifest),
                        "--runs-dir",
                        str(runs_dir),
                        "--tasks",
                        "1",
                        "--models",
                        "1",
                        "--clients",
                        "1",
                        "--repeat",
                        "1",
                        "--paired",
                        "--no-gate",
                        "--json-out",
                        str(out_path),
                    ],
                    check=True,
                    capture_output=True,
                    text=True,
                )
            self.assertTrue(first_report.exists())
            self.assertTrue(second_report.exists())

    def test_compare_progressive_disclosure_arms_and_anti_pattern_rule(self) -> None:
        spec = importlib.util.spec_from_file_location(
            "real_task_eval_disclosure", ROOT / "scripts/real_task_eval.py"
        )
        assert spec and spec.loader
        mod = importlib.util.module_from_spec(spec)
        spec.loader.exec_module(mod)

        # Case 1: < 20 tools with forced 2-tool meta-search triggers anti-pattern rule
        small_arms = {
            "core10": [
                {"schema_input_tokens": 900, "turns": 3, "success": True},
                {"schema_input_tokens": 900, "turns": 4, "success": True},
            ],
            "full43": [
                {"schema_input_tokens": 11500, "turns": 3, "success": True},
                {"schema_input_tokens": 11500, "turns": 4, "success": True},
            ],
            "defer_loading": [
                {"schema_input_tokens": 1400, "turns": 6, "success": True},
                {"schema_input_tokens": 1400, "turns": 7, "success": False},
            ],
        }
        small_res = mod.compare_progressive_disclosure_arms(
            small_arms, active_tool_count=10, meta_search_forced=True
        )
        self.assertTrue(small_res["anti_pattern_triggered"])
        self.assertEqual(small_res["recommended_mode"], "core10")
        self.assertAlmostEqual(
            small_res["deltas"]["defer_loading_turn_overhead_vs_core10"], 3.0, places=4
        )
        self.assertAlmostEqual(
            small_res["deltas"]["defer_loading_pass_rate_delta_vs_core10"], -0.5, places=4
        )

        # Case 2: >= 20 tools recommends defer_loading when schema savings hold & pass rate is non-inferior
        large_arms = {
            "core10": [
                {"schema_input_tokens": 900, "turns": 4, "success": True},
                {"schema_input_tokens": 900, "turns": 4, "success": False},
            ],
            "full43": [
                {"schema_input_tokens": 12000, "turns": 4, "success": True},
                {"schema_input_tokens": 12000, "turns": 4, "success": True},
            ],
            "defer_loading": [
                {"schema_input_tokens": 2400, "turns": 5, "success": True},
                {"schema_input_tokens": 2400, "turns": 5, "success": True},
            ],
        }
        large_res = mod.compare_progressive_disclosure_arms(
            large_arms, active_tool_count=43, meta_search_forced=False
        )
        self.assertFalse(large_res["anti_pattern_triggered"])
        self.assertEqual(large_res["recommended_mode"], "defer_loading")
        self.assertAlmostEqual(
            large_res["deltas"]["defer_loading_schema_token_reduction_vs_full43"], 0.80, places=4
        )
        self.assertAlmostEqual(
            large_res["deltas"]["defer_loading_turn_overhead_vs_core10"], 1.0, places=4
        )
        self.assertAlmostEqual(
            large_res["deltas"]["defer_loading_pass_rate_delta_vs_full43"], 0.0, places=4
        )

        # Case 3: CLI subcommand enforces exit code 1 when anti-pattern is triggered, 0 otherwise
        with tempfile.TemporaryDirectory() as tmp:
            small_file = Path(tmp) / "small.json"
            large_file = Path(tmp) / "large.json"
            small_file.write_text(json.dumps(small_arms), encoding="utf-8")
            large_file.write_text(json.dumps(large_arms), encoding="utf-8")

            bad = run_script(
                "real_task_eval.py",
                "compare-disclosure",
                "--input", str(small_file),
                "--active-tool-count", "10",
                "--meta-search-forced",
            )
            self.assertEqual(bad.returncode, 1, bad.stderr)
            self.assertTrue(json.loads(bad.stdout)["anti_pattern_triggered"])

            good = run_script(
                "real_task_eval.py",
                "compare-disclosure",
                "--input", str(large_file),
                "--active-tool-count", "43",
            )
            self.assertEqual(good.returncode, 0, good.stderr)
            self.assertEqual(json.loads(good.stdout)["recommended_mode"], "defer_loading")

        # Case 4: Missing arm raises ValueError
        with self.assertRaises(ValueError):
            mod.compare_progressive_disclosure_arms(
                {"core10": small_arms["core10"]}, active_tool_count=10
            )

    def test_batch3_alignment_gates_and_install_minimal_profile(self):
        # 1. install.sh accepts --profile minimal (alias for core) in --dry-run mode
        inst = subprocess.run(
            ["sh", str(ROOT / "scripts/install.sh"), "--profile", "minimal", "--dry-run"],
            capture_output=True,
            text=True,
            check=False,
        )
        self.assertEqual(inst.returncode, 0, inst.stderr)
        self.assertIn("minimal", inst.stdout)

        # 2. Hardened evolution_manifest.py & citizen_sync.py pass with --include-decks
        ev = run_script("evolution_manifest.py", "--check", "--include-decks")
        self.assertEqual(ev.returncode, 0, ev.stdout + "\n" + ev.stderr)
        cs = run_script("citizen_sync.py", "--audit", "--include-decks")
        self.assertEqual(cs.returncode, 0, cs.stdout + "\n" + cs.stderr)

        # 3. Verify hardened regex logic catches stale CLI (33) and stale test counts (1051)
        ev_src = (ROOT / "scripts/evolution_manifest.py").read_text(encoding="utf-8")
        cs_src = (ROOT / "scripts/citizen_sync.py").read_text(encoding="utf-8")
        self.assertIn("range(27, cli_cnt)", ev_src)
        self.assertIn("range(16, suite_cnt)", cs_src)
        self.assertIn("1051", cs_src)

        import re as _re
        import sys as _sys

        scripts_dir = str(ROOT / "scripts")
        if scripts_dir not in _sys.path:
            _sys.path.insert(0, scripts_dir)
        import evolution_manifest as _ev_mod

        cli_cnt = len(_ev_mod.extract_manifest()["cli_commands"])
        obsolete_cli_pat = "|".join(str(n) for n in range(27, cli_cnt))
        cli_re = _re.compile(
            r"\b("
            + obsolete_cli_pat
            + r")\s*(?:个|组|大)?\s*(?:(?:CLI\s*)(?:顶层|顶级)?|(?:顶层|顶级)\s*(?:CLI\s*)?)(?:子)?(?:命令|Commands?)"
        )
        self.assertIsNotNone(cli_re.search("当前支持的所有 33 个顶级子命令"))
        self.assertIsNone(cli_re.search(f"当前支持的所有 {cli_cnt} 个顶级子命令"))

        verified_tests = _ev_mod.extract_manifest()["counts"]["verified_tests"]
        obsolete_tests = [
            str(n) for n in (387, 396, 414, 428, 945, 1051) if n != verified_tests
        ]
        tests_re = _re.compile(
            r"\b(" + "|".join(obsolete_tests) + r")\s*(?:项|个|测|tests|Passed|测试|workspace\s*tests)"
        )
        self.assertIsNotNone(tests_re.search("全工作区 1051 项测试全绿"))
        self.assertIsNone(tests_re.search(f"全工作区 {verified_tests} 项测试全绿"))

    def test_verify_release_rejects_mismatched_sha256_filename(self) -> None:
        with tempfile.TemporaryDirectory() as tmp:
            dist = Path(tmp)
            asset = dist / "agent-body-test.tar.gz"
            asset.write_bytes(b"tarball-bytes")
            checksum = hashlib.sha256(asset.read_bytes()).hexdigest()
            Path(f"{asset}.sbom.json").write_text(
                json.dumps({"spdxVersion": "SPDX-2.3", "packages": [{"name": "agent-body"}]}),
                encoding="utf-8",
            )
            Path(f"{asset}.smoke.json").write_text(
                json.dumps({"asset": asset.name, "target": "test-target", "smoke_passed": True}),
                encoding="utf-8",
            )

            Path(f"{asset}.sha256").write_text(f"{checksum}  other-file.tar.gz\n", encoding="utf-8")
            bad = run_script("verify_release.py", "--dist", tmp, "--unsigned")
            self.assertEqual(bad.returncode, 1, bad.stdout + bad.stderr)
            self.assertIn("SHA-256 filename mismatch", bad.stderr)

            Path(f"{asset}.sha256").write_text(f"{checksum}  ./{asset.name}\n", encoding="utf-8")
            ok = run_script("verify_release.py", "--dist", tmp, "--unsigned")
            self.assertEqual(ok.returncode, 0, ok.stdout + ok.stderr)

    def test_arch_boundary_prod_slice_preserves_code_after_inline_cfg_test(self) -> None:
        import sys as _sys

        scripts_dir = str(ROOT / "scripts")
        if scripts_dir not in _sys.path:
            _sys.path.insert(0, scripts_dir)
        import arch_boundary_check as _abc

        sample = (
            "pub fn before_tests() {}\n"
            "#[cfg(test)]\n"
            "mod tests {\n"
            "    fn helper() { let _ = \"duckdb\"; }\n"
            "}\n"
            "pub fn after_tests() { let _ = \"nginx\"; }\n"
        )
        with tempfile.TemporaryDirectory() as tmp:
            p = Path(tmp) / "sample.rs"
            p.write_text(sample, encoding="utf-8")
            sliced = _abc.prod_slice(p)
            self.assertIn("pub fn before_tests()", sliced)
            self.assertNotIn("duckdb", sliced)
            self.assertIn("pub fn after_tests()", sliced)
            self.assertIn("nginx", sliced)
            lines = sliced.splitlines()
            self.assertEqual(len(lines), len(sample.splitlines()))
            self.assertIn("nginx", lines[5])


if __name__ == "__main__":
    unittest.main()
