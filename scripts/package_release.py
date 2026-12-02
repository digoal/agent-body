#!/usr/bin/env python3
"""Create deterministic Agent Body release tarballs and SHA-256 checksums."""

from __future__ import annotations

import argparse
import gzip
import hashlib
import tarfile
from pathlib import Path


def sha256(path: Path) -> str:
    digest = hashlib.sha256()
    with path.open("rb") as handle:
        for chunk in iter(lambda: handle.read(1024 * 1024), b""):
            digest.update(chunk)
    return digest.hexdigest()


def main() -> int:
    parser = argparse.ArgumentParser(description=__doc__)
    parser.add_argument("--dist", required=True, type=Path)
    parser.add_argument("--target", required=True)
    parser.add_argument("--asset-name", required=True)
    parser.add_argument("--source-date-epoch", required=True, type=int)
    parser.add_argument("--binaries", nargs="+", required=True)
    args = parser.parse_args()

    if not args.asset_name.endswith(".tar.gz") or Path(args.asset_name).name != args.asset_name:
        parser.error("--asset-name must be a plain *.tar.gz filename")
    if args.source_date_epoch < 0:
        parser.error("--source-date-epoch must be >= 0")
    if len(args.binaries) != len(set(args.binaries)):
        parser.error("--binaries must be unique")

    dist = args.dist
    sources: dict[str, Path] = {}
    for name in args.binaries:
        if Path(name).name != name:
            parser.error(f"invalid binary name: {name}")
        source = dist / name
        if not source.is_file():
            parser.error(f"missing binary: {source}")
        sources[name] = source

    asset = dist / args.asset_name
    with asset.open("wb") as raw:
        with gzip.GzipFile(filename="", mode="wb", fileobj=raw, mtime=0) as compressed:
            with tarfile.open(fileobj=compressed, mode="w", format=tarfile.USTAR_FORMAT) as archive:
                for name in sorted(sources):
                    info = archive.gettarinfo(str(sources[name]), arcname=name)
                    info.uid = 0
                    info.gid = 0
                    info.uname = ""
                    info.gname = ""
                    info.mtime = args.source_date_epoch
                    info.mode = 0o755
                    with sources[name].open("rb") as handle:
                        archive.addfile(info, handle)

    checksum = f"{sha256(asset)}  {asset.name}\n"
    Path(f"{asset}.sha256").write_text(checksum, encoding="utf-8")
    print(f"OK: {asset} ({args.target})")
    return 0


if __name__ == "__main__":
    raise SystemExit(main())
