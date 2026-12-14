#!/usr/bin/env python3
"""Deterministic R7-T5 (30-day external Canary) feedback drafting and tally tool.

Subcommands:
  draft  Read-only helper for external testers to produce a redacted GitHub
         Issue Form Markdown draft matching `.github/ISSUE_TEMPLATE/canary_feedback.yml`.
  tally  Maintainer helper to fetch or load Canary issues, deduplicate by
         external developer, enforce CANARY-30D.md acceptance criteria, and emit
         an objective GO / IN_PROGRESS / PIVOT_REQUIRED gate report.
"""

from __future__ import annotations

import argparse
import datetime as dt
import json
import os
import platform
import re
import shutil
import sqlite3
import subprocess
import sys
import urllib.error
import urllib.parse
import urllib.request
from pathlib import Path
from typing import Any

ROOT = Path(__file__).resolve().parent.parent

FIELD_HEADERS: dict[str, str] = {
    "platform": "OS / Architecture",
    "version": "Agent Body Version / Commit",
    "client": "Primary MCP / CLI Client",
    "profile": "MCP Tool Profile Used",
    "days_used": "Consecutive / Active Trial Days",
    "workflow": "Real Workload & Cross-Session Usage Summary",
    "metrics": "Optional Quantitative Observations (Dual-Metric Preferred)",
    "friction": "Friction, Bugs, False Positives, or Safety Blocks Encountered",
    "privacy_check": "Sanitization Checklist",
}

PLATFORM_CHOICES = ("linux-x86_64", "linux-arm64", "macos-arm64", "macos-x86_64", "other")
CLIENT_CHOICES = ("claude-code", "codex", "gemini-cli", "cursor", "agy", "cli-only", "other")
PROFILE_MAP = {
    "core": "core (default 10 tools)",
    "core (default 10 tools)": "core (default 10 tools)",
    "dev": "dev",
    "ops": "ops",
    "full": "full",
}

SANITIZE_CHECK_LABEL = (
    "I confirm this report contains no secrets, tokens, private internal hosts, "
    "or proprietary code."
)

_SECRET_PATTERNS: tuple[tuple[re.Pattern[str], str], ...] = (
    (re.compile(r"\bsk-[A-Za-z0-9_-]{8,}\b"), "[REDACTED_KEY]"),
    (re.compile(r"\bgh[pous]_[A-Za-z0-9]{10,}\b"), "[REDACTED_TOKEN]"),
    (re.compile(r"\bgithub_pat_[A-Za-z0-9_]{10,}\b"), "[REDACTED_TOKEN]"),
    (re.compile(r"\bAKIA[0-9A-Z]{16}\b"), "[REDACTED_AWS_KEY]"),
    (re.compile(r"(?i)\b(Bearer\s+)[A-Za-z0-9._~+/=-]{8,}"), r"\1[REDACTED_TOKEN]"),
)

_PATH_PATTERNS: tuple[tuple[re.Pattern[str], str], ...] = (
    (re.compile(r"/Users/[^/\s\"'`,;)]+"), "<HOME>"),
    (re.compile(r"/home/[^/\s\"'`,;)]+"), "<HOME>"),
    (re.compile(r"/root(?=[/\s\"'`,;:)]|$)"), "<HOME>"),
)

_PRIVATE_IP_PATTERNS: tuple[tuple[re.Pattern[str], str], ...] = (
    (re.compile(r"\b10\.\d{1,3}\.\d{1,3}\.\d{1,3}\b"), "<PRIVATE_IP>"),
    (re.compile(r"\b192\.168\.\d{1,3}\.\d{1,3}\b"), "<PRIVATE_IP>"),
    (re.compile(r"\b172\.(?:1[6-9]|2\d|3[01])\.\d{1,3}\.\d{1,3}\b"), "<PRIVATE_IP>"),
)


def inspect_local_usage_evidence(db_path: Path | None = None) -> str | None:
    """Open local body.db strictly read-only and return sanitized aggregate usage counts."""
    if db_path is None:
        base_dir = Path(os.environ.get("AGENT_BODY_HOME", str(Path.home() / ".agent-body")))
        db_path = base_dir / "body.db"
    if not db_path.exists() or not db_path.is_file():
        return None
    uri = f"file:{urllib.parse.quote(str(db_path.resolve()))}?mode=ro"
    try:
        conn = sqlite3.connect(uri, uri=True, timeout=2.0)
    except sqlite3.Error:
        return None
    try:
        tables = {
            row[0]
            for row in conn.execute(
                "SELECT name FROM sqlite_master WHERE type='table'"
            ).fetchall()
        }
        parts: list[str] = []
        date_points: list[str] = []
        for tbl, label in (
            ("memories", "memories"),
            ("body_checkpoints", "checkpoints"),
            ("audit_events", "audit_events"),
            ("sessions", "sessions"),
        ):
            if tbl not in tables:
                continue
            try:
                cnt = conn.execute(f"SELECT COUNT(*) FROM {tbl}").fetchone()[0]
                parts.append(f"{label}={cnt}")
                cols = {
                    row[1]
                    for row in conn.execute(f"PRAGMA table_info({tbl})").fetchall()
                }
                ts_col = (
                    "created_at"
                    if "created_at" in cols
                    else ("started_at" if "started_at" in cols else None)
                )
                if ts_col:
                    lo, hi = conn.execute(
                        f"SELECT MIN(substr({ts_col}, 1, 10)), MAX(substr({ts_col}, 1, 10)) FROM {tbl} WHERE length({ts_col}) >= 10"
                    ).fetchone()
                    if lo:
                        date_points.append(str(lo))
                    if hi:
                        date_points.append(str(hi))
            except sqlite3.Error:
                continue
        if not parts:
            return None
        span = ""
        if date_points:
            span = f", span={min(date_points)}..{max(date_points)}"
        return sanitize_text(f"- Local DB evidence (read-only aggregates): {', '.join(parts)}{span}")
    finally:
        conn.close()


def sanitize_text(text: str) -> str:
    """Redact local user paths, common credentials/tokens, and private IPv4 hosts."""
    out = text
    for pattern, replacement in _PATH_PATTERNS:
        out = pattern.sub(replacement, out)
    for pattern, replacement in _SECRET_PATTERNS:
        out = pattern.sub(replacement, out)
    for pattern, replacement in _PRIVATE_IP_PATTERNS:
        out = pattern.sub(replacement, out)
    return out


def detect_platform_label() -> str:
    """Map host OS/arch onto `.github/ISSUE_TEMPLATE/canary_feedback.yml` choices."""
    sys_name = platform.system().lower()
    mach = platform.machine().lower()
    if sys_name == "linux":
        if mach in ("x86_64", "amd64"):
            return "linux-x86_64"
        if mach in ("aarch64", "arm64"):
            return "linux-arm64"
    elif sys_name == "darwin":
        if mach in ("arm64", "aarch64"):
            return "macos-arm64"
        if mach in ("x86_64", "amd64"):
            return "macos-x86_64"
    return "other"


def resolve_binary(explicit_bin: str | None) -> str | None:
    """Locate agent-body binary without mutating host state."""
    if explicit_bin:
        candidate = Path(explicit_bin)
        if candidate.exists() and os.access(candidate, os.X_OK):
            return str(candidate)
        resolved = shutil.which(explicit_bin)
        return resolved
    env_bin = os.environ.get("AGENT_BODY_BIN")
    if env_bin and Path(env_bin).exists() and os.access(env_bin, os.X_OK):
        return env_bin
    rel_bin = ROOT / "target" / "release" / "agent-body"
    if rel_bin.exists() and os.access(rel_bin, os.X_OK):
        return str(rel_bin)
    return shutil.which("agent-body")


def inspect_binary_version_and_preflight(
    bin_path: str | None, *, skip_preflight: bool
) -> tuple[str, str]:
    """Read version and aggregate preflight counts only (no raw paths echoed)."""
    if not bin_path:
        return "unknown (binary not found)", "preflight: skipped (binary not found)"

    version_str = "unknown"
    try:
        ver = subprocess.run(
            [bin_path, "--version"],
            capture_output=True,
            text=True,
            timeout=10,
            check=False,
        )
        raw_ver = (ver.stdout or ver.stderr).strip()
        m = re.search(r"([0-9]+\.[0-9]+\.[0-9]+(?:-[A-Za-z0-9.]+)?)", raw_ver)
        if m:
            version_str = f"v{m.group(1)}"
        elif raw_ver:
            version_str = sanitize_text(raw_ver.splitlines()[0])
    except (OSError, subprocess.SubprocessError):
        version_str = "unknown"

    if skip_preflight:
        return version_str, "preflight: skipped (--skip-preflight)"

    try:
        pre = subprocess.run(
            [bin_path, "preflight"],
            capture_output=True,
            text=True,
            timeout=15,
            check=False,
        )
        combined = f"{pre.stdout}\n{pre.stderr}"
        # Prefer richer version+commit string emitted by `preflight` (e.g. `v1.2.8 (9fe0c61, ...)`)
        cm = re.search(r"(v[0-9]+\.[0-9]+\.[0-9]+(?:-[A-Za-z0-9.]+)?)\s*\(([0-9a-f]{7,40})\b", combined)
        if cm:
            version_str = f"{cm.group(1)} ({cm.group(2)})"
        pass_cnt = len(re.findall(r"\bPASS\b", combined))
        fail_cnt = len(re.findall(r"\bFAIL\b", combined))
        warn_cnt = len(re.findall(r"\bWARN\b", combined))
        req_pass = len(re.findall(r"\bPASS\s+REQUIRED\b", combined))
        req_fail = len(re.findall(r"\bFAIL\s+REQUIRED\b", combined))
        summary = (
            f"preflight: {pass_cnt} PASS, {fail_cnt} FAIL, {warn_cnt} WARN "
            f"(required: {req_pass} PASS, {req_fail} FAIL, exit={pre.returncode})"
        )
    except (OSError, subprocess.SubprocessError) as exc:
        summary = f"preflight: error ({sanitize_text(str(exc))})"

    return version_str, summary


def _fmt_pct(value: Any) -> str:
    if isinstance(value, (int, float)):
        return f"{value * 100.0:+.2f}% reduction ({value:+.4f})"
    return "n/a"


def summarize_eval_reports(report_paths: list[str]) -> list[str]:
    """Extract sanitized dual-metric summaries from `real_task_eval.py report` JSON."""
    lines: list[str] = []
    seen_uncached: str | None = None
    seen_cache_inclusive: str | None = None

    for raw_path in report_paths:
        p = Path(raw_path)
        if not p.exists():
            raise SystemExit(
                f"ERROR: eval report not found: {raw_path} (请先运行 `python3 scripts/real_task_eval.py report --json-out {raw_path}` 生成)"
            )
        data = json.loads(p.read_text(encoding="utf-8"))
        metric = str(data.get("token_metric") or "uncached")
        track = str(data.get("track") or "default")
        passed = data.get("passed")
        tvc = data.get("treatment_vs_control") or {}

        uncached_val = tvc.get("uncached_token_reduction_actual")
        if uncached_val is None and metric == "uncached":
            uncached_val = data.get("token_reduction_actual")
        ci_val = tvc.get("cache_inclusive_token_reduction_actual")
        if ci_val is None:
            ci_val = data.get("cache_inclusive_token_reduction_actual")

        if uncached_val is not None:
            seen_uncached = _fmt_pct(uncached_val)
        if ci_val is not None:
            seen_cache_inclusive = _fmt_pct(ci_val)

        turns_val = tvc.get("turns_reduction_actual")
        lat_val = tvc.get("latency_reduction_actual")
        sr_t = data.get("success_rate")
        sr_c = data.get("baseline_success_rate")
        runs = (
            data.get("run_count")
            if data.get("run_count") is not None
            else (data.get("total_runs") or data.get("runs_count"))
        )

        lines.append(
            f"- eval report (`track={track}`, `token_metric={metric}`, `passed={passed}`, `runs={runs}`): "
            f"success_rate={sr_c} -> {sr_t}; "
            f"turns_reduction={_fmt_pct(turns_val)}; latency_reduction={_fmt_pct(lat_val)}"
        )

    if seen_uncached is not None or seen_cache_inclusive is not None:
        lines.insert(
            0,
            f"- dual-metric summary: uncached={seen_uncached or 'not provided'}; "
            f"cache_inclusive={seen_cache_inclusive or 'not provided'}",
        )
    return lines


def build_draft_markdown(args: argparse.Namespace) -> str:
    """Render an Issue Form Markdown draft compliant with canary_feedback.yml."""
    bin_path = resolve_binary(args.bin)
    detected_version, preflight_summary = inspect_binary_version_and_preflight(
        bin_path, skip_preflight=args.skip_preflight
    )
    version_val = sanitize_text(args.version or detected_version)
    plat_val = args.platform or detect_platform_label()
    profile_val = PROFILE_MAP[args.profile.strip().lower()]
    days_val = f"{args.days} days"

    workflow_val = sanitize_text(
        args.workflow
        or "Used on a multi-day repository across multiple sessions (describe redacted tasks here)."
    )
    friction_val = sanitize_text(
        args.friction
        or "Describe any setup friction, hook false positives, recall gaps, or say 'none observed' if clean."
    )

    metric_lines: list[str] = [preflight_summary]
    db_evidence = inspect_local_usage_evidence()
    if db_evidence:
        metric_lines.append(db_evidence)
    if args.eval_reports:
        metric_lines.extend(summarize_eval_reports(args.eval_reports))
    else:
        metric_lines.append(
            "- Qualitative only (optional: attach dual-metric `uncached` and `cache_inclusive` outputs from `scripts/real_task_eval.py report`)."
        )
    metrics_val = sanitize_text("\n".join(metric_lines))

    checked = "x" if args.confirm_sanitized else " "
    sections = [
        (FIELD_HEADERS["platform"], plat_val),
        (FIELD_HEADERS["version"], version_val),
        (FIELD_HEADERS["client"], args.client),
        (FIELD_HEADERS["profile"], profile_val),
        (FIELD_HEADERS["days_used"], days_val),
        (FIELD_HEADERS["workflow"], workflow_val),
        (FIELD_HEADERS["metrics"], metrics_val),
        (FIELD_HEADERS["friction"], friction_val),
        (FIELD_HEADERS["privacy_check"], f"- [{checked}] {SANITIZE_CHECK_LABEL}"),
    ]
    return "\n\n".join(f"### {title}\n\n{body}" for title, body in sections) + "\n"


def parse_issue_form_body(body: str) -> dict[str, str]:
    """Parse GitHub Issue Form markdown headings into canonical field keys."""
    header_to_key = {v.lower(): k for k, v in FIELD_HEADERS.items()}
    parsed: dict[str, str] = {}
    current_key: str | None = None
    buf: list[str] = []

    for line in body.splitlines():
        m = re.match(r"^###\s+(.+?)\s*$", line)
        if m:
            if current_key is not None:
                parsed[current_key] = "\n".join(buf).strip()
            heading = m.group(1).strip().lower()
            current_key = header_to_key.get(heading)
            buf = []
        elif current_key is not None:
            buf.append(line)

    if current_key is not None:
        parsed[current_key] = "\n".join(buf).strip()
    return parsed


def _is_empty_response(text: str) -> bool:
    cleaned = text.strip()
    if not cleaned:
        return True
    return cleaned.lower() in {"_no response_", "no response"}


def _parse_days(raw: str) -> int | None:
    if _is_empty_response(raw):
        return None
    m = re.search(r"\b(\d+)\b", raw)
    return int(m.group(1)) if m else None


def _has_privacy_checked(raw: str) -> bool:
    return bool(re.search(r"-\s*\[[xX]\]", raw))


def _has_dual_metrics(raw: str) -> bool:
    if _is_empty_response(raw):
        return False
    lower = raw.lower()
    return ("uncached" in lower) and (
        "cache_inclusive" in lower or "cache-inclusive" in lower
    )


def load_issues(
    *,
    input_path: str | None,
    repo: str,
    label: str,
    state: str,
) -> list[dict[str, Any]]:
    """Load GitHub issues from local JSON fixture or GitHub API."""
    if input_path:
        raw = json.loads(Path(input_path).read_text(encoding="utf-8"))
        if isinstance(raw, dict) and isinstance(raw.get("issues"), list):
            return raw["issues"]
        if isinstance(raw, list):
            return raw
        raise ValueError(f"Unsupported issues JSON structure in {input_path}")

    query = urllib.parse.urlencode({"labels": label, "state": state, "per_page": 100})
    endpoint = f"repos/{repo}/issues?{query}"
    if shutil.which("gh"):
        proc = subprocess.run(
            ["gh", "api", "--paginate", endpoint],
            capture_output=True,
            text=True,
            timeout=30,
            check=False,
        )
        if proc.returncode == 0 and proc.stdout.strip():
            data = json.loads(proc.stdout)
            if isinstance(data, list):
                return data

    url = f"https://api.github.com/{endpoint}"
    headers = {
        "Accept": "application/vnd.github+json",
        "User-Agent": "agent-body-canary-tally",
    }
    token = os.environ.get("GITHUB_TOKEN") or os.environ.get("GH_TOKEN")
    if token:
        headers["Authorization"] = f"Bearer {token}"
    req = urllib.request.Request(url, headers=headers)
    try:
        with urllib.request.urlopen(req, timeout=20) as resp:  # noqa: S310
            data = json.loads(resp.read().decode("utf-8"))
    except urllib.error.URLError as exc:
        raise RuntimeError(f"Failed to fetch GitHub issues from {url}: {exc}") from exc
    if not isinstance(data, list):
        raise RuntimeError(f"Unexpected GitHub API payload from {url}")
    return data


def tally_issues(
    issues: list[dict[str, Any]],
    *,
    exclude_authors: set[str],
    min_days: int,
    min_testers: int,
    window_end: dt.date | None,
    as_of: dt.date,
) -> dict[str, Any]:
    """Evaluate R7-T5 CANARY-30D exit gate deterministically."""
    pull_requests_skipped = 0
    excluded_author_issues: list[dict[str, Any]] = []
    by_author: dict[str, list[dict[str, Any]]] = {}

    for issue in issues:
        if issue.get("pull_request"):
            pull_requests_skipped += 1
            continue
        number = issue.get("number")
        author = str(((issue.get("user") or {}).get("login")) or "unknown").strip()
        author_key = author.lower()
        if author_key in exclude_authors:
            excluded_author_issues.append({"number": number, "author": author})
            continue

        fields = parse_issue_form_body(str(issue.get("body") or ""))
        days = _parse_days(fields.get("days_used", ""))
        workflow_ok = not _is_empty_response(fields.get("workflow", ""))
        friction_ok = not _is_empty_response(fields.get("friction", ""))
        privacy_ok = _has_privacy_checked(fields.get("privacy_check", ""))
        dual_metrics = _has_dual_metrics(fields.get("metrics", ""))

        reasons: list[str] = []
        if days is None or days < min_days:
            reasons.append(f"days<{min_days} (got {days})")
        if not workflow_ok:
            reasons.append("missing_workflow")
        if not friction_ok:
            reasons.append("missing_friction")
        if not privacy_ok:
            reasons.append("privacy_unchecked")

        record = {
            "number": number,
            "title": str(issue.get("title") or ""),
            "state": str(issue.get("state") or ""),
            "author": author,
            "platform": fields.get("platform", ""),
            "version": fields.get("version", ""),
            "client": fields.get("client", ""),
            "profile": fields.get("profile", ""),
            "days_used": days,
            "dual_metrics_reported": dual_metrics,
            "qualified": len(reasons) == 0,
            "rejection_reasons": reasons,
        }
        by_author.setdefault(author_key, []).append(record)

    qualified_testers: list[dict[str, Any]] = []
    disqualified_testers: list[dict[str, Any]] = []
    dual_metric_testers = 0

    for author_key in sorted(by_author):
        records = by_author[author_key]
        valid = [r for r in records if r["qualified"]]
        if valid:
            best = max(valid, key=lambda r: (r["days_used"] or 0, int(bool(r["dual_metrics_reported"]))))
            has_dual = any(r["dual_metrics_reported"] for r in valid)
            if has_dual:
                dual_metric_testers += 1
            qualified_testers.append(
                {
                    "author": best["author"],
                    "issue_numbers": [r["number"] for r in records],
                    "max_days_used": best["days_used"],
                    "client": best["client"],
                    "platform": best["platform"],
                    "version": best["version"],
                    "profile": best["profile"],
                    "dual_metrics_reported": has_dual,
                }
            )
        else:
            disqualified_testers.append(
                {
                    "author": records[0]["author"],
                    "issue_numbers": [r["number"] for r in records],
                    "rejection_reasons": sorted(
                        {reason for r in records for reason in r["rejection_reasons"]}
                    ),
                }
            )

    qualified_count = len(qualified_testers)
    if qualified_count >= min_testers:
        verdict = "GO"
    elif window_end is not None and as_of > window_end:
        verdict = "PIVOT_REQUIRED"
    else:
        verdict = "IN_PROGRESS"

    return {
        "as_of": as_of.isoformat(),
        "window_end": window_end.isoformat() if window_end else None,
        "min_days_required": min_days,
        "min_testers_required": min_testers,
        "raw_issues_seen": len(issues),
        "pull_requests_skipped": pull_requests_skipped,
        "excluded_author_issues": excluded_author_issues,
        "unique_external_authors": len(by_author),
        "qualified_external_testers": qualified_count,
        "dual_metric_qualified_testers": dual_metric_testers,
        "verdict": verdict,
        "testers": qualified_testers,
        "disqualified_external_authors": disqualified_testers,
    }


def render_tally_markdown(report: dict[str, Any]) -> str:
    """Format the R7-T5 gate report as concise, readable Markdown."""
    lines = [
        "# R7-T5 30-Day External Canary Tally",
        "",
        f"- **Verdict**: `{report['verdict']}`",
        f"- **As Of**: `{report['as_of']}` (window_end: `{report['window_end'] or 'unset'}`)",
        f"- **Qualified External Testers (>= {report['min_days_required']} days, redacted & with friction)**: "
        f"`{report['qualified_external_testers']} / {report['min_testers_required']}`",
        f"- **Dual-Metric (`uncached` + `cache_inclusive`) Reports**: `{report['dual_metric_qualified_testers']}`",
        f"- **Unique External Authors**: `{report['unique_external_authors']}` "
        f"(excluded author issues: `{len(report['excluded_author_issues'])}`, "
        f"PRs skipped: `{report['pull_requests_skipped']}`)",
    ]
    if report["testers"]:
        lines.extend(
            [
                "",
                "## Qualified External Testers",
                "",
                "| Author | Issues | Days | Client | Profile | Platform | Dual Metric |",
                "|---|---|---:|---|---|---|---|",
            ]
        )
        for t in report["testers"]:
            issues_str = ", ".join(f"#{n}" for n in t["issue_numbers"] if n is not None)
            lines.append(
                f"| `{t['author']}` | {issues_str or '-'} | {t['max_days_used']} | "
                f"`{t['client']}` | `{t['profile']}` | `{t['platform']}` | "
                f"`{'yes' if t['dual_metrics_reported'] else 'no'}` |"
            )
    if report["disqualified_external_authors"]:
        lines.extend(
            [
                "",
                "## Excluded / Incomplete External Submissions",
                "",
                "| Author | Issues | Reasons |",
                "|---|---|---|",
            ]
        )
        for d in report["disqualified_external_authors"]:
            issues_str = ", ".join(f"#{n}" for n in d["issue_numbers"] if n is not None)
            reasons_str = ", ".join(d["rejection_reasons"])
            lines.append(f"| `{d['author']}` | {issues_str or '-'} | `{reasons_str}` |")
    return "\n".join(lines) + "\n"


def build_parser() -> argparse.ArgumentParser:
    parser = argparse.ArgumentParser(
        description="R7-T5 30-day external Canary draft & gate tally tool"
    )
    sub = parser.add_subparsers(dest="command", required=True)

    draft_p = sub.add_parser(
        "draft",
        help="Generate a sanitized Issue Form Markdown draft for canary_feedback.yml",
    )
    draft_p.add_argument("--bin", default=None, help="Path to agent-body binary")
    draft_p.add_argument("--version", default=None, help="Override Agent Body version/commit")
    draft_p.add_argument("--platform", choices=PLATFORM_CHOICES, default=None)
    draft_p.add_argument("--client", choices=CLIENT_CHOICES, default="claude-code")
    draft_p.add_argument(
        "--profile",
        choices=("core", "dev", "ops", "full", "core (default 10 tools)"),
        default="core",
    )
    draft_p.add_argument("--days", type=int, default=5, help="Consecutive/active trial days")
    draft_p.add_argument("--workflow", default=None, help="Short usage summary (redacted)")
    draft_p.add_argument("--friction", default=None, help="Observed friction/bugs summary")
    draft_p.add_argument(
        "--eval-report",
        dest="eval_reports",
        action="append",
        default=[],
        help="Path to real_task_eval.py report JSON (repeatable for dual-metric)",
    )
    draft_p.add_argument(
        "--eval-report-alt",
        dest="eval_reports_alt",
        action="append",
        default=[],
        help="Second real_task_eval.py report JSON (e.g., cache_inclusive alongside uncached)",
    )
    draft_p.add_argument(
        "--skip-preflight",
        action="store_true",
        help="Skip invoking `agent-body preflight`",
    )
    draft_p.add_argument(
        "--confirm-sanitized",
        action="store_true",
        help="Pre-check the Sanitization Checklist box after reviewing output",
    )
    draft_p.add_argument("--out", default=None, help="Write Markdown draft to file path")

    tally_p = sub.add_parser(
        "tally",
        help="Tally GitHub canary-feedback issues against CANARY-30D.md exit gates",
    )
    tally_p.add_argument("--input", default=None, help="Local issues JSON path (offline mode)")
    tally_p.add_argument("--repo", default="digoal/agent-body", help="GitHub owner/repo")
    tally_p.add_argument("--label", default="canary-feedback", help="Issue label filter")
    tally_p.add_argument("--state", choices=("open", "closed", "all"), default="all")
    tally_p.add_argument(
        "--exclude-authors",
        default="digoal",
        help="Comma-separated maintainer GitHub logins excluded from external tally",
    )
    tally_p.add_argument("--min-days", type=int, default=5)
    tally_p.add_argument("--min-testers", type=int, default=3)
    tally_p.add_argument("--window-end", default=None, help="30-day deadline YYYY-MM-DD")
    tally_p.add_argument("--as-of", default=None, help="Evaluation date YYYY-MM-DD (default today)")
    tally_p.add_argument("--format", choices=("markdown", "json"), default="markdown")
    tally_p.add_argument("--strict", action="store_true", help="Exit 2 unless verdict is GO")
    return parser


def main(argv: list[str] | None = None) -> int:
    parser = build_parser()
    args = parser.parse_args(argv)

    if args.command == "draft":
        args.eval_reports = list(args.eval_reports) + list(args.eval_reports_alt)
        rendered = build_draft_markdown(args)
        if args.out:
            Path(args.out).write_text(rendered, encoding="utf-8")
        else:
            sys.stdout.write(rendered)
        return 0

    exclude_set = {
        part.strip().lower() for part in args.exclude_authors.split(",") if part.strip()
    }
    window_end = dt.date.fromisoformat(args.window_end) if args.window_end else None
    as_of = (
        dt.date.fromisoformat(args.as_of)
        if args.as_of
        else dt.datetime.now(dt.timezone.utc).date()
    )
    issues = load_issues(
        input_path=args.input,
        repo=args.repo,
        label=args.label,
        state=args.state,
    )
    report = tally_issues(
        issues,
        exclude_authors=exclude_set,
        min_days=args.min_days,
        min_testers=args.min_testers,
        window_end=window_end,
        as_of=as_of,
    )
    if args.format == "json":
        sys.stdout.write(json.dumps(report, ensure_ascii=False, indent=2) + "\n")
    else:
        sys.stdout.write(render_tally_markdown(report))

    if args.strict and report["verdict"] != "GO":
        return 2
    return 0


if __name__ == "__main__":
    raise SystemExit(main())
