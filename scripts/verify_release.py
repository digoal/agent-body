#!/usr/bin/env python3
"""Verify Agent Body release asset bundles and SHA-256 checksums."""

from __future__ import annotations

import argparse
import hashlib
import json
import re
import sys
from pathlib import Path


def sha256(path: Path) -> str:
    digest = hashlib.sha256()
    with path.open("rb") as handle:
        for chunk in iter(lambda: handle.read(1024 * 1024), b""):
            digest.update(chunk)
    return digest.hexdigest()


def parse_sha256_for_asset(content: str, asset_name: str) -> str | None:
    gnu_re = re.compile(r"^([0-9a-fA-F]{64})\s+\*?(.+?)\s*$")
    bsd_re = re.compile(r"^SHA256\s+\((.+?)\)\s*=\s*([0-9a-fA-F]{64})\s*$")
    for raw_line in content.splitlines():
        line = raw_line.strip()
        if not line:
            continue
        m_gnu = gnu_re.match(line)
        if m_gnu:
            digest, recorded = m_gnu.group(1).lower(), m_gnu.group(2).strip()
        else:
            m_bsd = bsd_re.match(line)
            if not m_bsd:
                continue
            recorded, digest = m_bsd.group(1).strip(), m_bsd.group(2).lower()
        normalized = recorded.lstrip("./") if recorded.startswith("./") else recorded
        if normalized == asset_name or Path(normalized).name == asset_name:
            return digest
    return None


def verify_asset(asset: Path, unsigned: bool = False) -> list[str]:
    errors: list[str] = []
    required = [
        asset,
        Path(f"{asset}.sha256"),
        Path(f"{asset}.sbom.json"),
        Path(f"{asset}.smoke.json"),
    ]
    if not unsigned:
        required.extend(
            [
                Path(f"{asset}.sig"),
                Path(f"{asset}.pem"),
                Path(f"{asset}.sha256.sig"),
                Path(f"{asset}.sha256.pem"),
                Path(f"{asset}.sbom.json.sig"),
                Path(f"{asset}.sbom.json.pem"),
            ]
        )
    for path in required:
        if not path.is_file() or path.stat().st_size == 0:
            errors.append(f"missing or empty: {path.name}")

    checksum_path = Path(f"{asset}.sha256")
    if asset.is_file() and checksum_path.is_file():
        expected = parse_sha256_for_asset(checksum_path.read_text(encoding="utf-8"), asset.name)
        actual = sha256(asset)
        if expected is None:
            errors.append(f"SHA-256 filename mismatch or missing entry: {asset.name}")
        elif expected != actual:
            errors.append(f"SHA-256 mismatch: {asset.name}")

    sbom_path = Path(f"{asset}.sbom.json")
    if sbom_path.is_file():
        try:
            sbom = json.loads(sbom_path.read_text(encoding="utf-8"))
            if not isinstance(sbom, dict):
                errors.append(f"invalid SBOM object: {sbom_path.name}")
            elif sbom.get("bomFormat") == "CycloneDX" and sbom.get("specVersion"):
                components = sbom.get("components")
                if not isinstance(components, list) or len(components) == 0:
                    errors.append(f"empty CycloneDX SBOM components: {sbom_path.name}")
            elif sbom.get("spdxVersion"):
                packages = sbom.get("packages")
                if not isinstance(packages, list) or len(packages) == 0:
                    errors.append(f"empty SPDX SBOM packages: {sbom_path.name}")
            else:
                errors.append(f"invalid SBOM (expected CycloneDX or SPDX): {sbom_path.name}")
        except Exception as exc:
            errors.append(f"invalid SBOM JSON: {sbom_path.name}: {exc}")

    smoke_path = Path(f"{asset}.smoke.json")
    if smoke_path.is_file():
        try:
            smoke = json.loads(smoke_path.read_text(encoding="utf-8"))
            if smoke.get("smoke_passed") is not True:
                errors.append(f"smoke not passed: {smoke_path.name}")
            if smoke.get("asset") != asset.name:
                errors.append(f"smoke asset mismatch: {smoke_path.name}")
            if not isinstance(smoke.get("target"), str) or not smoke["target"].strip():
                errors.append(f"smoke target missing: {smoke_path.name}")
        except Exception as exc:
            errors.append(f"invalid smoke JSON: {smoke_path.name}: {exc}")
    return errors


def main() -> int:
    parser = argparse.ArgumentParser(description=__doc__)
    parser.add_argument("--dist", default=".", help="directory containing release assets")
    parser.add_argument("--unsigned", action="store_true", help="verify CI artifacts before signing")
    args = parser.parse_args()
    dist = Path(args.dist)
    assets = sorted(dist.glob("agent-body-*.tar.gz"))
    if not assets:
        print(f"ERROR: no agent-body-*.tar.gz assets found in {dist}", file=sys.stderr)
        return 1

    failures: list[str] = []
    for asset in assets:
        errors = verify_asset(asset, unsigned=args.unsigned)
        if errors:
            failures.extend(f"{asset.name}: {error}" for error in errors)
        else:
            state = "unsigned CI artifact" if args.unsigned else "signed release asset"
            print(f"OK: {asset.name} ({state})")
    if failures:
        for failure in failures:
            print(f"ERROR: {failure}", file=sys.stderr)
        return 1
    print(f"OK: {len(assets)} release asset bundles verified")
    return 0


if __name__ == "__main__":
    raise SystemExit(main())
