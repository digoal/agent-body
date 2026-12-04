#!/usr/bin/env python3
"""Deterministic evidence-snapshot collector for Agent Body retrospectives.

Collects objective repository, manifest, MCP surface, runtime-parity,
real-task eval, community health, and optional live GitHub CI/Release signals
without modifying workspace state.
"""

from __future__ import annotations

import argparse
import json
import re
import ssl
import subprocess
import sys
import urllib.error
import urllib.request
from datetime import datetime, timedelta, timezone
from pathlib import Path
from typing import Any

ROOT = Path(__file__).resolve().parents[3]
CST = timezone(timedelta(hours=8))
GITHUB_API_BASE = "https://api.github.com/repos/digoal/agent-body"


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

    return {
        "branch": branch,
        "head_sha": head_sha,
        "head_short": head_short,
        "head_date": head_date,
        "dirty_files_count": len(status_out.splitlines()) if status_out else 0,
        "tags": tags_out.splitlines() if tags_out else [],
        "latest_retro_file": str(latest_retro.relative_to(ROOT)) if latest_retro else None,
        "since_commit": baseline[:12] if baseline else None,
        "commits_since_count": len(commits_since),
        "commits_since": commits_since,
        "diff_shortstat_since": shortstat_since,
    }


def collect_manifest_and_loc() -> dict[str, Any]:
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

    rs_dirs = ("src", "kernel", "contrib", "distributions")
    rs_files = 0
    rs_lines = 0
    for d in rs_dirs:
        base = ROOT / d
        if not base.exists():
            continue
        for p in base.rglob("*.rs"):
            if "target" in p.parts:
                continue
            rs_files += 1
            rs_lines += len(p.read_text(encoding="utf-8").splitlines())

    return {
        "manifest": manifest,
        "rust_code": {"files": rs_files, "lines": rs_lines},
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

    ops_text = read_text_safe(ROOT / "src" / "api" / "mcp_schemas_ops.rs")
    body_state_actions: list[str] = []
    body_state_params: list[str] = []
    idx = ops_text.find('"name": "body_state"')
    if idx != -1:
        block_start = ops_text.rfind("serde_json::json!(", 0, idx)
        if block_start != -1:
            block = extract_balanced_block(ops_text, ops_text.find("{", block_start), "{", "}")
            m_enum = re.search(r'"action"\s*:\s*\{[^}]*?"enum"\s*:\s*\[([^\]]+)\]', block, re.S)
            if m_enum:
                body_state_actions = re.findall(r'"([^"]+)"', m_enum.group(1))
            props_pos = block.find('"properties"')
            if props_pos != -1:
                brace_pos = block.find("{", props_pos)
                if brace_pos != -1:
                    props_block = extract_balanced_block(block, brace_pos, "{", "}")
                    # Match keys at top indentation level inside properties
                    body_state_params = re.findall(r'^\s{24}"([a-z0-9_]+)"\s*:', props_block, re.M)
                    if not body_state_params:
                        body_state_params = re.findall(r'"([a-z0-9_]+)"\s*:\s*\{', props_block)

    audit_intent_fails_without_feature = (
        'action=audit_pending_intents requires the kernel-runtime feature'
        in read_text_safe(ROOT / "src" / "api" / "mcp_tools" / "body_handlers.rs")
    )

    return {
        "default_mcp_profile": default_profile,
        "core_tools_count": len(core_tools),
        "core_tools": core_tools,
        "body_state_action_count": len(body_state_actions),
        "body_state_actions": body_state_actions,
        "body_state_param_count": len(body_state_params),
        "body_state_audit_pending_requires_opt_in_feature": audit_intent_fails_without_feature,
    }


def prod_part(text: str) -> str:
    m = re.search(r"(?m)^#\[cfg\(test\)\]", text)
    return text[: m.start()] if m else text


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

    pdp_arms = len(re.findall(r"Some\(\(", policy_text))
    mem_100k_scans = len(re.findall(r"list_all_memories\(\s*100_000\s*\)", mem_mod))

    # Count non-test production MemoryRecord initializers with non-empty contradiction_refs
    nonempty_contradiction_writers = 0
    src_root = ROOT / "src"
    for p in src_root.rglob("*.rs"):
        prod = prod_part(read_text_safe(p))
        for m in re.finditer(r"contradiction_refs\s*:\s*([^,\n}]+)", prod):
            rhs = m.group(1).strip()
            if (
                rhs in ("Vec::new()", "vec![]", "contradiction_refs")
                or rhs.startswith(("row", "serde_json::", "item.", "Vec<", "Option<"))
            ):
                continue
            nonempty_contradiction_writers += 1

    default_features_enabled = bool(
        re.search(r'(?m)^default\s*=\s*\[[^\]]*"kernel-runtime"', cargo_text)
    )

    return {
        "roadmap_checkboxes": checkboxes,
        "mcp_call_uses_record_best_effort": "AuditLogger::record_best_effort" in mcp_mod,
        "kernel_runtime_prod_lines": len(kernel_bridge.splitlines()) if kernel_bridge else 0,
        "kernel_runtime_default_enabled": default_features_enabled,
        "pdp_reads_untrusted_args_confirm": 'args.get("confirm")' in policy_text,
        "pdp_high_risk_match_arms": pdp_arms,
        "memory_list_all_100k_calls": mem_100k_scans,
        "memory_prod_nonempty_contradiction_writers": nonempty_contradiction_writers,
        "memory_lifecycle_persists_contradiction_refs": "update_trust" in mem_lifecycle
        or "contradiction_refs" in mem_lifecycle,
    }


def collect_eval_and_governance(eval_dir: Path | None = None) -> dict[str, Any]:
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
        "community_files": community,
    }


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
        return None, f"HTTP {exc.code}: {exc.reason}"
    except (urllib.error.URLError, ssl.SSLError) as exc:
        # macOS 常见系统 Python 缺少根证书链时退回 curl 读取系统信任库
        rc, out, err = run_cmd(
            [
                "curl",
                "-fsSL",
                "--max-time",
                str(timeout),
                "-H",
                "Accept: application/vnd.github+json",
                "-H",
                "User-Agent: agent-body-retro-snapshot",
                url,
            ],
            timeout=timeout + 2,
        )
        if rc == 0 and out:
            try:
                return json.loads(out), None
            except json.JSONDecodeError as jexc:
                return None, f"curl JSON decode failed: {jexc}"
        return None, f"{exc} (curl fallback failed: {err or f'exit {rc}'})"
    except Exception as exc:
        return None, str(exc)


def collect_github() -> dict[str, Any]:
    checked_at = datetime.now(CST).isoformat(timespec="seconds")
    repo_data, repo_err = http_get_json(GITHUB_API_BASE)
    if repo_err or not isinstance(repo_data, dict):
        return {"enabled": True, "checked_at_cst": checked_at, "error": repo_err or "empty"}

    rel_data, rel_err = http_get_json(f"{GITHUB_API_BASE}/releases?per_page=10")
    runs_data, runs_err = http_get_json(f"{GITHUB_API_BASE}/actions/runs?per_page=5")

    runs_summary: list[dict[str, Any]] = []
    latest_jobs: list[dict[str, Any]] = []
    if isinstance(runs_data, dict):
        for r in runs_data.get("workflow_runs", [])[:5]:
            runs_summary.append(
                {
                    "id": r.get("id"),
                    "name": r.get("name"),
                    "head_sha": (r.get("head_sha") or "")[:7],
                    "status": r.get("status"),
                    "conclusion": r.get("conclusion"),
                    "created_at": r.get("created_at"),
                }
            )
        if runs_summary:
            latest_id = runs_summary[0]["id"]
            jobs_data, _ = http_get_json(f"{GITHUB_API_BASE}/actions/runs/{latest_id}/jobs")
            if isinstance(jobs_data, dict):
                for j in jobs_data.get("jobs", []):
                    failed_steps = [
                        s.get("name")
                        for s in j.get("steps", [])
                        if s.get("conclusion") == "failure"
                    ]
                    latest_jobs.append(
                        {
                            "name": j.get("name"),
                            "status": j.get("status"),
                            "conclusion": j.get("conclusion"),
                            "failed_steps": failed_steps,
                        }
                    )

    return {
        "enabled": True,
        "checked_at_cst": checked_at,
        "stars": repo_data.get("stargazers_count"),
        "forks": repo_data.get("forks_count"),
        "open_issues": repo_data.get("open_issues_count"),
        "releases_count": len(rel_data) if isinstance(rel_data, list) else None,
        "releases_error": rel_err,
        "runs_error": runs_err,
        "recent_runs": runs_summary,
        "latest_run_jobs": latest_jobs,
    }


def render_markdown(snap: dict[str, Any]) -> str:
    git = snap["git"]
    man = snap["manifest_and_loc"]["manifest"]
    counts = man.get("counts", {})
    loc = snap["manifest_and_loc"]["rust_code"]
    mcp = snap["mcp_surface"]
    rt = snap["runtime_parity"]
    ev = snap["eval_and_governance"]
    gh = snap["github"]

    lines = [
        f"# Agent Body Retrospective Snapshot ({snap['generated_at_cst']})",
        "",
        "## 1. Git & Baseline",
        f"- Branch / HEAD: `{git['branch']}@{git['head_short']}` ({git['head_date']})",
        f"- Dirty files: `{git['dirty_files_count']}` | Tags: `{len(git['tags'])}` ({', '.join(git['tags']) or 'none'})",
        f"- Previous retro: `{git['latest_retro_file']}` (baseline `{git['since_commit']}`)",
        f"- Commits since baseline: `{git['commits_since_count']}` | Diff: `{git['diff_shortstat_since'] or 'n/a'}`",
        "",
        "## 2. Manifest & Footprint",
        f"- App version: `{man.get('app_version')}` | Bench spec: `{man.get('bench_spec_version')}`",
        f"- Counts: modules=`{counts.get('modules')}`, mcp_tools=`{counts.get('mcp_tools')}`, cli_commands=`{counts.get('cli_commands')}`, spi_methods=`{counts.get('spi_methods')}`, tables=`{counts.get('tables')}`, verified_tests=`{counts.get('verified_tests')}`",
        f"- Rust footprint (`src/kernel/contrib/distributions`): `{loc['files']}` files / `{loc['lines']}` lines",
        "",
        "## 3. MCP Surface & God-Tool Probes",
        f"- Default MCP profile: `{mcp['default_mcp_profile']}` | Core tools: `{mcp['core_tools_count']}`",
        f"- `body_state` actions: `{mcp['body_state_action_count']}` | params: `{mcp['body_state_param_count']}` | `audit_pending_intents` fails without opt-in feature: `{mcp['body_state_audit_pending_requires_opt_in_feature']}`",
        "",
        "## 4. Runtime-vs-Narrative Parity Probes",
        f"- Roadmap checkboxes: `{json.dumps(rt['roadmap_checkboxes'], ensure_ascii=False)}`",
        f"- Flagship MCP `record_best_effort`: `{rt['mcp_call_uses_record_best_effort']}` | `KernelRuntimeBridge` prod LOC: `{rt['kernel_runtime_prod_lines']}` | `kernel-runtime` default feature: `{rt['kernel_runtime_default_enabled']}`",
        f"- PDP reads `args.get(\"confirm\")`: `{rt['pdp_reads_untrusted_args_confirm']}` | High-risk match arms: `{rt['pdp_high_risk_match_arms']}`",
        f"- `MemoryManager` `list_all_memories(100_000)` calls: `{rt['memory_list_all_100k_calls']}` | Non-empty prod `contradiction_refs` writers: `{rt['memory_prod_nonempty_contradiction_writers']}`",
        "",
        "## 5. Eval & Community Governance",
        f"- `tests/real_tasks/tasks.json`: `{ev['real_tasks_self_referential_count']}/{ev['real_tasks_total']}` self-referential | Eval run files: `{ev['eval_run_files_count']}` (dir exists: `{ev['eval_runs_dir_exists']}`)",
        f"- Community files: `{json.dumps(ev['community_files'], ensure_ascii=False)}`",
    ]

    if gh.get("enabled"):
        lines.extend(["", "## 6. Live GitHub Status"])
        if gh.get("error"):
            lines.append(f"- GitHub API error ({gh['checked_at_cst']}): `{gh['error']}`")
        else:
            lines.append(
                f"- Checked at `{gh['checked_at_cst']}`: stars=`{gh['stars']}`, forks=`{gh['forks']}`, open_issues=`{gh['open_issues']}`, releases=`{gh['releases_count']}`"
            )
            for r in gh.get("recent_runs", [])[:3]:
                lines.append(
                    f"- Run `{r['id']}` (`{r['head_sha']}` · {r['name']}): `{r['status']}` / `{r['conclusion']}`"
                )
            for j in gh.get("latest_run_jobs", []):
                failed = f" failed={j['failed_steps']}" if j["failed_steps"] else ""
                lines.append(f"  - Job `{j['name']}`: `{j['status']}` / `{j['conclusion']}`{failed}")

    return "\n".join(lines) + "\n"


def build_snapshot(since: str | None, include_github: bool, eval_dir: str | None) -> dict[str, Any]:
    return {
        "generated_at_cst": datetime.now(CST).isoformat(timespec="seconds"),
        "git": collect_git(since),
        "manifest_and_loc": collect_manifest_and_loc(),
        "mcp_surface": collect_mcp_surface(),
        "runtime_parity": collect_runtime_parity(),
        "eval_and_governance": collect_eval_and_governance(Path(eval_dir) if eval_dir else None),
        "github": collect_github() if include_github else {"enabled": False},
    }


def main() -> int:
    parser = argparse.ArgumentParser(description="Agent Body 复盘确定性事实快照采集器")
    parser.add_argument("--since", default=None, help="对比起始 commit / rev（默认自动识别最近一份复盘基线）")
    parser.add_argument("--eval-dir", default=None, help="覆盖真实任务评测产物目录")
    parser.add_argument("--github", action="store_true", help="联网采集 GitHub 仓库/Release/CI 实时状态")
    fmt = parser.add_mutually_exclusive_group()
    fmt.add_argument("--json", action="store_true", help="输出 JSON 格式（默认）")
    fmt.add_argument("--markdown", action="store_true", help="输出 Markdown 摘要格式")
    args = parser.parse_args()

    snap = build_snapshot(args.since, args.github, args.eval_dir)
    if args.markdown:
        print(render_markdown(snap), end="")
    else:
        print(json.dumps(snap, ensure_ascii=False, indent=2))
    return 0


if __name__ == "__main__":
    sys.exit(main())
