#!/usr/bin/env python3
"""Verify CLI flags documented in Markdown fenced bash/sh blocks against the built agent-body binary."""

from __future__ import annotations

import os
import re
import shlex
import shutil
import subprocess
import sys
from pathlib import Path
from typing import Dict, List, Optional, Set, Tuple

ROOT = Path(__file__).resolve().parent.parent

FENCE_OPEN_RE = re.compile(r"^\s*```(bash|sh)\b", re.IGNORECASE)
FENCE_CLOSE_RE = re.compile(r"^\s*```\s*$")
HELP_CMD_RE = re.compile(r"^\s{2,}([a-z][a-z0-9_-]*)\s{2,}")
HELP_FLAG_RE = re.compile(r"(?:^|[\s,])(--[a-zA-Z0-9][a-zA-Z0-9_-]*)(?:\s+<[^>]+>)?")
HELP_FLAG_WITH_VAL_RE = re.compile(r"(?:^|[\s,])(--[a-zA-Z0-9][a-zA-Z0-9_-]*)\s+<[^>]+>")
SHORT_FLAG_WITH_VAL_RE = re.compile(r"(?:^|\s)(-[a-zA-Z]),\s+--[a-zA-Z0-9][a-zA-Z0-9_-]*\s+<[^>]+>")

BINARY_NAMES = {
    "agent-body",
    "./agent-body",
    "./target/debug/agent-body",
    "./target/release/agent-body",
}


def find_binary() -> Optional[str]:
    candidates = [
        ROOT / "target" / "debug" / "agent-body",
        ROOT / "target" / "release" / "agent-body",
    ]
    for path in candidates:
        if path.is_file() and os.access(path, os.X_OK):
            return str(path)
    return shutil.which("agent-body")


def parse_help(text: str) -> Tuple[Set[str], Set[str], Set[str]]:
    """Return (subcommands, all_long_flags, value_taking_flags)."""
    subcommands: Set[str] = set()
    flags: Set[str] = {"--help"}
    value_flags: Set[str] = set()

    section = ""
    for line in text.splitlines():
        stripped = line.strip()
        if stripped.endswith(":") and not line.startswith(" "):
            section = stripped[:-1].lower()
            continue
        if section == "commands":
            m = HELP_CMD_RE.match(line)
            if m and m.group(1) != "help":
                subcommands.add(m.group(1))
        elif "options" in section or section == "arguments":
            for m in HELP_FLAG_RE.finditer(line):
                flags.add(m.group(1))
            for m in HELP_FLAG_WITH_VAL_RE.finditer(line):
                value_flags.add(m.group(1))
            for m in SHORT_FLAG_WITH_VAL_RE.finditer(line):
                value_flags.add(m.group(1))
    return subcommands, flags, value_flags


class HelpCache:
    def __init__(self, binary: str) -> None:
        self.binary = binary
        self._cache: Dict[Tuple[str, ...], Tuple[Set[str], Set[str], Set[str]]] = {}

    def get(self, subcmds: Tuple[str, ...]) -> Optional[Tuple[Set[str], Set[str], Set[str]]]:
        if subcmds in self._cache:
            return self._cache[subcmds]
        cmd = [self.binary, *subcmds, "--help"]
        try:
            proc = subprocess.run(
                cmd,
                capture_output=True,
                text=True,
                timeout=10,
                check=False,
            )
        except Exception:
            return None
        if proc.returncode != 0:
            return None
        parsed = parse_help(proc.stdout)
        self._cache[subcmds] = parsed
        return parsed


def split_shell_segments(line: str) -> List[str]:
    """Split a shell line on unquoted |, &&, ||, ; and strip unquoted # comments."""
    segments: List[str] = []
    buf: List[str] = []
    quote: Optional[str] = None
    escaped = False
    i = 0
    n = len(line)
    while i < n:
        ch = line[i]
        if escaped:
            buf.append(ch)
            escaped = False
            i += 1
            continue
        if ch == "\\" and quote != "'":
            buf.append(ch)
            escaped = True
            i += 1
            continue
        if quote:
            buf.append(ch)
            if ch == quote:
                quote = None
            i += 1
            continue
        if ch in ("'", '"'):
            quote = ch
            buf.append(ch)
            i += 1
            continue
        if ch == "#":
            # Only treat as comment at start of line or preceded by whitespace
            if i == 0 or line[i - 1].isspace():
                break
        if ch == ";":
            seg = "".join(buf).strip()
            if seg:
                segments.append(seg)
            buf = []
            i += 1
            continue
        if ch in ("|", "&"):
            if i + 1 < n and line[i + 1] == ch:
                seg = "".join(buf).strip()
                if seg:
                    segments.append(seg)
                buf = []
                i += 2
                continue
            if ch == "|":
                seg = "".join(buf).strip()
                if seg:
                    segments.append(seg)
                buf = []
                i += 1
                continue
        buf.append(ch)
        i += 1
    seg = "".join(buf).strip()
    if seg:
        segments.append(seg)
    return segments


def iter_doc_files() -> List[Path]:
    files: List[Path] = []
    for top in ("README.md", "INSTALL.md", "EVOLUTION_GUIDE.md"):
        top_path = ROOT / top
        if top_path.is_file():
            files.append(top_path)
    for sub in ("arch", "best_practices"):
        sub_dir = ROOT / "docs" / sub
        if sub_dir.is_dir():
            files.extend(sorted(sub_dir.glob("*.md")))
    manual_dir = ROOT / "docs" / "manual"
    if manual_dir.is_dir():
        files.extend(sorted(manual_dir.glob("*.md")))
    skills_dir = ROOT / "skills"
    if skills_dir.is_dir():
        files.extend(sorted(skills_dir.glob("*/SKILL.md")))
        files.extend(sorted(skills_dir.glob("*/references/*.md")))
    return files


def iter_commands(path: Path) -> List[Tuple[int, str]]:
    """Return list of (start_line_no, command_segment) from fenced bash/sh blocks."""
    results: List[Tuple[int, str]] = []
    in_block = False
    lines = path.read_text(encoding="utf-8", errors="replace").splitlines()
    i = 0
    while i < len(lines):
        line = lines[i]
        if not in_block:
            if FENCE_OPEN_RE.match(line):
                in_block = True
            i += 1
            continue
        if FENCE_CLOSE_RE.match(line):
            in_block = False
            i += 1
            continue

        start_line = i + 1
        combined = line
        while combined.rstrip().endswith("\\") and i + 1 < len(lines):
            combined = combined.rstrip()[:-1] + " " + lines[i + 1].lstrip()
            i += 1
        i += 1

        stripped = combined.strip()
        if not stripped or stripped.startswith("#"):
            continue
        if stripped.startswith("$ "):
            stripped = stripped[2:].lstrip()

        for seg in split_shell_segments(stripped):
            if "agent-body" in seg:
                results.append((start_line, seg))
    return results


def normalize_token(tok: str) -> str:
    """Strip optional doc brackets like [--json] or [--out <PATH>]."""
    while tok.startswith("[") and tok.endswith("]") and len(tok) > 2:
        tok = tok[1:-1]
    if tok.startswith("[--"):
        tok = tok[1:]
    if tok.endswith("]") and not tok.startswith("[") and "[" not in tok:
        tok = tok[:-1]
    return tok


def tokenize_segment(seg: str) -> Optional[List[str]]:
    # Handle unbalanced brackets in doc templates gracefully before shlex
    try:
        tokens = shlex.split(seg, comments=False, posix=True)
    except ValueError:
        tokens = seg.split()
    if not tokens:
        return None
    # Strip env assignments like RUST_LOG=info before the binary
    idx = 0
    while idx < len(tokens) and "=" in tokens[idx] and not tokens[idx].startswith("-"):
        key = tokens[idx].split("=", 1)[0]
        if key.isidentifier():
            idx += 1
        else:
            break
    if idx >= len(tokens):
        return None
    first = tokens[idx]
    if first not in BINARY_NAMES and not first.endswith("/agent-body"):
        return None
    return [normalize_token(t) for t in tokens[idx + 1 :]]


def is_placeholder_flag(flag: str) -> bool:
    if flag in ("--", "---"):
        return True
    if "<" in flag or ">" in flag or "..." in flag or "*" in flag:
        return True
    return False


def main() -> int:
    binary = find_binary()
    if not binary:
        print("ERROR: agent-body binary not found (build target/debug/agent-body first)", file=sys.stderr)
        return 2

    cache = HelpCache(binary)
    root_help = cache.get(())
    if not root_help:
        print(f"ERROR: failed to run {binary} --help", file=sys.stderr)
        return 2

    files = iter_doc_files()
    total_commands = 0
    total_flags = 0
    errors: List[str] = []

    for md_path in files:
        rel = md_path.relative_to(ROOT)
        for line_no, seg in iter_commands(md_path):
            tokens = tokenize_segment(seg)
            if tokens is None:
                continue
            total_commands += 1

            # Walk subcommand chain using clap --help
            subcmds: List[str] = []
            cur_help = root_help
            root_global_flags = root_help[1]
            idx = 0
            while idx < len(tokens):
                tok = tokens[idx]
                if tok == "--":
                    break
                if tok in ("-c", "--config") and len(subcmds) == 0:
                    idx += 2
                    continue
                if tok.startswith("-"):
                    break
                if tok in cur_help[0]:
                    next_help = cache.get((*subcmds, tok))
                    if next_help is not None:
                        subcmds.append(tok)
                        cur_help = next_help
                        idx += 1
                        continue
                break

            # v1.7.2: nested subcommand typo / ghost-command detection (e.g. `demo scene-8`).
            if subcmds and cur_help[0] and idx < len(tokens):
                nxt = tokens[idx]
                if (
                    re.match(r"^[a-z][a-z0-9_-]*$", nxt)
                    and nxt not in cur_help[0]
                    and nxt != "help"
                ):
                    errors.append(
                        f"{rel}:{line_no}: {seg} -> unknown subcommand '{nxt}' under '{' '.join(subcmds)}'"
                    )
                    continue

            valid_flags = cur_help[1] | root_global_flags
            value_flags = cur_help[2] | root_help[2]

            # If we have no subcommands resolved yet and first token looks like a subcommand,
            # flag unknown top-level subcommand only if it isn't a flag/placeholder.
            if not subcmds and tokens:
                first_tok = tokens[0]
                if (
                    first_tok
                    and not first_tok.startswith("-")
                    and not first_tok.startswith("<")
                    and re.match(r"^[a-z][a-z0-9_-]*$", first_tok)
                    and first_tok not in root_help[0]
                ):
                    errors.append(
                        f"{rel}:{line_no}: {seg} -> unknown subcommand '{first_tok}'"
                    )
                    continue

            # Inspect all --flags in the remaining tokens
            j = 0
            skip_next = False
            while j < len(tokens):
                tok = tokens[j]
                if skip_next:
                    skip_next = False
                    j += 1
                    continue
                if tok == "--":
                    break
                if tok.startswith("--"):
                    flag = tok.split("=", 1)[0]
                    if is_placeholder_flag(flag):
                        j += 1
                        continue
                    total_flags += 1
                    if flag not in valid_flags:
                        sub_label = " ".join(subcmds) if subcmds else "<root>"
                        errors.append(
                            f"{rel}:{line_no}: agent-body {sub_label} -> unknown flag {flag} (in: {seg})"
                        )
                    elif "=" not in tok and flag in value_flags:
                        skip_next = True
                elif tok in value_flags:
                    skip_next = True
                j += 1

    if errors:
        print(f"CLI doc flag verification FAILED ({len(errors)} issue(s)):", file=sys.stderr)
        for err in errors:
            print(f"  {err}", file=sys.stderr)
        return 1

    print(
        f"CLI doc flag verification OK: {len(files)} files, "
        f"{total_commands} agent-body command(s), {total_flags} flag(s) verified."
    )
    return 0


if __name__ == "__main__":
    raise SystemExit(main())
