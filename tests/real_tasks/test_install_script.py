import os
import stat
import subprocess
import sys
import tempfile
import unittest
from pathlib import Path

ROOT = Path(__file__).resolve().parents[2]
INSTALL_SH = ROOT / "scripts" / "install.sh"
PACKAGE_PY = ROOT / "scripts" / "package_release.py"


class InstallScriptTests(unittest.TestCase):
    def test_install_script_syntax_and_dry_run(self) -> None:
        syntax = subprocess.run(
            ["sh", "-n", str(INSTALL_SH)],
            cwd=ROOT,
            capture_output=True,
            text=True,
        )
        self.assertEqual(syntax.returncode, 0, syntax.stderr)

        with tempfile.TemporaryDirectory() as tmp:
            bin_dir = Path(tmp) / "bin"
            dry = subprocess.run(
                [
                    "sh",
                    str(INSTALL_SH),
                    "--dry-run",
                    "--version",
                    "v1.2.2",
                    "--bin-dir",
                    str(bin_dir),
                    "--client",
                    "claude",
                ],
                cwd=ROOT,
                capture_output=True,
                text=True,
            )
            self.assertEqual(dry.returncode, 0, dry.stderr)
            self.assertIn("releases/download/v1.2.2/agent-body-", dry.stdout)
            self.assertIn("init --profile core --client claude", dry.stdout)
            self.assertFalse(bin_dir.exists(), "--dry-run must not create bin_dir")

    def test_install_script_local_tarball_verifies_sha256_and_installs(self) -> None:
        with tempfile.TemporaryDirectory() as tmp:
            tmp_path = Path(tmp)
            dist_dir = tmp_path / "dist"
            dist_dir.mkdir()
            dummy_bin = dist_dir / "agent-body"
            dummy_bin.write_text("#!/usr/bin/env sh\necho 'agent-body test-stub'\n", encoding="utf-8")
            dummy_bin.chmod(dummy_bin.stat().st_mode | stat.S_IXUSR)

            pkg = subprocess.run(
                [
                    sys.executable,
                    str(PACKAGE_PY),
                    "--dist",
                    str(dist_dir),
                    "--target",
                    "x86_64-unknown-linux-gnu",
                    "--asset-name",
                    "agent-body-test.tar.gz",
                    "--source-date-epoch",
                    "1700000000",
                    "--binaries",
                    "agent-body",
                ],
                cwd=ROOT,
                capture_output=True,
                text=True,
            )
            self.assertEqual(pkg.returncode, 0, pkg.stderr)

            tar_path = dist_dir / "agent-body-test.tar.gz"
            bin_dir = tmp_path / "installed_bin"
            res = subprocess.run(
                [
                    "sh",
                    str(INSTALL_SH),
                    "--tarball",
                    str(tar_path),
                    "--bin-dir",
                    str(bin_dir),
                    "--no-init",
                ],
                cwd=ROOT,
                capture_output=True,
                text=True,
            )
            self.assertEqual(res.returncode, 0, res.stderr + res.stdout)
            installed = bin_dir / "agent-body"
            self.assertTrue(installed.is_file())
            self.assertTrue(os.access(installed, os.X_OK))
            run_stub = subprocess.run([str(installed)], capture_output=True, text=True)
            self.assertEqual(run_stub.returncode, 0)
            self.assertIn("agent-body test-stub", run_stub.stdout)

    def test_install_script_fails_closed_on_sha256_mismatch(self) -> None:
        with tempfile.TemporaryDirectory() as tmp:
            tmp_path = Path(tmp)
            dist_dir = tmp_path / "dist"
            dist_dir.mkdir()
            dummy_bin = dist_dir / "agent-body"
            dummy_bin.write_text("#!/usr/bin/env sh\necho ok\n", encoding="utf-8")
            dummy_bin.chmod(0o755)

            subprocess.run(
                [
                    sys.executable,
                    str(PACKAGE_PY),
                    "--dist",
                    str(dist_dir),
                    "--target",
                    "x86_64-unknown-linux-gnu",
                    "--asset-name",
                    "agent-body-bad.tar.gz",
                    "--source-date-epoch",
                    "1700000000",
                    "--binaries",
                    "agent-body",
                ],
                cwd=ROOT,
                check=True,
                capture_output=True,
                text=True,
            )

            sha_path = dist_dir / "agent-body-bad.tar.gz.sha256"
            sha_path.write_text(("0" * 64) + "  agent-body-bad.tar.gz\n", encoding="utf-8")

            bin_dir = tmp_path / "installed_bin"
            res = subprocess.run(
                [
                    "sh",
                    str(INSTALL_SH),
                    "--tarball",
                    str(dist_dir / "agent-body-bad.tar.gz"),
                    "--bin-dir",
                    str(bin_dir),
                    "--no-init",
                ],
                cwd=ROOT,
                capture_output=True,
                text=True,
            )
            self.assertNotEqual(res.returncode, 0)
            self.assertIn("SHA-256 mismatch", res.stderr)
            self.assertFalse((bin_dir / "agent-body").exists())


if __name__ == "__main__":
    unittest.main()
