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
            Path(f"{asset}.sbom.json").write_text(json.dumps({"bomFormat": "CycloneDX"}), encoding="utf-8")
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


if __name__ == "__main__":
    unittest.main()
