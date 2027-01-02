#!/usr/bin/env python3
"""Deterministic evidence-snapshot collector (v7) for Agent Body retrospectives.

Collects objective repository, manifest, dual-floor LOC trajectory & post-Eagle rebound,
effective SPI surface (core + capabilities.rs supertraits), hotspot LOC probes,
MCP surface (core vs full + hidden M2 params), half-wired runtime/security parity probes
(fencing write/release vs CLI bypass, SleepCompaction wiring), onboarding ghost CLI commands,
release-note & outreach version staleness, stop-loss red-line breaches, local runtime/DB
parity drift, roadmap split-brain & ADR contradiction checks, documented CLI usages vs the
working tree and the latest released tag (ghost subcommands/flags), buildability of
`workspace.exclude` crates, `config.example.toml` key drift, round-7 static probes, and
optional live GitHub traction signals.
"""

from __future__ import annotations

import argparse
import json
import os
import re
import shutil
import sqlite3
import ssl
import statistics
import subprocess
import sys
import urllib.error
import urllib.request
from datetime import date, datetime, timedelta, timezone
from pathlib import Path
from typing import Any, Iterator

try:
    import tomllib  # Python 3.11+
except ImportError:
    tomllib = None  # type: ignore[assignment]

ROOT = Path(__file__).resolve().parents[3]
CST = timezone(timedelta(hours=8))
GITHUB_API_BASE = "https://api.github.com/repos/digoal/agent-body"
RUST_TREES = ("src", "kernel", "contrib", "distributions")
POST_EAGLE_FLOOR_COMMIT = "b01af04"
POST_EAGLE_FLOOR_FALLBACK = 140982


def run_cmd(args: list[str], cwd: Path = ROOT, timeout: int = 20) -> tuple[int, str, str]:
    try:
        proc = subprocess.run(
            args,
            cwd=str(cwd),
            capture_output=True,
            text=True,
            timeout=timeout,
            check=False,
        )
        return proc.returncode, proc.stdout.strip(), proc.stderr.strip()
    except Exception as exc:
        return 1, "", str(exc)


def read_text_safe(path: Path) -> str:
    if not path.exists():
        return ""
    return path.read_text(encoding="utf-8")


def prod_part(text: str) -> str:
    m = re.search(r"(?m)^#\[cfg\(test\)\]", text)
    return text[: m.start()] if m else text


def iter_rust_files(*trees: str) -> Iterator[Path]:
    for tree in trees or RUST_TREES:
        base = ROOT / tree
        if not base.exists():
            continue
        for p in base.rglob("*.rs"):
            if "target" not in p.parts:
                yield p


def count_prod_callers(
    fn_names: tuple[str, ...],
    *,
    exclude_files: set[str] | None = None,
) -> dict[str, Any]:
    """Count non-test callers of function(s) across all Rust trees, excluding defs/re-exports."""
    exclude = exclude_files or set()
    call_pat = re.compile(r"\b(" + "|".join(re.escape(n) for n in fn_names) + r")\s*(?:::<[^>]+>)?\s*\(")
    def_pat = re.compile(r"\b(?:pub(?:\([^)]*\))?\s+)?fn\s+(" + "|".join(re.escape(n) for n in fn_names) + r")\b")
    hits: list[str] = []
    for p in iter_rust_files():
        rel = str(p.relative_to(ROOT))
        if rel in exclude:
            continue
        prod = prod_part(read_text_safe(p))
        for lineno, line in enumerate(prod.splitlines(), start=1):
            stripped = line.strip()
            if stripped.startswith(("//", "///", "//!")):
                continue
            if def_pat.search(line) or stripped.startswith("pub use "):
                continue
            # Ignore direct forwarding shim inside canonical.rs itself
            if (
                rel == "src/storage/canonical.rs"
                and "fn flush_audit_outbox(" in prod
                and "flush_audit_outbox_store(provider, outbox_path)" in line
            ):
                continue
            if call_pat.search(line):
                hits.append(f"{rel}:{lineno}")
    return {"count": len(hits), "sites": hits}


def find_latest_retro_file() -> Path | None:
    retro_dir = ROOT / "docs" / "retrospective"
    if not retro_dir.exists():
        return None
    candidates = sorted(
        p
        for p in retro_dir.iterdir()
        if p.is_file() and re.match(r"^\d{4}-\d{2}-\d{2}-.+\.md$", p.name)
    )
    return candidates[-1] if candidates else None


def detect_baseline_commit(latest_retro: Path | None) -> str | None:
    if latest_retro is not None:
        text = read_text_safe(latest_retro)
        m = re.search(r"(?:main@|HEAD(?:\s+at)?\s*:?\s*`)?([0-9a-f]{7,40})\b", text)
        if m:
            sha = m.group(1)
            rc, out, _ = run_cmd(["git", "rev-parse", "--verify", sha])
            if rc == 0 and out:
                return out
        rc, out, _ = run_cmd(
            ["git", "log", "-n", "1", "--format=%H", "--", str(latest_retro.relative_to(ROOT))]
        )
        if rc == 0 and out:
            return out
    rc, out, _ = run_cmd(["git", "rev-list", "--max-parents=0", "HEAD"])
    if rc == 0 and out:
        return out.splitlines()[0]
    return None


def collect_git(since_rev: str | None) -> dict[str, Any]:
    _, branch, _ = run_cmd(["git", "rev-parse", "--abbrev-ref", "HEAD"])
    _, head_sha, _ = run_cmd(["git", "rev-parse", "HEAD"])
    _, head_short, _ = run_cmd(["git", "rev-parse", "--short", "HEAD"])
    _, head_date, _ = run_cmd(["git", "show", "-s", "--format=%ci", "HEAD"])
    _, status_out, _ = run_cmd(["git", "status", "--porcelain"])
    _, tags_out, _ = run_cmd(["git", "tag", "-l", "--sort=-creatordate"])

    latest_retro = find_latest_retro_file()
    baseline = since_rev or detect_baseline_commit(latest_retro)

    commits_since: list[dict[str, str]] = []
    shortstat_since = ""
    historical_retro_mutations: list[str] = []
    if baseline:
        rc, log_out, _ = run_cmd(
            ["git", "log", "--oneline", "--no-decorate", f"{baseline}..HEAD"]
        )
        if rc == 0 and log_out:
            for line in log_out.splitlines():
                parts = line.split(" ", 1)
                commits_since.append(
                    {"sha": parts[0], "subject": parts[1] if len(parts) > 1 else ""}
                )
        rc, stat_out, _ = run_cmd(["git", "diff", "--shortstat", f"{baseline}..HEAD"])
        if rc == 0:
            shortstat_since = stat_out
        rc, mut_out, _ = run_cmd(
            [
                "git",
                "diff",
                "--diff-filter=M",
                "--name-only",
                f"{baseline}..HEAD",
                "--",
                "docs/retrospective/",
            ]
        )
        if rc == 0 and mut_out:
            for path_str in mut_out.splitlines():
                name = Path(path_str).name
                if re.match(r"^\d{4}-\d{2}-\d{2}-.+\.md$", name):
                    historical_retro_mutations.append(path_str)

    return {
        "branch": branch,
        "head_sha": head_sha,
        "head_short": head_short,
        "head_date": head_date,
        "dirty_files_count": len(status_out.splitlines()) if status_out else 0,
        "local_tags": tags_out.splitlines() if tags_out else [],
        "latest_retro_file": str(latest_retro.relative_to(ROOT)) if latest_retro else None,
        "since_commit": baseline[:12] if baseline else None,
        "since_commit_full": baseline,
        "commits_since_count": len(commits_since),
        "commits_since": commits_since,
        "diff_shortstat_since": shortstat_since,
        "historical_retro_mutations": historical_retro_mutations,
    }


def _count_tree_loc(subtree: str) -> dict[str, int]:
    files = 0
    lines = 0
    for p in iter_rust_files(subtree):
        files += 1
        lines += len(read_text_safe(p).splitlines())
    return {"files": files, "lines": lines}


def _count_rust_loc_at_rev(rev: str) -> int | None:
    rc, ls_out, _ = run_cmd(
        ["git", "ls-tree", "-r", "-z", "--name-only", rev, "--", *RUST_TREES],
        timeout=30,
    )
    if rc != 0:
        return None
    paths = [
        p
        for p in ls_out.split("\0")
        if p and p.endswith(".rs") and "target/" not in p
    ]
    if not paths:
        return 0
    batch_input = "".join(f"{rev}:{p}\n" for p in paths)
    try:
        proc = subprocess.run(
            ["git", "cat-file", "--batch"],
            cwd=str(ROOT),
            input=batch_input.encode("utf-8"),
            capture_output=True,
            timeout=30,
            check=False,
        )
    except Exception:
        return None
    if proc.returncode != 0:
        return None
    raw = proc.stdout
    pos = 0
    total = 0
    raw_len = len(raw)
    while pos < raw_len:
        nl = raw.find(b"\n", pos)
        if nl == -1:
            break
        header = raw[pos:nl].decode("utf-8", errors="replace").split()
        pos = nl + 1
        if len(header) >= 3 and header[1] == "blob":
            size = int(header[2])
            blob = raw[pos : pos + size]
            total += len(blob.splitlines())
            pos += size + 1
    return total


def _collect_loc_trajectory(baseline_commit: str | None, current_lines: int) -> dict[str, Any]:
    if not baseline_commit:
        return {"available": False}
    baseline_lines = _count_rust_loc_at_rev(baseline_commit)
    if baseline_lines is None:
        return {"available": False}

    rc, rev_out, _ = run_cmd(
        ["git", "rev-list", "--first-parent", "--reverse", f"{baseline_commit}..HEAD"]
    )
    revs = rev_out.splitlines() if (rc == 0 and rev_out) else []
    min_lines = baseline_lines
    min_commit = baseline_commit[:7]
    for sha in revs[-60:]:
        rc_d, diff_out, _ = run_cmd(
            ["git", "diff", "--numstat", baseline_commit, sha, "--", *RUST_TREES]
        )
        if rc_d != 0:
            continue
        delta = 0
        for row in diff_out.splitlines():
            parts = row.split("\t", 2)
            if len(parts) != 3:
                continue
            add_s, del_s, path_s = parts
            if not path_s.endswith(".rs") or "target/" in path_s or add_s == "-" or del_s == "-":
                continue
            delta += int(add_s) - int(del_s)
        total_at_sha = baseline_lines + delta
        if total_at_sha < min_lines:
            min_lines = total_at_sha
            min_commit = sha[:7]

    if current_lines < min_lines:
        min_lines = current_lines
        _, head_short, _ = run_cmd(["git", "rev-parse", "--short", "HEAD"])
        min_commit = head_short or min_commit

    rebound = current_lines - min_lines
    post_eagle_floor = _count_rust_loc_at_rev(POST_EAGLE_FLOOR_COMMIT) or POST_EAGLE_FLOOR_FALLBACK
    rebound_from_post_eagle = current_lines - post_eagle_floor
    return {
        "available": True,
        "baseline_lines": baseline_lines,
        "current_lines": current_lines,
        "net_delta_since_baseline": current_lines - baseline_lines,
        "min_lines_since_baseline": min_lines,
        "min_lines_commit": min_commit,
        "rebound_from_min_lines": rebound,
        "rebound_breaches_1000l": rebound > 1000,
        "post_eagle_floor_commit": POST_EAGLE_FLOOR_COMMIT,
        "post_eagle_floor_lines": post_eagle_floor,
        "rebound_from_post_eagle_floor": rebound_from_post_eagle,
        "rebound_from_post_eagle_breaches_1000l": rebound_from_post_eagle > 1000,
    }


def _count_storage_capabilities() -> dict[str, Any]:
    cap_text = prod_part(read_text_safe(ROOT / "src" / "storage" / "capabilities.rs"))
    traits = re.findall(r"(?m)^pub\s+trait\s+([A-Za-z0-9_]+)\b", cap_text)
    method_count = 0
    for m in re.finditer(r"(?m)^pub\s+trait\s+[A-Za-z0-9_]+\b[^{]*\{", cap_text):
        brace_idx = cap_text.find("{", m.start())
        if brace_idx == -1:
            continue
        blk = extract_balanced_block(cap_text, brace_idx, "{", "}")
        method_count += len(re.findall(r"(?m)^ {4}fn\s+[a-z0-9_]+\s*\(", blk))
    return {
        "traits_count": len(traits),
        "traits": traits,
        "methods_count": method_count,
    }


def _collect_hotspot_loc() -> dict[str, int]:
    hooks_dir = ROOT / "src" / "hooks"
    shell_guard_lines = sum(
        len(read_text_safe(p).splitlines())
        for p in sorted(hooks_dir.glob("shell_guard*.rs"))
        if p.is_file()
    ) if hooks_dir.exists() else 0

    hypergraph_paths: list[Path] = []
    fe_dir = ROOT / "src" / "fact" / "frame_evolution"
    if fe_dir.exists():
        hypergraph_paths.extend(sorted(fe_dir.glob("*.rs")))
    for rel in (
        "src/storage/sqlite_provider/frames.rs",
        "src/storage/pg_provider/frames.rs",
        "src/storage/duckdb_provider/frames.rs",
        "src/storage/frames_facade.rs",
        "src/cli_handlers/memory_frames.rs",
        "src/web/parity_api/frame_endpoints.rs",
        "examples/hypergraph_eval.rs",
    ):
        hypergraph_paths.append(ROOT / rel)
    hypergraph_lines = sum(
        len(read_text_safe(p).splitlines())
        for p in hypergraph_paths
        if p.is_file()
    )
    return {
        "shell_guard_lines": shell_guard_lines,
        "hypergraph_lines": hypergraph_lines,
    }


def collect_manifest_and_loc(baseline_commit: str | None = None) -> dict[str, Any]:
    rc, out, err = run_cmd([sys.executable, "scripts/evolution_manifest.py", "--json"])
    manifest: dict[str, Any] = {}
    if rc == 0 and out:
        parsed = json.loads(out)
        manifest = {
            "app_version": parsed.get("app_version"),
            "bench_spec_version": parsed.get("bench_spec_version"),
            "counts": parsed.get("counts", {}),
        }
    else:
        manifest = {"error": err or "failed to run evolution_manifest.py"}

    by_dir = {
        "src": _count_tree_loc("src"),
        "src/audit/eagle": _count_tree_loc("src/audit/eagle"),
        "kernel": _count_tree_loc("kernel"),
        "contrib": _count_tree_loc("contrib"),
        "distributions": _count_tree_loc("distributions"),
    }
    total_files = sum(by_dir[k]["files"] for k in RUST_TREES)
    total_lines = sum(by_dir[k]["lines"] for k in RUST_TREES)
    trajectory = _collect_loc_trajectory(baseline_commit, total_lines)
    storage_cap = _count_storage_capabilities()
    nominal_spi = int(manifest.get("counts", {}).get("spi_methods") or 0)
    effective_spi_total = nominal_spi + storage_cap["methods_count"]
    hotspots = _collect_hotspot_loc()

    return {
        "manifest": manifest,
        "storage_capabilities": storage_cap,
        "effective_spi_methods_total": effective_spi_total,
        "hotspots": hotspots,
        "rust_code": {
            "files": total_files,
            "lines": total_lines,
            "by_dir": by_dir,
            "trajectory": trajectory,
        },
    }


def extract_balanced_block(text: str, start_idx: int, open_ch: str, close_ch: str) -> str:
    depth = 0
    for i in range(start_idx, len(text)):
        ch = text[i]
        if ch == open_ch:
            depth += 1
        elif ch == close_ch:
            depth -= 1
            if depth == 0:
                return text[start_idx : i + 1]
    return ""


def collect_mcp_surface() -> dict[str, Any]:
    defaults_text = read_text_safe(ROOT / "src" / "config" / "defaults.rs")
    m_prof = re.search(
        r"fn\s+default_mcp_profile\(\)\s*->\s*String\s*\{\s*\"([^\"]+)\"", defaults_text
    )
    default_profile = m_prof.group(1) if m_prof else "unknown"

    schemas_text = read_text_safe(ROOT / "src" / "api" / "mcp_schemas.rs")
    m_core = re.search(r"pub\s+const\s+CORE_TOOL_NAMES[^=]*=\s*&\[(.*?)\];", schemas_text, re.S)
    core_tools = re.findall(r'"([^"]+)"', m_core.group(1)) if m_core else []

    m_core_bs = re.search(
        r"pub\s+const\s+CORE_BODY_STATE_ACTIONS[^=]*=\s*&\[(.*?)\];", schemas_text, re.S
    )
    core_body_state_actions = re.findall(r'"([^"]+)"', m_core_bs.group(1)) if m_core_bs else []
    core_profile_enforced = "McpToolProfile::Core => CORE_BODY_STATE_ACTIONS.contains" in schemas_text

    ops_text = read_text_safe(ROOT / "src" / "api" / "mcp_schemas_ops.rs")
    full_body_state_actions: list[str] = []
    body_state_params: list[str] = []
    idx = ops_text.find('"name": "body_state"')
    if idx != -1:
        block_start = ops_text.rfind("serde_json::json!(", 0, idx)
        if block_start != -1:
            block = extract_balanced_block(ops_text, ops_text.find("{", block_start), "{", "}")
            m_enum = re.search(r'"action"\s*:\s*\{[^}]*?"enum"\s*:\s*\[([^\]]+)\]', block, re.S)
            if m_enum:
                full_body_state_actions = re.findall(r'"([^"]+)"', m_enum.group(1))
            elif "ALL_BODY_STATE_ACTIONS" in block:
                schemas_text = read_text_safe(ROOT / "src" / "api" / "mcp_schemas.rs")
                m_const = re.search(
                    r"pub\s+const\s+ALL_BODY_STATE_ACTIONS\s*:\s*&\[&str\]\s*=\s*&\[([^\]]+)\]",
                    schemas_text,
                    re.S,
                )
                if m_const:
                    full_body_state_actions = re.findall(r'"([^"]+)"', m_const.group(1))
            props_pos = block.find('"properties"')
            if props_pos != -1:
                brace_pos = block.find("{", props_pos)
                if brace_pos != -1:
                    props_block = extract_balanced_block(block, brace_pos, "{", "}")
                    body_state_params = re.findall(r'^\s{24}"([a-z0-9_]+)"\s*:', props_block, re.M)
                    if not body_state_params:
                        body_state_params = re.findall(r'"([a-z0-9_]+)"\s*:\s*\{', props_block)

    bs_handlers_path = ROOT / "src" / "api" / "mcp_tools" / "body_state_handlers.rs"
    if not bs_handlers_path.exists():
        bs_handlers_path = ROOT / "src" / "api" / "mcp_tools" / "body_handlers.rs"
    handlers_text = prod_part(read_text_safe(bs_handlers_path))
    body_state_handler_arms = 0
    bs_match_idx = handlers_text.find("fn handle_body_state(")
    if bs_match_idx == -1:
        bs_match_idx = handlers_text.find('"body_state" =>')
    if bs_match_idx != -1:
        arm_block = extract_balanced_block(
            handlers_text, handlers_text.find("{", bs_match_idx), "{", "}"
        )
        m_act = re.search(r"match\s+action(?:\.as_str\(\))?\s*\{", arm_block)
        if m_act:
            act_block = extract_balanced_block(
                arm_block, arm_block.find("{", m_act.start()), "{", "}"
            )
            depth = 0
            top_level_lines: list[str] = []
            for line in act_block.splitlines():
                if depth == 1:
                    top_level_lines.append(line)
                code = _code_only(line)
                depth += code.count("{") - code.count("}")
            top_level_text = "\n".join(top_level_lines)
            for arm_line in re.findall(
                r'^\s*("[a-z0-9_]+"(?:\s*\|\s*"[a-z0-9_]+")*)\s*=>',
                top_level_text,
                re.M,
            ):
                body_state_handler_arms += len(re.findall(r'"([a-z0-9_]+)"', arm_line))

    wf_handlers_path = ROOT / "src" / "api" / "mcp_tools" / "workforce_handlers.rs"
    if wf_handlers_path.exists():
        wf_text = prod_part(read_text_safe(wf_handlers_path))
        wf_idx = wf_text.find("fn dispatch_workforce_action(")
        if wf_idx != -1:
            wf_block = extract_balanced_block(
                wf_text, wf_text.find("{", wf_idx), "{", "}"
            )
            m_wf_act = re.search(r"match\s+action(?:\.as_str\(\))?\s*\{", wf_block)
            if m_wf_act:
                wf_act_block = extract_balanced_block(
                    wf_block, wf_block.find("{", m_wf_act.start()), "{", "}"
                )
                for arm_line in re.findall(
                    r'^\s*("[a-z0-9_]+"(?:\s*\|\s*"[a-z0-9_]+")*)\s*=>',
                    wf_act_block,
                    re.M,
                ):
                    body_state_handler_arms += len(re.findall(r'"([a-z0-9_]+)"', arm_line))

    awaken_handlers_path = ROOT / "src" / "api" / "mcp_tools" / "awaken_handlers.rs"
    if awaken_handlers_path.exists():
        aw_text = prod_part(read_text_safe(awaken_handlers_path))
        aw_idx = aw_text.find("fn dispatch_awaken_action(")
        if aw_idx != -1:
            aw_block = extract_balanced_block(
                aw_text, aw_text.find("{", aw_idx), "{", "}"
            )
            m_aw_act = re.search(r"match\s+action(?:\.as_str\(\))?\s*\{", aw_block)
            if m_aw_act:
                aw_act_block = extract_balanced_block(
                    aw_block, aw_block.find("{", m_aw_act.start()), "{", "}"
                )
                for arm_line in re.findall(
                    r'^\s*("[a-z0-9_]+"(?:\s*\|\s*"[a-z0-9_]+")*)\s*=>',
                    aw_act_block,
                    re.M,
                ):
                    body_state_handler_arms += len(re.findall(r'"([a-z0-9_]+)"', arm_line))

    audit_intent_fails_without_feature = (
        "action=audit_pending_intents requires the kernel-runtime feature" in handlers_text
    )

    core_allowed_map: dict[str, set[str]] = {}
    m_cap = re.search(r"fn\s+core_allowed_properties\([^{]*\{", schemas_text)
    if m_cap:
        cap_block = extract_balanced_block(schemas_text, schemas_text.find("{", m_cap.start()), "{", "}")
        for m_arm in re.finditer(r'"([a-z0-9_]+)"\s*=>\s*Some\(&\[(.*?)\]\)', cap_block, re.S):
            core_allowed_map[m_arm.group(1)] = set(re.findall(r'"([^"]+)"', m_arm.group(2)))
    m_bs_core = re.search(r'if\s+tool_name\s*==\s*"body_state"\s*\{', schemas_text)
    if m_bs_core:
        bs_core_block = extract_balanced_block(
            schemas_text, schemas_text.find("{", m_bs_core.start()), "{", "}"
        )
        m_props = re.search(r'"properties"\s*:\s*\{', bs_core_block)
        if m_props:
            props_blk = extract_balanced_block(
                bs_core_block, bs_core_block.find("{", m_props.start()), "{", "}"
            )
            bs_core_props = set(re.findall(r'^\s{24}"([a-z0-9_]+)"\s*:\s*\{', props_blk, re.M))
            if not bs_core_props:
                bs_core_props = {
                    k for k in re.findall(r'"([a-z0-9_]+)"\s*:\s*\{', props_blk) if k != "items"
                }
            core_allowed_map["body_state"] = bs_core_props

    watched_m2_params = (
        ("body_brief", "include_receipt"),
        ("body_memory_search", "include_receipt"),
        ("body_memory_add", "supersedes_id"),
        ("body_memory_add", "expected_version"),
        ("body_state", "retire_id"),
        ("body_state", "history_id"),
        ("body_state", "expected_version"),
        ("body_state", "include_receipt"),
    )
    core_hidden_m2_params: list[str] = []
    schemas_ops_combined = schemas_text + "\n" + ops_text
    for tool_name, param_name in watched_m2_params:
        if f'"{param_name}"' in schemas_ops_combined:
            allowed = core_allowed_map.get(tool_name)
            if allowed is not None and param_name not in allowed:
                core_hidden_m2_params.append(f"{tool_name}.{param_name}")

    return {
        "default_mcp_profile": default_profile,
        "core_tools_count": len(core_tools),
        "core_tools": core_tools,
        "core_profile_enforced_for_body_state": core_profile_enforced,
        "body_state_core_action_count": len(core_body_state_actions),
        "body_state_core_actions": core_body_state_actions,
        "body_state_full_action_count": len(full_body_state_actions),
        "body_state_action_count": len(full_body_state_actions),
        "body_state_actions": full_body_state_actions,
        "body_state_handler_arms": body_state_handler_arms,
        "body_state_param_count": len(body_state_params),
        "body_state_core_param_count": len(core_allowed_map.get("body_state", set())),
        "body_state_audit_pending_requires_opt_in_feature": audit_intent_fails_without_feature,
        "core_hidden_m2_params": core_hidden_m2_params,
        "core_hides_recent_m2_params": bool(core_hidden_m2_params),
    }


def _count_contradiction_writers() -> int:
    writers = 0
    for p in iter_rust_files("src"):
        prod = prod_part(read_text_safe(p))
        for m in re.finditer(r"contradiction_refs\s*:\s*([^,\n}]+)", prod):
            rhs = m.group(1).strip()
            if (
                rhs in ("Vec::new()", "vec![]", "contradiction_refs", "Default::default()")
                or rhs.startswith(("row", "serde_json::", "item.", "Vec<", "Option<"))
            ):
                continue
            writers += 1
        for m in re.finditer(r"\.contradiction_refs\s*=\s*([^;\n]+)", prod):
            rhs = m.group(1).strip()
            if rhs in ("Vec::new()", "vec![]", "Default::default()"):
                continue
            writers += 1
        writers += len(re.findall(r"\.contradiction_refs\.push\(", prod))
    return writers


def _count_downstream_fencing_enforcers() -> dict[str, Any]:
    raw_hits: list[str] = []
    write_guard_sites: list[str] = []
    release_validator_sites: list[str] = []

    write_pat = re.compile(r"\bguard_resource_write(?:_store)?\s*\(")
    release_call_pat = re.compile(r"(?:\brelease_flexible_with_fencing\s*\(|\bverify_lock_id_fencing_token(?:_store)?\s*\()")

    for p in iter_rust_files():
        rel = str(p.relative_to(ROOT))
        if rel.startswith("src/coordination/"):
            continue
        prod = prod_part(read_text_safe(p))
        for lineno, line in enumerate(prod.splitlines(), start=1):
            stripped = line.strip()
            if stripped.startswith(("//", "///", "//!")):
                continue
            loc = f"{rel}:{lineno}"
            if "fencing_token" in line:
                raw_hits.append(loc)
            if write_pat.search(line):
                write_guard_sites.append(loc)
            if not rel.startswith("src/storage/"):
                if release_call_pat.search(line) or "fencing_token mismatch" in line:
                    release_validator_sites.append(loc)

    asset_links_text = prod_part(read_text_safe(ROOT / "src" / "cli_handlers" / "asset_links.rs"))
    m_reg = re.search(r"AssetCommands::Register\s*\{", asset_links_text)
    cli_asset_register_guarded = False
    if m_reg:
        m_arm = asset_links_text.find("=>", m_reg.start())
        if m_arm != -1:
            brace = asset_links_text.find("{", m_arm)
            if brace != -1:
                reg_blk = extract_balanced_block(asset_links_text, brace, "{", "}")
                cli_asset_register_guarded = "guard_resource_write" in reg_blk
                if (
                    not cli_asset_register_guarded
                    and "FactManualEntryService::upsert_asset" in reg_blk
                    and "fencing_token" in reg_blk
                ):
                    manual_entry_text = prod_part(
                        read_text_safe(ROOT / "src" / "fact" / "manual_entry.rs")
                    )
                    cli_asset_register_guarded = "guard_resource_write" in manual_entry_text

    enforcers_count = len(write_guard_sites) + len(release_validator_sites)
    return {
        "count": enforcers_count,
        "sites": write_guard_sites + release_validator_sites,
        "raw_mentions_count": len(raw_hits),
        "write_guards": len(write_guard_sites),
        "write_guard_sites": write_guard_sites,
        "release_validators": len(release_validator_sites),
        "release_validator_sites": release_validator_sites,
        "cli_asset_register_guarded": cli_asset_register_guarded,
    }


def _count_sleep_compaction_callers() -> dict[str, Any]:
    pat = re.compile(r"SleepCompactionOrchestrator::(?:maybe_run_idle_cycle|execute|set_paused|status)\s*\(")
    sites: list[str] = []
    files: set[str] = set()
    for p in iter_rust_files("src"):
        rel = str(p.relative_to(ROOT))
        if rel == "src/memory/sleep_compaction.rs" or rel.startswith("src/benchmark/"):
            continue
        prod = prod_part(read_text_safe(p))
        for lineno, line in enumerate(prod.splitlines(), start=1):
            if line.strip().startswith(("//", "///", "//!")):
                continue
            if pat.search(line):
                files.add(rel)
                sites.append(f"{rel}:{lineno}")
    return {"files_count": len(files), "callsites_count": len(sites), "files": sorted(files)}


def collect_runtime_parity() -> dict[str, Any]:
    roadmap_text = read_text_safe(ROOT / "docs" / "src_doc" / "roadmap-endgame-m0-m4.md")
    checkboxes: dict[str, dict[str, int]] = {}
    current_bucket = "OTHER"
    for line in roadmap_text.splitlines():
        if line.startswith("## 四、M0"):
            current_bucket = "M0"
        elif line.startswith("### M1"):
            current_bucket = "M1"
        elif line.startswith("### M2"):
            current_bucket = "M2"
        elif line.startswith("### M3"):
            current_bucket = "M3"
        elif line.startswith("### M4"):
            current_bucket = "M4"
        elif line.startswith("## 六、"):
            current_bucket = "OTHER"

        if current_bucket in ("M0", "M1", "M2", "M3", "M4"):
            bucket = checkboxes.setdefault(current_bucket, {"checked": 0, "unchecked": 0})
            if re.match(r"^\s*-\s+\[x\]", line, re.I):
                bucket["checked"] += 1
            elif re.match(r"^\s*-\s+\[ \]", line):
                bucket["unchecked"] += 1

    mcp_mod = prod_part(read_text_safe(ROOT / "src" / "api" / "mcp_tools" / "mod.rs"))
    kernel_bridge = prod_part(read_text_safe(ROOT / "src" / "body" / "kernel_runtime.rs"))
    cargo_text = read_text_safe(ROOT / "Cargo.toml")
    policy_text = prod_part(read_text_safe(ROOT / "src" / "body" / "policy.rs"))
    mem_mod = prod_part(read_text_safe(ROOT / "src" / "memory" / "mod.rs"))
    mem_lifecycle = prod_part(read_text_safe(ROOT / "src" / "memory" / "lifecycle.rs"))
    coord_mod = prod_part(read_text_safe(ROOT / "src" / "coordination" / "mod.rs"))
    defaults_text = prod_part(read_text_safe(ROOT / "src" / "config" / "defaults.rs"))

    pdp_arms = len(re.findall(r"Some\(\(", policy_text))
    mem_100k_scans = len(re.findall(r"list_all_memories\(\s*100_000\s*\)", mem_mod))
    default_features_enabled = bool(
        re.search(r'(?m)^default\s*=\s*\[[^\]]*"kernel-runtime"', cargo_text)
    )

    confirm_mentions = 'args.get("confirm")' in policy_text
    confirm_only_rejected = confirm_mentions and "已废除 confirm=true 自确认" in policy_text
    pdp_allows_confirm_self_approval = confirm_mentions and not confirm_only_rejected

    approval_callers = count_prod_callers(("issue_approval_token",))
    outbox_callers = count_prod_callers(("flush_audit_outbox", "flush_audit_outbox_store"))
    fencing_enforcers = _count_downstream_fencing_enforcers()
    sleep_callers = _count_sleep_compaction_callers()

    m_eagle_default = re.search(
        r"token_guard_eagle_remedy_enabled:\s*([a-zA-Z0-9_()]+)", defaults_text
    )
    eagle_default_enabled = (
        m_eagle_default.group(1) == "true" if m_eagle_default else False
    )
    eagle_loc = _count_tree_loc("src/audit/eagle")["lines"]

    return {
        "roadmap_checkboxes": checkboxes,
        "mcp_call_uses_record_best_effort": "AuditLogger::record_best_effort" in mcp_mod,
        "mcp_l2_uses_write_ahead_audit": "call_tool_with_write_ahead_audit" in mcp_mod,
        "mcp_l2_uses_body_kernel": bool(re.search(r"\b(body_kernel|kernel_runtime)\b", mcp_mod)),
        "kernel_runtime_prod_lines": len(kernel_bridge.splitlines()) if kernel_bridge else 0,
        "kernel_runtime_default_enabled": default_features_enabled,
        "pdp_allows_confirm_self_approval": pdp_allows_confirm_self_approval,
        "pdp_rejects_confirm_self_approval": confirm_only_rejected,
        "approval_token_prod_callers": approval_callers["count"],
        "approval_token_prod_caller_sites": approval_callers["sites"],
        "audit_outbox_prod_flush_callers": outbox_callers["count"],
        "audit_outbox_prod_flush_sites": outbox_callers["sites"],
        "fencing_token_uses_process_local_atomic": bool(
            re.search(r"static\s+NEXT_FENCING_TOKEN\s*:\s*AtomicU64", coord_mod)
        ),
        "fencing_token_downstream_enforcers": fencing_enforcers["count"],
        "fencing_token_raw_mentions": fencing_enforcers["raw_mentions_count"],
        "fencing_token_write_guards": fencing_enforcers["write_guards"],
        "fencing_token_write_guard_sites": fencing_enforcers["write_guard_sites"],
        "fencing_token_release_validators": fencing_enforcers["release_validators"],
        "fencing_token_release_validator_sites": fencing_enforcers["release_validator_sites"],
        "fencing_token_cli_asset_register_guarded": fencing_enforcers["cli_asset_register_guarded"],
        "fencing_token_downstream_sites": fencing_enforcers["sites"],
        "sleep_compaction_prod_files": sleep_callers["files_count"],
        "sleep_compaction_prod_callers": sleep_callers["callsites_count"],
        "sleep_compaction_prod_file_list": sleep_callers["files"],
        "pdp_high_risk_match_arms": pdp_arms,
        "memory_list_all_100k_calls": mem_100k_scans,
        "memory_prod_nonempty_contradiction_writers": _count_contradiction_writers(),
        "memory_lifecycle_persists_contradiction_refs": "update_trust" in mem_lifecycle
        or "contradiction_refs" in mem_lifecycle,
        "eagle_default_enabled": eagle_default_enabled,
        "eagle_rs_loc": eagle_loc,
    }


def _detect_roadmap_split_brain(
    roadmap_text: str,
    published_tags: set[str] | None = None,
) -> dict[str, Any]:
    tags = published_tags or set()
    lines = roadmap_text.splitlines()
    m0_lines: list[str] = []
    m1_lines: list[str] = []
    m2_lines: list[str] = []
    queue_lines: list[str] = []
    sec6_header = ""
    sec7_lines: list[str] = []
    section = ""
    banner_lines: list[str] = []
    for idx, line in enumerate(lines):
        if idx < 12 and line.startswith("> "):
            banner_lines.append(line)
        if line.startswith("## 四、M0"):
            section = "M0"
        elif line.startswith("### M1"):
            section = "M1"
        elif line.startswith("### M2"):
            section = "M2"
        elif line.startswith("### M3"):
            section = "M3"
        elif line.startswith("## 六、"):
            section = "Q"
            sec6_header = line
        elif line.startswith("## 七、"):
            section = "S7"
        elif line.startswith("## 八、"):
            section = "OTHER"

        if section == "M0":
            m0_lines.append(line)
        elif section == "M1":
            m1_lines.append(line)
        elif section == "M2":
            m2_lines.append(line)
        elif section == "Q":
            queue_lines.append(line)
        elif section == "S7":
            sec7_lines.append(line)

    banner_text = "\n".join(banner_lines)
    m1_text = "\n".join(m1_lines)
    m2_text = "\n".join(m2_lines)
    queue_text = "\n".join(queue_lines)
    sec7_text = "\n".join(sec7_lines)

    warnings: list[str] = []
    if re.search(r"\*\*T5\*\*\s*✅", queue_text) and (
        "policy.rs:150" in m1_text or "仍在调用 `AuditLogger::record_best_effort`" in m1_text
    ):
        warnings.append("Queue T5 ✅ conflicts with stale M1 unchecked claims (policy.rs:150 / record_best_effort)")
    if re.search(r"\*\*T4\*\*\s*✅", queue_text) and "截至 R6 仍为 `23` 动作" in m2_text:
        warnings.append("Queue T4 ✅ conflicts with stale M2 claim saying body_state is still 23 actions at R6")
    if (
        re.search(r"\*\*T6\*\*\s*✅", queue_text)
        and "Linux `536.35 MiB`" in m2_text
        and "- [ ] **[R4-A" in m2_text
    ):
        if "R6-2 执行" in m2_text or "排入 **R6-2**" in m2_text:
            warnings.append("Queue claims R6-2/R6-3 closed while M2 checkboxes still say pending 'R6-2'")

    for m_pend in re.finditer(
        r"(?:待推[^。\n]*打\s*`?(v\d+\.\d+\.\d+(?:-[a-z0-9]+)?)`?\s*tag|待[^。\n]*`?(v\d+\.\d+\.\d+(?:-[a-z0-9]+)?)`?[^。\n]*(?:tag|发布))",
        banner_text,
    ):
        tag_hit = m_pend.group(1) or m_pend.group(2)
        if tag_hit and tag_hit in tags:
            warnings.append(f"Top banner still marks already-published tag '{tag_hit}' as pending")

    header_rounds = [int(x) for x in re.findall(r"\bR(\d+)\b", sec6_header)]
    sub_rounds = [int(x) for x in re.findall(r"^###\s+R(\d+)\s+当前", queue_text, re.M)]
    if header_rounds and sub_rounds and max(header_rounds) < max(sub_rounds):
        warnings.append(
            f"Section 6 heading round R{max(header_rounds)} lags behind active queue subheading R{max(sub_rounds)}"
        )

    m0_unchecked = sum(1 for ln in m0_lines if re.match(r"^\s*-\s+\[ \]", ln))
    if m0_unchecked == 0 and ("W1–W4" in sec7_text or "W5–W8" in sec7_text):
        warnings.append("Section 7 (30/60/90-day plan) still references M0 W1-W8 items though M0 is 100% checked")

    schema_sql = read_text_safe(ROOT / "src" / "storage" / "schema.sql")
    if "CREATE TABLE IF NOT EXISTS fact_frames" in schema_sql:
        if re.search(r"MIRIX-2\.0[^\n]*(冻结期\s*0\s*代码改动|0\s*代码、0\s*新表)", roadmap_text):
            warnings.append(
                "Roadmap still lists MIRIX-2.0 as frozen/0-code while fact_frames table already exists in src/storage/schema.sql"
            )

    queue_done_count = len(re.findall(r"\|[^\n]*✅[^\n]*\|", queue_text))
    m1_unchecked = sum(1 for ln in m1_lines if re.match(r"^\s*-\s+\[ \]", ln))
    return {
        "m1_unchecked": m1_unchecked,
        "queue_done_count": queue_done_count,
        "warnings": warnings,
    }


def _detect_adr_contradictions() -> list[dict[str, str]]:
    adrs_dir = ROOT / "docs" / "design_doc"
    if not adrs_dir.exists():
        return []
    findings: list[dict[str, str]] = []
    for path in sorted(adrs_dir.glob("adr-*.md")):
        text = read_text_safe(path)
        header = "\n".join(text.splitlines()[:10])
        is_accepted = bool(re.search(r"(Accepted|Implemented)", header, re.I))
        has_new_schema_or_spi = bool(
            re.search(r"(fact_frames|FactFrameStore|\+4\s*张[^\n]*表)", text)
        )
        has_stale_freeze_mandate = bool(
            re.search(r"(先冻结储备|不[^\n]*新增[^\n]*SQL\s*表|坚持\s*0\s*新表、0\s*新\s*SPI)", text)
        )
        if is_accepted and has_new_schema_or_spi and has_stale_freeze_mandate:
            findings.append(
                {
                    "file": str(path.relative_to(ROOT)),
                    "reason": "ADR declares Accepted/Implemented with new tables/SPI but retains stale freeze / 0-table / 0-SPI mandate lines",
                }
            )
    return findings


def _parse_valid_cli_commands() -> set[str]:
    cli_text = read_text_safe(ROOT / "src" / "cli_args.rs")
    valid: set[str] = {"help"}
    m_cmd = re.search(r"pub(?:\(crate\))?\s+enum\s+Commands\s*\{", cli_text)
    if not m_cmd:
        return valid
    block = extract_balanced_block(cli_text, cli_text.find("{", m_cmd.start()), "{", "}")
    depth = 0
    for line in block.splitlines():
        if depth == 1:
            m_var = re.match(r"^\s{4}([A-Z][A-Za-z0-9]*)\s*[\{,(]?", line)
            if m_var:
                name = m_var.group(1)
                kebab = re.sub(r"(?<!^)([A-Z])", r"-\1", name).lower()
                valid.add(kebab)
        depth += line.count("{") - line.count("}")
    return valid


def _scan_onboarding_cli_ghost_commands() -> list[dict[str, Any]]:
    valid_cmds = _parse_valid_cli_commands()
    if len(valid_cmds) <= 1:
        return []
    targets = [ROOT / "README.md", ROOT / "INSTALL.md"]
    eval_dir = ROOT / "docs" / "eval"
    if eval_dir.exists():
        targets.extend(sorted(eval_dir.glob("*.md")))

    ghosts: list[dict[str, Any]] = []
    cmd_pat = re.compile(r"(?:^|[\s$`(])agent-body\s+([a-z][a-z0-9-]*)\b")
    neg_ctx_pat = re.compile(
        r"(?:不存在|does\s+not\s+exist|not\s+exist|已废弃|deprecated|误写|不存在的)",
        re.I,
    )
    for doc in targets:
        if not doc.exists():
            continue
        rel = doc.relative_to(ROOT).as_posix()
        in_fence = False
        for lineno, line in enumerate(read_text_safe(doc).splitlines(), start=1):
            stripped = line.strip()
            if stripped.startswith("```"):
                in_fence = not in_fence
                continue
            if not in_fence and neg_ctx_pat.search(line):
                continue
            scan_segments = [line] if in_fence else re.findall(r"`([^`]+)`", line)
            for seg in scan_segments:
                for m in cmd_pat.finditer(seg):
                    sub = m.group(1)
                    if sub not in valid_cmds:
                        ghosts.append({"file": rel, "line": lineno, "command": f"agent-body {sub}"})
    return ghosts


CLI_SOURCE_FILES = (
    "src/cli_args.rs",
    "src/cli_subcommands.rs",
    "src/cli_subcommands/data.rs",
    "src/cli_subcommands/ops.rs",
    "src/cli_fact_subcommands.rs",
    "src/cli_memory_args.rs",
)
DOC_CLI_SCAN_GLOBS = (
    "README.md",
    "INSTALL.md",
    "docs/eval/*.md",
    "docs/manual/*.md",
    "skills/*/SKILL.md",
    "skills/*/references/*.md",
)
BUILTIN_CLI_FLAGS = {"help", "version"}


def _kebab(name: str) -> str:
    return re.sub(r"(?<!^)([A-Z])", r"-\1", name).lower().replace("_", "-")


def _code_only(line: str) -> str:
    """Drop double-quoted string contents and trailing line comments so brace counting is safe."""
    out: list[str] = []
    in_str = False
    esc = False
    i = 0
    n = len(line)
    while i < n:
        ch = line[i]
        if in_str:
            if esc:
                esc = False
            elif ch == "\\":
                esc = True
            elif ch == '"':
                in_str = False
            i += 1
            continue
        if ch == '"':
            in_str = True
            i += 1
            continue
        if ch == "/" and i + 1 < n and line[i + 1] == "/":
            break
        out.append(ch)
        i += 1
    return "".join(out)


def _extract_block_ignoring_strings(
    text: str, start_idx: int, open_ch: str, close_ch: str
) -> tuple[str, int]:
    """Balanced block extraction that ignores delimiters inside string literals / line comments."""
    depth = 0
    i = start_idx
    n = len(text)
    while i < n:
        ch = text[i]
        if ch == '"':
            i += 1
            while i < n:
                if text[i] == "\\":
                    i += 2
                    continue
                if text[i] == '"':
                    break
                i += 1
        elif ch == "/" and i + 1 < n and text[i + 1] == "/":
            j = text.find("\n", i)
            i = n if j == -1 else j
            continue
        elif ch == open_ch:
            depth += 1
        elif ch == close_ch:
            depth -= 1
            if depth == 0:
                return text[start_idx : i + 1], i + 1
        i += 1
    return text[start_idx:], n


def _iter_arg_attrs(text: str) -> Iterator[tuple[str, int]]:
    """Yield (attribute text, index just past its closing paren) for every `#[arg(...)]`."""
    for m in re.finditer(r"#\[arg\(", text):
        open_idx = text.find("(", m.start())
        attr, end_idx = _extract_block_ignoring_strings(text, open_idx, "(", ")")
        yield attr, end_idx


def _parse_long_flags(text: str) -> set[str]:
    """Collect clap long flag names from `#[arg(...)]` attributes in a source slice."""
    flags: set[str] = set()
    for attr, end_idx in _iter_arg_attrs(text):
        m = re.search(r'(?<![A-Za-z0-9_-])long\s*=\s*"([A-Za-z0-9][A-Za-z0-9_-]*)"', attr)
        if m:
            flags.add(m.group(1))
            continue
        if re.search(r"(?<![A-Za-z0-9_-])long\s*(?:,|\))", attr):
            m_field = re.match(
                r"[\s\]]*(?:#\[[^\]]*\]\s*)*(?:pub(?:\([^)]*\))?\s+)?(r#)?([A-Za-z_][A-Za-z0-9_]*)\s*:",
                text[end_idx : end_idx + 400],
            )
            if m_field:
                flags.add(_kebab(m_field.group(2)))
    return flags


def _parse_cli_enum(text: str, enum_name: str) -> dict[str, Any] | None:
    """Parse one clap subcommand enum into {variant_kebab: {aliases, flags, sub_enum}}."""
    m = re.search(rf"pub(?:\(crate\))?\s+enum\s+{re.escape(enum_name)}\s*\{{", text)
    if not m:
        return None
    block, _ = _extract_block_ignoring_strings(text, text.find("{", m.start()), "{", "}")
    variants: dict[str, Any] = {}
    pending_attrs: list[str] = []
    depth = 0
    pos = 0
    for line in block.splitlines(keepends=True):
        code = _code_only(line)
        if depth == 1:
            stripped = line.strip()
            if stripped.startswith("//"):
                pass
            elif stripped.startswith("#["):
                pending_attrs.append(line)
            else:
                m_var = re.match(r"^\s{4}([A-Z][A-Za-z0-9]*)\s*([\{,(])?", line)
                if m_var:
                    attr_text = "\n".join(pending_attrs)
                    names = [_kebab(m_var.group(1))]
                    for explicit in re.findall(r'(?<![A-Za-z0-9_])name\s*=\s*"([^"]+)"', attr_text):
                        names.insert(0, explicit)
                    aliases = [
                        a
                        for a in re.findall(r'(?:visible_)?alias\s*=\s*"([^"]+)"', attr_text)
                        if a not in names
                    ]
                    sub_enum = None
                    flags: set[str] = set()
                    open_ch = m_var.group(2)
                    if open_ch in ("{", "("):
                        close_ch = "}" if open_ch == "{" else ")"
                        var_block, _ = _extract_block_ignoring_strings(
                            block, pos + code.find(open_ch), open_ch, close_ch
                        )
                        flags = _parse_long_flags(var_block)
                        m_sub = re.search(r":\s*([A-Z][A-Za-z0-9]*Commands)\s*,", var_block)
                        if m_sub:
                            sub_enum = m_sub.group(1)
                    for nm in names + aliases:
                        variants[nm] = {
                            "aliases": aliases,
                            "flags": sorted(flags),
                            "sub_enum": sub_enum,
                        }
                    pending_attrs = []
        depth += code.count("{") - code.count("}")
        pos += len(line)
    return variants


def _parse_cli_surface(sources: dict[str, str]) -> dict[str, Any]:
    """Parse top-level commands, sub-enums and the union of long flags from clap sources."""
    enums: dict[str, Any] = {}
    all_flags: set[str] = set(BUILTIN_CLI_FLAGS)
    for text in sources.values():
        for m in re.finditer(r"pub(?:\(crate\))?\s+enum\s+((?:[A-Z][A-Za-z0-9]*)?Commands)\s*\{", text):
            parsed = _parse_cli_enum(text, m.group(1))
            if parsed is not None:
                enums[m.group(1)] = parsed
        all_flags |= _parse_long_flags(text)
    top = enums.get("Commands") or {}
    return {"top": top, "enums": enums, "flags": all_flags}


def _iter_doc_cli_usages() -> list[dict[str, Any]]:
    """Extract every `agent-body <top> [<sub>] [--flag]` usage from onboarding/manual docs."""
    targets: list[Path] = []
    for pattern in DOC_CLI_SCAN_GLOBS:
        targets.extend(sorted(ROOT.glob(pattern)))
    start_pat = re.compile(r"(?:^|[\s$`(])agent-body(\s+.*)?$")
    heading_top_pat = re.compile(r"^#{2,4}\s+.*?(?:`agent-body\s+([a-z][a-z0-9-]*)\b|`([a-z][a-z0-9-]*)`\s+—)")
    bullet_sub_pat = re.compile(r"^\s*-\s+`([a-z][a-z0-9-]*)(?:\s+([^`]*))?`\s*[:：]")
    usages: list[dict[str, Any]] = []
    seen: set[tuple[Any, ...]] = set()
    for doc in targets:
        if not doc.is_file():
            continue
        rel = doc.relative_to(ROOT).as_posix()
        lines = read_text_safe(doc).splitlines()
        in_fence = False
        current_top: str | None = None
        idx = 0
        while idx < len(lines):
            line = lines[idx]
            lineno = idx + 1
            idx += 1
            if line.strip().startswith("```"):
                in_fence = not in_fence
                continue
            if not in_fence:
                if line.startswith("#"):
                    hm = heading_top_pat.match(line.strip())
                    current_top = (hm.group(1) or hm.group(2)) if hm else None
                elif rel == "docs/manual/03-cli-reference.md" and current_top:
                    bm = bullet_sub_pat.match(line)
                    if bm and bm.group(1) != "agent-body":
                        b_first = bm.group(1)
                        b_rest = bm.group(2) or ""
                        # Handle both `- `subcmd ...`:` and `- `top subcmd ...`:`
                        if b_first == current_top:
                            rest_tokens = b_rest.strip().split()
                            b_sub = (
                                rest_tokens[0]
                                if rest_tokens and re.fullmatch(r"[a-z][a-z0-9-]*", rest_tokens[0])
                                else None
                            )
                        else:
                            b_sub = b_first
                        b_flags = sorted(set(re.findall(r"(?<![\w-])--([a-z][a-z0-9-]*)\b", b_rest)))
                        key = (rel, lineno, current_top, b_sub, tuple(b_flags))
                        if key not in seen:
                            seen.add(key)
                            cmd = f"agent-body {current_top}"
                            if b_sub:
                                cmd += f" {b_sub}"
                            cmd += "".join(f" --{f}" for f in b_flags)
                            usages.append(
                                {
                                    "file": rel,
                                    "line": lineno,
                                    "top": current_top,
                                    "sub": b_sub,
                                    "flags": b_flags,
                                    "command": cmd,
                                }
                            )
            if in_fence:
                if line.lstrip().startswith("#"):
                    continue
                while line.rstrip().endswith("\\") and idx < len(lines):
                    line = line.rstrip()[:-1] + " " + lines[idx]
                    idx += 1
                segments = [line]
            else:
                segments = re.findall(r"`([^`]+)`", line)
            for seg in segments:
                for piece in re.split(r"\|\||&&|[|;]", seg):
                    for m in start_pat.finditer(piece):
                        if re.search(r"(?:--name|-n)\s+$", piece[: m.start()]):
                            continue  # container name in a `docker run --name agent-body ...` line
                        rest = (m.group(1) or "").strip()
                        tokens = rest.split()
                        top = (
                            tokens[0]
                            if tokens and re.fullmatch(r"[a-z][a-z0-9-]*", tokens[0])
                            else None
                        )
                        sub = (
                            tokens[1]
                            if len(tokens) > 1 and re.fullmatch(r"[a-z][a-z0-9-]*", tokens[1])
                            else None
                        )
                        flags = sorted(set(re.findall(r"(?<![\w-])--([a-z][a-z0-9-]*)\b", rest)))
                        if top is None and not (flags and set(flags) <= BUILTIN_CLI_FLAGS):
                            continue
                        key = (rel, lineno, top, sub, tuple(flags))
                        if key in seen:
                            continue
                        seen.add(key)
                        cmd = "agent-body"
                        if top:
                            cmd += f" {top}"
                        if sub:
                            cmd += f" {sub}"
                        cmd += "".join(f" --{f}" for f in flags)
                        usages.append(
                            {
                                "file": rel,
                                "line": lineno,
                                "top": top,
                                "sub": sub,
                                "flags": flags,
                                "command": cmd,
                            }
                        )
    return usages


def _classify_cli_usage(surface: dict[str, Any], usage: dict[str, Any]) -> str | None:
    """Return why `usage` is unsupported by `surface`, or None when it is valid."""
    top = usage["top"]
    if top is not None and top not in surface["top"]:
        return "unknown top-level command"
    if top is not None and usage["sub"] is not None:
        sub_enum = surface["top"][top].get("sub_enum")
        if sub_enum and usage["sub"] not in surface["enums"].get(sub_enum, {}):
            return "unknown subcommand"
    for flag in usage["flags"]:
        if flag not in surface["flags"]:
            return f"unknown flag --{flag}"
    return None


def _resolve_latest_release_tag(
    gh_info: dict[str, Any], local_tags: list[str] | None
) -> tuple[str | None, str | None]:
    ga = (gh_info.get("latest_ga_release") or {}).get("tag_name") if gh_info.get("enabled") else None
    if ga:
        return str(ga), "github_latest_ga_release"
    cands = [t for t in (local_tags or []) if re.fullmatch(r"v\d+\.\d+\.\d+", t)]
    if cands:
        newest = sorted(cands, key=lambda t: tuple(int(x) for x in t[1:].split(".")))[-1]
        return newest, "local_tags"
    return None, None


def _collect_cli_doc_drift(release_tag: str | None, release_tag_source: str | None) -> dict[str, Any]:
    """Compare documented CLI usages against the working tree and the latest released tag."""
    head_sources = {rel: read_text_safe(ROOT / rel) for rel in CLI_SOURCE_FILES}
    head = _parse_cli_surface(head_sources)
    usages = _iter_doc_cli_usages()

    ghost_commands: list[dict[str, Any]] = []
    ghost_subcommands: list[dict[str, Any]] = []
    unknown_flags: list[dict[str, Any]] = []
    head_valid: list[dict[str, Any]] = []
    for u in usages:
        reason = _classify_cli_usage(head, u)
        if reason is None:
            head_valid.append(u)
        elif reason == "unknown top-level command":
            ghost_commands.append({**u, "reason": reason})
        elif reason == "unknown subcommand":
            ghost_subcommands.append({**u, "reason": reason})
        else:
            unknown_flags.append({**u, "reason": reason})

    release_ghosts: list[dict[str, Any]] = []
    behind: int | None = None
    release_surface_parsed = False
    if release_tag:
        rc, _, _ = run_cmd(["git", "rev-parse", "--verify", f"{release_tag}^{{commit}}"])
        if rc == 0:
            rc, out, _ = run_cmd(["git", "rev-list", "--count", f"{release_tag}..HEAD"])
            if rc == 0 and out.isdigit():
                behind = int(out)
            rel_sources: dict[str, str] = {}
            for rel in CLI_SOURCE_FILES:
                rc, out, _ = run_cmd(["git", "show", f"{release_tag}:{rel}"])
                if rc == 0 and out:
                    rel_sources[rel] = out
            if len(rel_sources) == len(CLI_SOURCE_FILES):
                release_surface_parsed = True
                rel_surface = _parse_cli_surface(rel_sources)
                for u in head_valid:
                    reason = _classify_cli_usage(rel_surface, u)
                    if reason is not None:
                        release_ghosts.append({**u, "reason": reason})

    doc_version_ahead: list[dict[str, str]] = []
    if release_tag and re.fullmatch(r"v\d+\.\d+\.\d+", release_tag):
        rel_tuple = tuple(int(x) for x in release_tag[1:].split("."))
        for rel_doc in (
            "README.md",
            "INSTALL.md",
            "docs/eval/CANARY-RECRUITMENT.md",
            "docs/eval/OUTREACH-KIT.md",
            "docs/releases/README.md",
        ):
            p = ROOT / rel_doc
            if not p.is_file():
                continue
            head_text = "\n".join(read_text_safe(p).splitlines()[:45])
            versions = re.findall(r"\bv(\d+\.\d+\.\d+)\b", head_text)
            if versions:
                max_ver = max(versions, key=lambda v: tuple(int(x) for x in v.split(".")))
                if tuple(int(x) for x in max_ver.split(".")) > rel_tuple:
                    doc_version_ahead.append(
                        {
                            "file": rel_doc,
                            "doc_version": f"v{max_ver}",
                            "latest_release_tag": release_tag,
                        }
                    )

    return {
        "doc_cli_usages_scanned": len(usages),
        "working_tree_cli_ghost_commands": ghost_commands,
        "working_tree_cli_ghost_subcommands": ghost_subcommands,
        "doc_cli_unknown_flags": unknown_flags,
        "doc_version_ahead_of_release": doc_version_ahead,
        "latest_release_tag": release_tag,
        "latest_release_tag_source": release_tag_source,
        "release_cli_surface_parsed": release_surface_parsed,
        "release_cli_ghost_commands": release_ghosts,
        "release_behind_head_commits": behind,
    }


def _collect_workspace_excluded_crates() -> dict[str, Any]:
    """Static buildability check for crates listed in root `workspace.exclude`."""
    cargo_text = read_text_safe(ROOT / "Cargo.toml")
    m = re.search(r"(?ms)^\s*exclude\s*=\s*\[(.*?)\]", cargo_text)
    entries = re.findall(r'"([^"]+)"', m.group(1)) if m else []
    makefile = read_text_safe(ROOT / "Makefile")
    recipe = "".join(re.findall(r"(?ms)^check-extensions:.*?(?=^\S|\Z)", makefile))
    crates: list[dict[str, Any]] = []
    for entry in entries:
        for manifest in sorted(ROOT.glob(entry.rstrip("/") + "/Cargo.toml")):
            rel = manifest.parent.relative_to(ROOT).as_posix()
            own_workspace = bool(
                re.search(r"(?m)^\s*\[workspace\]\s*(?:#.*)?$", read_text_safe(manifest))
            )
            crates.append(
                {
                    "path": rel,
                    "has_own_workspace": own_workspace,
                    "in_check_extensions": rel in recipe,
                }
            )
    return {
        "workspace_excluded_crates": crates,
        "excluded_crates_unbuildable": [c["path"] for c in crates if not c["has_own_workspace"]],
        "excluded_crates_not_in_check_extensions": [
            c["path"] for c in crates if not c["in_check_extensions"]
        ],
    }


def _collect_config_example_drift() -> list[dict[str, Any]]:
    """Keys taught by `config.example.toml` (active or commented-out) that appear nowhere in `src/`.

    Deliberately conservative: a key is only reported when its identifier is absent from every
    Rust source file, so renamed/relocated config structs never produce false positives.
    """
    example = read_text_safe(ROOT / "config.example.toml")
    cfg_src = "\n".join(read_text_safe(p) for p in iter_rust_files("src"))
    unknown: list[dict[str, Any]] = []
    for lineno, line in enumerate(example.splitlines(), start=1):
        m = re.match(r"\s*(?:#\s*)?([A-Za-z_][A-Za-z0-9_]*)\s*=", line)
        if not m:
            continue
        key = m.group(1)
        if not re.search(rf"(?<![A-Za-z0-9_]){re.escape(key)}(?![A-Za-z0-9_])", cfg_src):
            unknown.append({"line": lineno, "key": key})
    return unknown


def _collect_round7_probes() -> dict[str, Any]:
    """Static probes for the round-7 issue set (asset forget path, capsule claim, hook fail-closed)."""
    cli_sub = "\n".join(
        read_text_safe(ROOT / rel)
        for rel in (
            "src/cli_subcommands.rs",
            "src/cli_subcommands/data.rs",
            "src/cli_subcommands/ops.rs",
        )
    )
    asset_store = read_text_safe(ROOT / "src" / "storage" / "sqlite_provider" / "assets.rs")
    session_ctx = prod_part(read_text_safe(ROOT / "src" / "hooks" / "session_context.rs"))
    client_gen = read_text_safe(ROOT / "src" / "hooks" / "client_gen.rs")
    return {
        "asset_cli_has_remove_variant": bool(
            re.search(r"(?m)^\s{4}Remove\s*[\{,(]", cli_sub)
        ),
        "asset_store_deletes_asset_rows": bool(
            re.search(r"DELETE\s+FROM\s+assets\b", asset_store, re.I)
        ),
        "capsule_injection_has_workspace_claim": bool(re.search(r"claim", session_ctx, re.I)),
        "claude_hook_template_declares_on_failure": "onFailure" in client_gen,
        "claude_hook_template_uses_absolute_path": "current_exe()" in client_gen,
    }


def _detect_release_note_staleness(published_tags: set[str]) -> list[str]:
    warnings: list[str] = []
    rel_dir = ROOT / "docs" / "releases"
    if not rel_dir.exists():
        return warnings
    for md in sorted(rel_dir.glob("v*.md")):
        tag = md.stem
        if published_tags and tag not in published_tags:
            continue
        text = read_text_safe(md)
        stale_markers = (
            "- [ ] 待执行",
            "待 push main",
            "待推送与打标",
            "待本地门禁",
            "本地发布候选已就绪",
            "待仓库主推送",
        )
        if any(m in text for m in stale_markers):
            warnings.append(
                f"{md.relative_to(ROOT).as_posix()} still contains pending/pre-release status although '{tag}' is already tagged/published"
            )
    return warnings


def _detect_outreach_version_staleness(app_version: str | None) -> list[str]:
    warnings: list[str] = []
    if not app_version:
        return warnings
    latest_tag = f"v{app_version}" if not str(app_version).startswith("v") else str(app_version)
    for rel_path in ("docs/eval/OUTREACH-KIT.md", "docs/eval/CANARY-RECRUITMENT.md"):
        p = ROOT / rel_path
        if not p.exists():
            continue
        text = read_text_safe(p)
        mentioned = set(re.findall(r"v\d+\.\d+\.\d+", text))
        if mentioned and latest_tag not in mentioned:
            warnings.append(
                f"{rel_path} references {sorted(mentioned)} but does not mention current version {latest_tag}"
            )
    return warnings


def _resolve_runtime_paths(config_arg: str | None = None) -> tuple[Path | None, Path, Path]:
    """Resolve (config_path_opt, data_dir, db_path) from --config, AGENT_BODY_CONFIG, AGENT_BODY_DATA_DIR."""
    cfg_raw = (config_arg or "").strip() or os.environ.get("AGENT_BODY_CONFIG", "").strip()
    env_data_dir = os.environ.get("AGENT_BODY_DATA_DIR", "").strip()
    default_dir = Path(env_data_dir).expanduser() if env_data_dir else (Path.home() / ".agent-body")

    cfg_path: Path | None = Path(cfg_raw).expanduser() if cfg_raw else None
    if cfg_path is not None and not cfg_path.is_absolute():
        cfg_path = cfg_path.resolve()

    data_dir = default_dir
    db_path: Path | None = None

    effective_cfg = cfg_path if cfg_path is not None else (default_dir / "config.toml")
    if effective_cfg.is_file():
        parsed: dict[str, Any] = {}
        raw_bytes = effective_cfg.read_bytes()
        if tomllib is not None:
            try:
                parsed = tomllib.loads(raw_bytes.decode("utf-8", errors="replace"))
            except Exception:
                parsed = {}
        else:
            raw_text = raw_bytes.decode("utf-8", errors="replace")
            for key in ("data_dir", "db_path"):
                m = re.search(rf'(?m)^{key}\s*=\s*"([^"]+)"', raw_text)
                if m:
                    parsed[key] = m.group(1)
        raw_dd = parsed.get("data_dir")
        if isinstance(raw_dd, str) and raw_dd.strip():
            data_dir = Path(raw_dd.strip()).expanduser()
        raw_db = parsed.get("db_path")
        if isinstance(raw_db, str) and raw_db.strip():
            db_path = Path(raw_db.strip()).expanduser()

    if db_path is None:
        db_path = data_dir / "body.db"
    return cfg_path, data_dir, db_path


def _collect_local_runtime_drift(
    app_version: str | None,
    config_path: Path | None = None,
    db_path_override: Path | None = None,
) -> dict[str, Any]:
    installed_bin = shutil.which("agent-body")
    installed_version = None
    if installed_bin:
        cli_cmd = [installed_bin]
        if config_path is not None:
            cli_cmd.extend(["-c", str(config_path)])
        cli_cmd.append("--version")
        rc, out, _ = run_cmd(cli_cmd, timeout=5)
        if rc == 0 and out:
            installed_version = out.strip()
    version_mismatch = bool(
        installed_version and app_version and app_version not in installed_version
    )

    db_path = db_path_override or (Path.home() / ".agent-body" / "body.db")
    db_info: dict[str, Any] = {"exists": db_path.exists(), "path": str(db_path)}
    if db_path.exists():
        try:
            db_info["size_mib"] = round(db_path.stat().st_size / (1024 * 1024), 2)
            conn = sqlite3.connect(f"file:{db_path}?mode=ro", uri=True, timeout=2.0)
            cur = conn.cursor()
            audit_cnt = cur.execute("SELECT count(*) FROM audit_events").fetchone()[0]
            kernel_audit_cnt = cur.execute(
                "SELECT count(*) FROM kernel_event_log WHERE stream = 'audit'"
            ).fetchone()[0]
            kernel_total_cnt = cur.execute("SELECT count(*) FROM kernel_event_log").fetchone()[0]
            active_mem = cur.execute(
                "SELECT count(*) FROM memories WHERE status = 'active'"
            ).fetchone()[0]
            archived_mem = cur.execute(
                "SELECT count(*) FROM memories WHERE status = 'archived'"
            ).fetchone()[0]
            conn.close()
            db_info.update(
                {
                    "audit_events_count": audit_cnt,
                    "kernel_audit_events_count": kernel_audit_cnt,
                    "kernel_event_log_total": kernel_total_cnt,
                    "audit_kernel_parity_delta": kernel_audit_cnt - audit_cnt,
                    "active_memories": active_mem,
                    "archived_memories": archived_mem,
                }
            )
        except Exception as exc:
            db_info["error"] = str(exc)

    return {
        "installed_bin_exists": bool(installed_bin),
        "installed_version": installed_version,
        "repo_app_version": app_version,
        "version_mismatch": version_mismatch,
        "live_db": db_info,
    }


def _collect_stop_loss_breaches(
    man_section: dict[str, Any], traj: dict[str, Any]
) -> list[str]:
    breaches: list[str] = []
    eff_spi = man_section.get("effective_spi_methods_total")
    if isinstance(eff_spi, int) and eff_spi > 130:
        breaches.append(f"effective_spi_methods_total={eff_spi} > 130 cap")
    sg_lines = (man_section.get("hotspots") or {}).get("shell_guard_lines")
    if isinstance(sg_lines, int):
        if sg_lines > 3500:
            breaches.append(f"shell_guard_lines={sg_lines} > 3500 cap")
        elif sg_lines >= 3400:
            breaches.append(f"shell_guard_lines={sg_lines} approaching 3500 cap (>=3400)")
    rebound = traj.get("rebound_from_min_lines") if traj.get("available") else None
    if isinstance(rebound, int) and rebound > 500:
        breaches.append(f"rebound_since_baseline=+{rebound}L > +500L R9-2 freeze quota")
    return breaches


def _collect_canary_window() -> dict[str, Any]:
    canary_path = ROOT / "docs" / "eval" / "CANARY-30D.md"
    if not canary_path.exists():
        return {"window_end": None, "days_remaining": None}
    text = read_text_safe(canary_path)
    m = re.search(r"--window-end\s+(\d{4}-\d{2}-\d{2})", text)
    if not m:
        return {"window_end": None, "days_remaining": None}
    end_str = m.group(1)
    try:
        end_d = date.fromisoformat(end_str)
        today_cst = datetime.now(CST).date()
        return {"window_end": end_str, "days_remaining": (end_d - today_cst).days}
    except ValueError:
        return {"window_end": end_str, "days_remaining": None}


def collect_eval_and_governance(
    eval_dir: Path | None = None,
    published_tags: set[str] | None = None,
    release_tag: str | None = None,
    release_tag_source: str | None = None,
) -> dict[str, Any]:
    tasks_path = ROOT / "tests" / "real_tasks" / "tasks.json"
    tasks: list[dict[str, Any]] = []
    if tasks_path.exists():
        tasks = json.loads(read_text_safe(tasks_path))

    self_ref_pat = re.compile(
        r"(agent[-\s_]?body|Agent\s*本体|body_[a-z_]+|\bSPI\b|build\.rs|M0|core10|MemoryRecord|首轮复盘|MCP\s*tools/call|协作锁|Web\s*写端点|release\s*benchmark|verify_release|AGENT_BODY_REQUIRE|verify-ci|canonical\s*event\s*log|systemd)",
        re.I,
    )
    self_ref_ids = [
        t.get("id", "unknown")
        for t in tasks
        if self_ref_pat.search(f"{t.get('prompt', '')} {t.get('acceptance', '')}")
    ]

    target_eval_dir = eval_dir or (Path.home() / ".agent-body" / "eval" / "real_tasks")
    run_files = 0
    if target_eval_dir.exists():
        run_files = sum(
            1
            for p in target_eval_dir.iterdir()
            if p.is_file() and p.suffix in (".json", ".jsonl")
        )

    rc, ls_eval_out, _ = run_cmd(["git", "ls-files", "docs/eval"])
    repo_tracked_eval = ls_eval_out.splitlines() if (rc == 0 and ls_eval_out) else []

    roadmap_text = read_text_safe(ROOT / "docs" / "src_doc" / "roadmap-endgame-m0-m4.md")
    roadmap_consistency = _detect_roadmap_split_brain(roadmap_text, published_tags)
    adr_contradictions = _detect_adr_contradictions()
    onboarding_ghosts = _scan_onboarding_cli_ghost_commands()
    release_staleness = _detect_release_note_staleness(published_tags or set())
    canary_window = _collect_canary_window()
    cli_doc_drift = _collect_cli_doc_drift(release_tag, release_tag_source)
    excluded_crates = _collect_workspace_excluded_crates()
    config_example_unknown_keys = _collect_config_example_drift()
    round7_probes = _collect_round7_probes()

    community = {
        name: (ROOT / name).exists()
        for name in ("CONTRIBUTING.md", "SECURITY.md", "CODE_OF_CONDUCT.md", "LICENSE")
    }

    return {
        "real_tasks_total": len(tasks),
        "real_tasks_self_referential_count": len(self_ref_ids),
        "real_tasks_self_referential_ids": self_ref_ids,
        "eval_runs_dir_exists": target_eval_dir.exists(),
        "eval_run_files_count": run_files,
        "repo_tracked_eval_artifacts_count": len(repo_tracked_eval),
        "repo_tracked_eval_artifacts": repo_tracked_eval,
        "roadmap_consistency": roadmap_consistency,
        "adr_contradictions": adr_contradictions,
        "onboarding_cli_ghost_commands": onboarding_ghosts,
        **cli_doc_drift,
        **excluded_crates,
        "config_example_unknown_keys": config_example_unknown_keys,
        "round7_probes": round7_probes,
        "release_note_staleness_warnings": release_staleness,
        "outreach_version_staleness_warnings": _detect_outreach_version_staleness(None),
        "canary_window_end": canary_window["window_end"],
        "canary_days_remaining": canary_window["days_remaining"],
        "community_files": community,
    }


def _curl_get_json(url: str, timeout: int, prefix_err: str) -> tuple[Any | None, str | None]:
    rc, out, err = run_cmd(
        [
            "curl",
            "-fsSL",
            "--retry",
            "2",
            "--retry-delay",
            "1",
            "--max-time",
            str(timeout),
            "-H",
            "Accept: application/vnd.github+json",
            "-H",
            "User-Agent: agent-body-retro-snapshot",
            url,
        ],
        timeout=timeout + 8,
    )
    if rc == 0 and out:
        try:
            return json.loads(out), None
        except json.JSONDecodeError as jexc:
            return None, f"curl JSON decode failed: {jexc}"
    return None, f"{prefix_err} (curl fallback failed: {err or f'exit {rc}'})"


def http_get_json(url: str, timeout: int = 12) -> tuple[Any | None, str | None]:
    req = urllib.request.Request(
        url,
        headers={
            "Accept": "application/vnd.github+json",
            "User-Agent": "agent-body-retro-snapshot",
        },
    )
    try:
        with urllib.request.urlopen(req, timeout=timeout) as resp:
            return json.loads(resp.read().decode("utf-8")), None
    except urllib.error.HTTPError as exc:
        if exc.code in (502, 503, 504):
            return _curl_get_json(url, timeout, f"HTTP {exc.code}: {exc.reason}")
        return None, f"HTTP {exc.code}: {exc.reason}"
    except (urllib.error.URLError, ssl.SSLError) as exc:
        return _curl_get_json(url, timeout, str(exc))
    except Exception as exc:
        return None, str(exc)


def analyze_release_health(
    remote_tags: list[dict[str, Any]],
    releases_summary: list[dict[str, Any]],
    runs_summary: list[dict[str, Any]],
) -> dict[str, Any]:
    """Compare remote tags against published GitHub Releases and Release workflow runs."""
    release_tags = {
        str(r.get("tag_name") or "").strip()
        for r in releases_summary
        if str(r.get("tag_name") or "").strip()
    }
    unreleased_tags = [
        str(t.get("name"))
        for t in remote_tags
        if str(t.get("name") or "").strip() and str(t.get("name")) not in release_tags
    ]
    latest_tag_name = str(remote_tags[0].get("name")) if remote_tags else None
    latest_tag_missing_release = bool(
        latest_tag_name and latest_tag_name not in release_tags
    )
    latest_release_run = next(
        (r for r in runs_summary if str(r.get("name") or "").strip().lower() == "release"),
        None,
    )
    latest_release_workflow_failed = bool(
        latest_release_run and latest_release_run.get("conclusion") == "failure"
    )
    return {
        "unreleased_tags": unreleased_tags,
        "latest_tag_missing_release": latest_tag_missing_release,
        "latest_release_run": latest_release_run,
        "latest_release_workflow_failed": latest_release_workflow_failed,
    }


def collect_github() -> dict[str, Any]:
    checked_at = datetime.now(CST).isoformat(timespec="seconds")
    repo_data, repo_err = http_get_json(GITHUB_API_BASE)
    if repo_err or not isinstance(repo_data, dict):
        return {"enabled": True, "checked_at_cst": checked_at, "error": repo_err or "empty"}

    rel_data, rel_err = http_get_json(f"{GITHUB_API_BASE}/releases?per_page=10")
    tags_data, tags_err = http_get_json(f"{GITHUB_API_BASE}/tags?per_page=10")
    runs_data, runs_err = http_get_json(f"{GITHUB_API_BASE}/actions/runs?per_page=15")
    issues_data, _ = http_get_json(f"{GITHUB_API_BASE}/issues?state=all&per_page=30")
    pulls_data, _ = http_get_json(f"{GITHUB_API_BASE}/pulls?state=all&per_page=30")

    remote_tags: list[dict[str, str]] = []
    if isinstance(tags_data, list):
        for t in tags_data[:10]:
            remote_tags.append(
                {
                    "name": str(t.get("name") or ""),
                    "sha": str((t.get("commit") or {}).get("sha") or "")[:7],
                }
            )

    releases_summary: list[dict[str, Any]] = []
    latest_ga_release: dict[str, Any] | None = None
    organic_tarball_downloads_est = 0
    if isinstance(rel_data, list):
        for rel in rel_data[:10]:
            assets = rel.get("assets") or []
            sig_counts = [
                int(a.get("download_count") or 0)
                for a in assets
                if str(a.get("name") or "").endswith(".sig")
            ]
            sig_baseline = int(statistics.median(sig_counts)) if sig_counts else 0
            organic_for_rel = 0
            for a in assets:
                aname = str(a.get("name") or "")
                if any(aname.endswith(ext) for ext in (".tar.gz", ".zip")) and "sbom" not in aname:
                    dl = int(a.get("download_count") or 0)
                    if dl > sig_baseline:
                        organic_for_rel += dl - sig_baseline
            organic_tarball_downloads_est += organic_for_rel
            item = {
                "tag_name": rel.get("tag_name"),
                "prerelease": bool(rel.get("prerelease")),
                "published_at": rel.get("published_at"),
                "assets_count": len(assets),
                "organic_downloads_est": organic_for_rel,
            }
            releases_summary.append(item)
            if not item["prerelease"] and latest_ga_release is None:
                latest_ga_release = item

    repo_owner = str((repo_data.get("owner") or {}).get("login") or "digoal")
    pure_issues = (
        [it for it in issues_data if isinstance(it, dict) and "pull_request" not in it]
        if isinstance(issues_data, list)
        else []
    )
    external_issues = [
        it for it in pure_issues if str((it.get("user") or {}).get("login") or "") != repo_owner
    ]
    external_canary_issues = [
        it
        for it in external_issues
        if re.search(r"canary|track|onboarding", f"{it.get('title', '')} {it.get('body', '')}", re.I)
    ]
    external_prs = (
        [
            pr
            for pr in pulls_data
            if isinstance(pr, dict) and str((pr.get("user") or {}).get("login") or "") != repo_owner
        ]
        if isinstance(pulls_data, list)
        else []
    )

    runs_summary: list[dict[str, Any]] = []
    latest_jobs: list[dict[str, Any]] = []
    latest_ci_run: dict[str, Any] | None = None
    latest_completed_ci_run: dict[str, Any] | None = None
    latest_ci_failed_job: str | None = None
    latest_ga_published = str((latest_ga_release or {}).get("published_at") or "")
    post_release_failed_ci_runs_count = 0
    if isinstance(runs_data, dict):
        for r in runs_data.get("workflow_runs", [])[:15]:
            entry = {
                "id": r.get("id"),
                "name": r.get("name"),
                "head_sha": (r.get("head_sha") or "")[:7],
                "status": r.get("status"),
                "conclusion": r.get("conclusion"),
                "created_at": r.get("created_at"),
            }
            runs_summary.append(entry)
            is_ci = str(r.get("name") or "").upper() == "CI"
            if is_ci:
                if latest_ci_run is None:
                    latest_ci_run = entry
                if entry.get("status") == "completed" and latest_completed_ci_run is None:
                    latest_completed_ci_run = entry
                if (
                    latest_ga_published
                    and str(entry.get("created_at") or "") > latest_ga_published
                    and entry.get("conclusion") == "failure"
                ):
                    post_release_failed_ci_runs_count += 1

        inspect_run = latest_ci_run or (runs_summary[0] if runs_summary else None)
        if inspect_run is not None:
            jobs_data, _ = http_get_json(f"{GITHUB_API_BASE}/actions/runs/{inspect_run['id']}/jobs")
            if isinstance(jobs_data, dict):
                for j in jobs_data.get("jobs", []):
                    failed_steps = [
                        s.get("name")
                        for s in j.get("steps", [])
                        if s.get("conclusion") == "failure"
                    ]
                    job_info = {
                        "name": j.get("name"),
                        "status": j.get("status"),
                        "conclusion": j.get("conclusion"),
                        "failed_steps": failed_steps,
                    }
                    latest_jobs.append(job_info)
                    if j.get("conclusion") == "failure" and latest_ci_failed_job is None:
                        latest_ci_failed_job = str(j.get("name"))

    head_ci_failed_after_release = bool(
        latest_ga_release
        and (
            (
                latest_ci_run
                and str(latest_ci_run.get("created_at") or "") > latest_ga_published
                and latest_ci_run.get("conclusion") == "failure"
            )
            or (
                latest_completed_ci_run
                and str(latest_completed_ci_run.get("created_at") or "") > latest_ga_published
                and latest_completed_ci_run.get("conclusion") == "failure"
                and (latest_ci_run or {}).get("status") != "completed"
            )
        )
    )

    release_health = analyze_release_health(remote_tags, releases_summary, runs_summary)

    return {
        "enabled": True,
        "checked_at_cst": checked_at,
        "stars": repo_data.get("stargazers_count"),
        "forks": repo_data.get("forks_count"),
        "open_issues": repo_data.get("open_issues_count"),
        "issues_all_time": len(pure_issues),
        "external_issues_all_time": len(external_issues),
        "external_prs_all_time": len(external_prs),
        "external_canary_issues": len(external_canary_issues),
        "organic_tarball_downloads_est": organic_tarball_downloads_est,
        "releases_count": len(rel_data) if isinstance(rel_data, list) else None,
        "releases_summary": releases_summary,
        "latest_ga_release": latest_ga_release,
        "remote_tags": remote_tags,
        "unreleased_tags": release_health["unreleased_tags"],
        "latest_tag_missing_release": release_health["latest_tag_missing_release"],
        "latest_release_run": release_health["latest_release_run"],
        "latest_release_workflow_failed": release_health["latest_release_workflow_failed"],
        "tags_error": tags_err,
        "releases_error": rel_err,
        "runs_error": runs_err,
        "recent_runs": runs_summary[:5],
        "latest_run_jobs": latest_jobs,
        "latest_ci_status": (latest_ci_run or {}).get("status"),
        "latest_ci_conclusion": (latest_ci_run or {}).get("conclusion"),
        "latest_completed_ci_run": latest_completed_ci_run,
        "post_release_failed_ci_runs_count": post_release_failed_ci_runs_count,
        "latest_ci_failed_job": latest_ci_failed_job,
        "head_ci_failed_after_release": head_ci_failed_after_release,
    }


def render_markdown(snap: dict[str, Any]) -> str:
    git = snap["git"]
    man_section = snap["manifest_and_loc"]
    man = man_section["manifest"]
    counts = man.get("counts", {})
    cap = man_section.get("storage_capabilities", {})
    hotspots = man_section.get("hotspots", {})
    loc = man_section["rust_code"]
    by_dir = loc.get("by_dir", {})
    traj = loc.get("trajectory", {})
    mcp = snap["mcp_surface"]
    rt = snap["runtime_parity"]
    ev = snap["eval_and_governance"]
    rc = ev["roadmap_consistency"]
    adr_issues = ev.get("adr_contradictions", [])
    gh = snap["github"]

    by_dir_str = ", ".join(
        f"{k}={by_dir[k]['lines']}L({by_dir[k]['files']}f)" for k in ("src", "src/audit/eagle", "kernel", "contrib", "distributions") if k in by_dir
    )
    traj_str = "n/a"
    if traj.get("available"):
        traj_str = (
            f"baseline={traj['baseline_lines']}L, min={traj['min_lines_since_baseline']}L@{traj['min_lines_commit']}, "
            f"current={traj['current_lines']}L, rebound_since_baseline=+{traj['rebound_from_min_lines']}L (breaches_1000L={traj['rebound_breaches_1000l']}) | "
            f"post_eagle_floor={traj['post_eagle_floor_lines']}L@{traj['post_eagle_floor_commit']} (rebound=+{traj['rebound_from_post_eagle_floor']}L)"
        )

    lines = [
        f"# Agent Body Retrospective Snapshot v7 ({snap['generated_at_cst']})",
        "",
        "## 1. Git & Baseline",
        f"- Branch / HEAD: `{git['branch']}@{git['head_short']}` ({git['head_date']})",
        f"- Dirty files: `{git['dirty_files_count']}` | Local tags: `{len(git['local_tags'])}` ({', '.join(git['local_tags']) or 'none'})",
        f"- Previous retro: `{git['latest_retro_file']}` (baseline `{git['since_commit']}`)",
        f"- Commits since baseline: `{git['commits_since_count']}` | Diff: `{git['diff_shortstat_since'] or 'n/a'}`",
        f"- Historical retro mutations since baseline: `{len(git['historical_retro_mutations'])}` ({', '.join(git['historical_retro_mutations']) or 'none'})",
        "",
        "## 2. Manifest & Footprint",
        f"- App version: `{man.get('app_version')}` | Bench spec: `{man.get('bench_spec_version')}`",
        f"- Counts: modules=`{counts.get('modules')}`, mcp_tools=`{counts.get('mcp_tools')}`, cli_commands=`{counts.get('cli_commands')}`, spi_methods=`{counts.get('spi_methods')}`, tables=`{counts.get('tables')}`, verified_tests=`{counts.get('verified_tests')}`",
        f"- Effective SPI: `{man_section.get('effective_spi_methods_total')}` (core `{counts.get('spi_methods')}` + capability supertraits `{cap.get('traits_count')}` traits / `{cap.get('methods_count')}` methods)",
        f"- Hotspots: `shell_guard={hotspots.get('shell_guard_lines')}L` | `hypergraph={hotspots.get('hypergraph_lines')}L`",
        f"- Rust footprint (`src/kernel/contrib/distributions`): `{loc['files']}` files / `{loc['lines']}` lines",
        f"- Rust LOC by tree: {by_dir_str}",
        f"- Rust LOC trajectory: {traj_str}",
        "",
        "## 3. MCP Surface & God-Tool Probes",
        f"- Default MCP profile: `{mcp['default_mcp_profile']}` | Core tools: `{mcp['core_tools_count']}` | `core` filters `body_state`: `{mcp['core_profile_enforced_for_body_state']}`",
        f"- `body_state` actions: core=`{mcp['body_state_core_action_count']}`, full=`{mcp['body_state_full_action_count']}`, handler_arms=`{mcp['body_state_handler_arms']}` | params: core=`{mcp.get('body_state_core_param_count')}`, full=`{mcp['body_state_param_count']}` | `audit_pending_intents` fails without feature: `{mcp['body_state_audit_pending_requires_opt_in_feature']}`",
        f"- `FEATURE_CATALOG` contracts: `{len(re.findall(r'FeatureKpiContract\\s*\\{', read_text_safe(ROOT / 'src' / 'feedback' / 'feature_scorecard.rs')))}` (health gate: `agent-body body evolution --features`)",
        f"- `core` hides recent M2 params: `{mcp['core_hides_recent_m2_params']}` ({', '.join(mcp['core_hidden_m2_params']) or 'none'})",
        "",
        "## 4. Runtime-vs-Narrative & Half-Wired Control Probes",
        f"- Roadmap checkboxes: `{json.dumps(rt['roadmap_checkboxes'], ensure_ascii=False)}`",
        f"- MCP `record_best_effort`: `{rt['mcp_call_uses_record_best_effort']}` | L2 `write_ahead_audit`: `{rt['mcp_l2_uses_write_ahead_audit']}` | MCP calls `body_kernel`: `{rt['mcp_l2_uses_body_kernel']}`",
        f"- `KernelRuntimeBridge` prod LOC: `{rt['kernel_runtime_prod_lines']}` | `kernel-runtime` default feature: `{rt['kernel_runtime_default_enabled']}`",
        f"- PDP allows `confirm=true`: `{rt['pdp_allows_confirm_self_approval']}` (rejects `confirm=true`: `{rt['pdp_rejects_confirm_self_approval']}`) | High-risk match arms: `{rt['pdp_high_risk_match_arms']}`",
        f"- Half-wired probes: `issue_approval_token` prod callers=`{rt['approval_token_prod_callers']}` | `flush_audit_outbox` prod callers=`{rt['audit_outbox_prod_flush_callers']}` | process-local `NEXT_FENCING_TOKEN`: `{rt['fencing_token_uses_process_local_atomic']}`",
        f"- Fencing split: enforcers=`{rt['fencing_token_downstream_enforcers']}` (write_guards=`{rt['fencing_token_write_guards']}`, release_validators=`{rt['fencing_token_release_validators']}`, raw_mentions=`{rt['fencing_token_raw_mentions']}`) | CLI `asset register` guarded=`{rt['fencing_token_cli_asset_register_guarded']}`",
        f"- `SleepCompactionOrchestrator` prod wiring: files=`{rt['sleep_compaction_prod_files']}` ({', '.join(rt['sleep_compaction_prod_file_list']) or 'none'}), callsites=`{rt['sleep_compaction_prod_callers']}`",
        f"- `MemoryManager` `100k` scans: `{rt['memory_list_all_100k_calls']}` | Prod non-empty `contradiction_refs` writers: `{rt['memory_prod_nonempty_contradiction_writers']}` | Eagle default enabled: `{rt['eagle_default_enabled']}` (`eagle/` LOC=`{rt['eagle_rs_loc']}`)",
        "",
        "## 5. Eval, Onboarding, Release & Roadmap Consistency",
        f"- `tests/real_tasks/tasks.json`: `{ev['real_tasks_self_referential_count']}/{ev['real_tasks_total']}` self-referential | Local eval run files: `{ev['eval_run_files_count']}` (dir exists: `{ev['eval_runs_dir_exists']}`) | Repo-tracked `docs/eval/`: `{ev['repo_tracked_eval_artifacts_count']}`",
        f"- Canary 30D window end: `{ev['canary_window_end'] or 'unknown'}` (days remaining: `{ev['canary_days_remaining']}`)",
        f"- Onboarding ghost CLI commands: `{len(ev['onboarding_cli_ghost_commands'])}` | Release note staleness warnings: `{len(ev['release_note_staleness_warnings'])}`",
        f"- Documented CLI usages scanned: `{ev['doc_cli_usages_scanned']}` | Working-tree ghosts: commands=`{len(ev['working_tree_cli_ghost_commands'])}`, subcommands=`{len(ev['working_tree_cli_ghost_subcommands'])}`, flags=`{len(ev['doc_cli_unknown_flags'])}`",
        f"- Latest release tag: `{ev['latest_release_tag'] or 'unknown'}` (source: `{ev['latest_release_tag_source'] or 'none'}`) | HEAD is `{ev['release_behind_head_commits']}` commit(s) ahead | Docs valid on HEAD but missing on release: `{len(ev['release_cli_ghost_commands'])}`",
        f"- Excluded crates: `{len(ev['workspace_excluded_crates'])}` | without own `[workspace]` (unbuildable): `{len(ev['excluded_crates_unbuildable'])}` | not covered by `make check-extensions`: `{len(ev['excluded_crates_not_in_check_extensions'])}`",
        f"- `config.example.toml` keys absent from `src/`: `{len(ev['config_example_unknown_keys'])}`",
        f"- Round-7 probes: `{json.dumps(ev['round7_probes'], ensure_ascii=False)}`",
        f"- Roadmap ledger: M1 unchecked=`{rc['m1_unchecked']}`, Queue `✅`=`{rc['queue_done_count']}`, split-brain warnings=`{len(rc['warnings'])}` | ADR contradictions=`{len(adr_issues)}`",
        f"- Community files: `{json.dumps(ev['community_files'], ensure_ascii=False)}`",
    ]
    for g in ev["onboarding_cli_ghost_commands"]:
        lines.append(f"  - GHOST_CLI: {g['file']}:{g['line']} -> `{g['command']}`")
    for g in ev["working_tree_cli_ghost_commands"]:
        lines.append(f"  - GHOST_CLI_TREE: {g['file']}:{g['line']} -> `{g['command']}` ({g['reason']})")
    for g in ev["working_tree_cli_ghost_subcommands"]:
        lines.append(f"  - GHOST_SUBCOMMAND_TREE: {g['file']}:{g['line']} -> `{g['command']}` ({g['reason']})")
    for g in ev["doc_cli_unknown_flags"]:
        lines.append(f"  - GHOST_FLAG_TREE: {g['file']}:{g['line']} -> `{g['command']}` ({g['reason']})")
    for g in ev["release_cli_ghost_commands"]:
        lines.append(f"  - GHOST_ON_RELEASE: {g['file']}:{g['line']} -> `{g['command']}` ({g['reason']})")
    for path in ev["excluded_crates_unbuildable"]:
        lines.append(f"  - EXCLUDED_CRATE_UNBUILDABLE: `{path}` (no own `[workspace]` table)")
    for ck in ev["config_example_unknown_keys"]:
        lines.append(f"  - CONFIG_EXAMPLE_UNKNOWN_KEY: `config.example.toml:{ck['line']}` -> `{ck['key']}`")
    for rw in ev["release_note_staleness_warnings"]:
        lines.append(f"  - RELEASE_STALE: {rw}")
    for w in rc["warnings"]:
        lines.append(f"  - ROADMAP_WARNING: {w}")
    for ac in adr_issues:
        lines.append(f"  - ADR_CONTRADICTION: `{ac['file']}` -> {ac['reason']}")
    for ov in ev.get("outreach_version_staleness_warnings") or []:
        lines.append(f"  - OUTREACH_VERSION_STALE: {ov}")

    breaches = snap.get("stop_loss_breaches") or []
    lrt = snap.get("local_runtime_drift") or {}
    if breaches or lrt:
        lines.extend(["", "## 5b. Stop-Loss Red Lines & Local Runtime Drift"])
        lines.append(f"- Stop-loss breaches: `{len(breaches)}` ({'; '.join(breaches) or 'none'})")
        if lrt:
            db_info = lrt.get("live_db") or {}
            db_str = (
                f"size={db_info.get('size_mib')} MiB, audit_events={db_info.get('audit_events_count')}, kernel_audit={db_info.get('kernel_audit_events_count')}, kernel_total={db_info.get('kernel_event_log_total')}, delta={db_info.get('audit_kernel_parity_delta')}, active_mem={db_info.get('active_memories')}, archived_mem={db_info.get('archived_memories')}"
                if db_info.get("exists") and "error" not in db_info
                else f"exists={db_info.get('exists')}"
            )
            lines.append(
                f"- Installed binary: `{lrt.get('installed_version') or 'none'}` vs repo `{lrt.get('repo_app_version')}` (mismatch=`{lrt.get('version_mismatch')}`)"
            )
            lines.append(f"- Live `body.db`: {db_str}")

    if gh.get("enabled"):
        lines.extend(["", "## 6. Live GitHub Status & Traction"])
        if gh.get("error"):
            lines.append(f"- GitHub API error ({gh['checked_at_cst']}): `{gh['error']}`")
        else:
            tags_str = ", ".join(f"{t['name']}@{t['sha']}" for t in gh.get("remote_tags", [])[:5]) or "none"
            rel_dl_str = ", ".join(
                f"{r['tag_name']}:+{r['organic_downloads_est']}"
                for r in gh.get("releases_summary", [])
                if r.get("tag_name")
            ) or "none"
            completed_ci = gh.get("latest_completed_ci_run") or {}
            completed_ci_str = (
                f"{completed_ci.get('head_sha')} {completed_ci.get('conclusion')}"
                if completed_ci
                else "none"
            )
            lines.append(
                f"- Checked at `{gh['checked_at_cst']}`: stars=`{gh['stars']}`, forks=`{gh['forks']}`, open_issues=`{gh['open_issues']}`, releases=`{gh['releases_count']}`, tags=`[{tags_str}]`"
            )
            lines.append(
                f"- External traction: all_time_issues=`{gh['issues_all_time']}`, external_issues=`{gh['external_issues_all_time']}`, external_prs=`{gh['external_prs_all_time']}`, external_canary_issues=`{gh['external_canary_issues']}`, organic_tarball_downloads_est=`{gh['organic_tarball_downloads_est']}` ({rel_dl_str})"
            )
            latest_ga_tag = (gh.get("latest_ga_release") or {}).get("tag_name") or "none"
            unreleased_str = ", ".join(gh.get("unreleased_tags") or []) or "none"
            rel_run = gh.get("latest_release_run") or {}
            rel_run_str = (
                f"{rel_run.get('id')}({rel_run.get('head_sha')})={rel_run.get('status')}/{rel_run.get('conclusion')}"
                if rel_run
                else "none"
            )
            lines.append(
                f"- Head CI failed after release: `{gh['head_ci_failed_after_release']}` | Latest CI: `{gh.get('latest_ci_status')}/{gh.get('latest_ci_conclusion')}` | Latest completed CI: `{completed_ci_str}` | Post-release failed CI runs: `{gh.get('post_release_failed_ci_runs_count')}` | Latest CI failed job: `{gh['latest_ci_failed_job'] or 'none'}`"
            )
            lines.append(
                f"- Release pipeline health: `latest_ga={latest_ga_tag}` | `unreleased_tags=[{unreleased_str}]` | `latest_tag_missing_release={gh.get('latest_tag_missing_release')}` | `latest_release_workflow_failed={gh.get('latest_release_workflow_failed')}` (`{rel_run_str}`)"
            )
            if gh.get("latest_tag_missing_release") or gh.get("latest_release_workflow_failed"):
                lines.append(
                    f"  - RELEASE_GAP_ALERT: latest tag lacks published GitHub Release or Release workflow failed (unreleased={unreleased_str})"
                )
            for r in gh.get("recent_runs", [])[:4]:
                lines.append(
                    f"- Run `{r['id']}` (`{r['head_sha']}` · {r['name']}): `{r['status']}` / `{r['conclusion']}`"
                )
            for j in gh.get("latest_run_jobs", []):
                failed = f" failed={j['failed_steps']}" if j["failed_steps"] else ""
                lines.append(f"  - Job `{j['name']}`: `{j['status']}` / `{j['conclusion']}`{failed}")

    return "\n".join(lines) + "\n"


def build_snapshot(
    since: str | None,
    include_github: bool,
    eval_dir: str | None,
    config_arg: str | None = None,
) -> dict[str, Any]:
    cfg_path, resolved_data_dir, resolved_db_path = _resolve_runtime_paths(config_arg)
    git_info = collect_git(since)
    gh_info = collect_github() if include_github else {"enabled": False}
    published_tags = set(git_info.get("local_tags") or [])
    for r in gh_info.get("releases_summary") or []:
        if r.get("tag_name"):
            published_tags.add(str(r["tag_name"]))
    man_section = collect_manifest_and_loc(git_info.get("since_commit_full"))
    app_version = (man_section.get("manifest") or {}).get("app_version")
    release_tag, release_tag_source = _resolve_latest_release_tag(
        gh_info, git_info.get("local_tags")
    )
    effective_eval_dir = (
        Path(eval_dir)
        if eval_dir
        else (resolved_data_dir / "eval" / "real_tasks")
    )
    eval_gov = collect_eval_and_governance(
        effective_eval_dir,
        published_tags=published_tags,
        release_tag=release_tag,
        release_tag_source=release_tag_source,
    )
    eval_gov["outreach_version_staleness_warnings"] = _detect_outreach_version_staleness(app_version)
    traj = (man_section.get("rust_code") or {}).get("trajectory", {})
    return {
        "schema_version": "retro_snapshot.v7",
        "generated_at_cst": datetime.now(CST).isoformat(timespec="seconds"),
        "config_path": str(cfg_path) if cfg_path else None,
        "data_dir": str(resolved_data_dir),
        "db_path": str(resolved_db_path),
        "git": git_info,
        "manifest_and_loc": man_section,
        "mcp_surface": collect_mcp_surface(),
        "runtime_parity": collect_runtime_parity(),
        "eval_and_governance": eval_gov,
        "stop_loss_breaches": _collect_stop_loss_breaches(man_section, traj),
        "local_runtime_drift": _collect_local_runtime_drift(
            app_version, config_path=cfg_path, db_path_override=resolved_db_path
        ),
        "github": gh_info,
    }


def main() -> int:
    parser = argparse.ArgumentParser(description="Agent Body 复盘确定性事实快照采集器 (v7)")
    parser.add_argument("-c", "--config", default=None, help="指定 config.toml 路径（优先于 AGENT_BODY_CONFIG / AGENT_BODY_DATA_DIR）")
    parser.add_argument("--since", default=None, help="对比起始 commit / rev（默认自动识别最近一份复盘基线）")
    parser.add_argument("--eval-dir", default=None, help="覆盖真实任务评测产物目录")
    parser.add_argument("--github", action="store_true", help="联网采集 GitHub 仓库/Release/Tag/CI 实时状态")
    fmt = parser.add_mutually_exclusive_group()
    fmt.add_argument("--json", action="store_true", help="输出 JSON 格式（默认）")
    fmt.add_argument("--markdown", action="store_true", help="输出 Markdown 摘要格式")
    args = parser.parse_args()

    snap = build_snapshot(args.since, args.github, args.eval_dir, config_arg=args.config)
    if args.markdown:
        print(render_markdown(snap), end="")
    else:
        print(json.dumps(snap, ensure_ascii=False, indent=2))
    return 0


if __name__ == "__main__":
    sys.exit(main())
