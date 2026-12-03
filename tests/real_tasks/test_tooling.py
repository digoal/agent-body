import hashlib
import json
import os
import subprocess
import sys
import tempfile
import unittest
from pathlib import Path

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


class ReleaseToolingTests(unittest.TestCase):
    def test_release_workflow_promotes_same_ci_run_artifacts(self) -> None:
        workflow = (ROOT / ".github/workflows/release.yml").read_text(encoding="utf-8")
        self.assertIn("outputs:\n      run-id: ${{ steps.ci.outputs.run-id }}", workflow)
        self.assertIn('echo "run-id=${run_id}" >> "$GITHUB_OUTPUT"', workflow)
        self.assertIn("run-id: ${{ needs.verify-ci.outputs.run-id }}", workflow)
        self.assertIn("github-token: ${{ secrets.GITHUB_TOKEN }}", workflow)
        self.assertIn('select(.name | startswith("release-artifact-"))', workflow)
        self.assertIn("re-run ci.yml for ${COMMIT_SHA}", workflow)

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

    def test_eval_default_ledger_path_is_persistent_and_synced(self) -> None:
        eval_text = (ROOT / "scripts/real_task_eval.py").read_text(encoding="utf-8")
        retro_text = (ROOT / "skills/agent-body-retrospective/scripts/retro_snapshot.py").read_text(encoding="utf-8")
        self.assertNotIn("new/tmp", eval_text)
        self.assertNotIn('/ "tmp" /', retro_text)
        expected_tail = 'Path.home() / ".agent-body" / "eval" / "real_tasks"'
        self.assertIn(expected_tail, eval_text)
        self.assertIn(expected_tail, retro_text)


if __name__ == "__main__":
    unittest.main()
