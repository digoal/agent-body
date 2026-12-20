#!/usr/bin/env python3
"""Record and evaluate Agent Body real-task runs without inventing model results."""

from __future__ import annotations

import argparse
import json
import math
import re
import statistics
import sys
import time
import uuid
from collections import defaultdict
from pathlib import Path

ROOT = Path(__file__).resolve().parent.parent
DEFAULT_TASKS = ROOT / "tests/real_tasks/tasks.json"
DEFAULT_RUNS = Path.home() / ".agent-body" / "eval" / "real_tasks"
VALID_ARMS = ("control", "treatment")
VALID_TRACKS = ("default", "cold_start", "long_horizon", "cross_session")
VALID_TOKEN_METRICS = ("uncached", "cache_inclusive")
OPTIONAL_TELEMETRY_FIELDS = (
    "cache_read_tokens",
    "cache_creation_tokens",
    "input_tokens",
    "output_tokens",
    "turns",
    "turn1_input_tokens",
)


def safe_component(value: str) -> str:
    return re.sub(r"[^A-Za-z0-9._-]+", "_", value).strip("._") or "unknown"


def load_tasks(path: Path) -> list[dict]:
    tasks = json.loads(path.read_text(encoding="utf-8"))
    if not isinstance(tasks, list) or not tasks:
        raise ValueError("task manifest must be a non-empty list")
    ids = [task["id"] for task in tasks]
    if len(ids) != len(set(ids)):
        raise ValueError("task ids must be unique")
    return tasks


def load_runs(runs_dir: Path) -> list[dict]:
    runs: list[dict] = []
    for path in sorted(runs_dir.glob("*.json")):
        try:
            record = json.loads(path.read_text(encoding="utf-8"))
        except Exception as exc:
            raise ValueError(f"invalid run record {path}: {exc}") from exc
        if not isinstance(record, dict):
            raise ValueError(f"run record must be an object: {path}")
        # Skip generated summary reports if a user passed --json-out inside --runs-dir.
        if "arms" in record and "claim_scope" in record and "arm" not in record:
            continue
        runs.append(record)
    return runs


def percentile(values: list[float], pct: float) -> float | None:
    if not values:
        return None
    ordered = sorted(values)
    index = min(len(ordered) - 1, max(0, round((len(ordered) - 1) * pct)))
    return ordered[index]


def record_run(args: argparse.Namespace) -> int:
    tasks = load_tasks(Path(args.task_manifest))
    valid_ids = {task["id"] for task in tasks}
    if args.task_id not in valid_ids:
        raise ValueError(f"unknown task id: {args.task_id}")
    if args.arm not in VALID_ARMS:
        raise ValueError(f"arm must be one of {VALID_ARMS}")
    if args.repeat < 1:
        raise ValueError("repeat must be >= 1")
    for name in ("tokens", "disk_bytes", "corrections", "rework", "rollback", "latency_ms"):
        if getattr(args, name) < 0:
            raise ValueError(f"{name} must be >= 0")
    for name in OPTIONAL_TELEMETRY_FIELDS:
        val = getattr(args, name, None)
        if val is not None and val < 0:
            raise ValueError(f"{name} must be >= 0")

    runs_dir = Path(args.runs_dir)
    runs_dir.mkdir(parents=True, exist_ok=True)
    record: dict = {
        "run_id": uuid.uuid4().hex,
        "recorded_at": time.strftime("%Y-%m-%dT%H:%M:%SZ", time.gmtime()),
        "arm": args.arm,
        "task_id": args.task_id,
        "model": args.model,
        "client": args.client,
        "repeat": args.repeat,
        "success": args.success,
        "tokens": args.tokens,
        "disk_bytes": args.disk_bytes,
        "corrections": args.corrections,
        "rework": args.rework,
        "rollback": args.rollback,
        "latency_ms": args.latency_ms,
    }
    for name in OPTIONAL_TELEMETRY_FIELDS:
        val = getattr(args, name, None)
        if val is not None:
            record[name] = val
    record["notes"] = args.notes
    filename = "-".join(
        [
            safe_component(args.arm),
            safe_component(args.task_id),
            safe_component(args.model),
            safe_component(args.client),
            f"r{args.repeat}",
            record["run_id"][:8],
        ]
    )
    path = runs_dir / f"{filename}.json"
    path.write_text(json.dumps(record, ensure_ascii=False, indent=2) + "\n", encoding="utf-8")
    print(f"OK: recorded {path}")
    return 0


def validate_run(run: dict, task_ids: set[str]) -> str:
    required = {"task_id", "model", "client", "repeat", "success", "tokens", "disk_bytes", "latency_ms"}
    missing = required - run.keys()
    if missing:
        raise ValueError(f"run {run.get('run_id', '<unknown>')} missing fields: {sorted(missing)}")
    arm = run.get("arm", "treatment")
    if arm not in VALID_ARMS:
        raise ValueError(f"run {run.get('run_id', '<unknown>')} invalid arm: {arm}")
    if run["task_id"] not in task_ids:
        raise ValueError(f"unknown task id in run: {run['task_id']}")
    if not isinstance(run["success"], bool):
        raise ValueError(f"run {run.get('run_id', '<unknown>')} success must be boolean")
    repeat = run["repeat"]
    if isinstance(repeat, bool) or not isinstance(repeat, int) or repeat < 1:
        raise ValueError(f"run {run.get('run_id', '<unknown>')} repeat must be a positive integer")
    for field in ("tokens", "disk_bytes", "corrections", "rework", "rollback", "latency_ms"):
        value = run.get(field, 0)
        if (
            isinstance(value, bool)
            or not isinstance(value, (int, float))
            or value < 0
            or (isinstance(value, float) and not math.isfinite(value))
        ):
            raise ValueError(
                f"run {run.get('run_id', '<unknown>')} {field} must be a finite non-negative number"
            )
    for field in OPTIONAL_TELEMETRY_FIELDS:
        if field in run and run[field] is not None:
            value = run[field]
            if (
                isinstance(value, bool)
                or not isinstance(value, (int, float))
                or value < 0
                or (isinstance(value, float) and not math.isfinite(value))
            ):
                raise ValueError(
                    f"run {run.get('run_id', '<unknown>')} {field} must be a finite non-negative number"
                )
    return arm


def evaluate_arm(
    arm_runs: list[dict],
    task_ids: set[str],
    required_models: int,
    required_clients: int,
    required_repeat: int,
) -> dict:
    models = {run["model"] for run in arm_runs}
    clients = {run["client"] for run in arm_runs}
    by_task: dict[str, list[dict]] = defaultdict(list)
    by_task_pair: dict[str, dict[tuple[str, str], list[dict]]] = defaultdict(lambda: defaultdict(list))
    for run in arm_runs:
        by_task[run["task_id"]].append(run)
        by_task_pair[run["task_id"]][(run["model"], run["client"])].append(run)

    coverage_errors: list[str] = []
    if not arm_runs:
        coverage_errors.append("no run records present for arm")
    for task_id in sorted(task_ids):
        task_runs = by_task[task_id]
        pairs = by_task_pair[task_id]
        task_models = {model for model, _ in pairs}
        task_clients = {client for _, client in pairs}
        if len(task_models) < required_models:
            coverage_errors.append(f"{task_id}: models {len(task_models)} < required {required_models}")
        if len(task_clients) < required_clients:
            coverage_errors.append(f"{task_id}: clients {len(task_clients)} < required {required_clients}")
        for (model, client), pair_runs in sorted(pairs.items()):
            repeats = [run["repeat"] for run in pair_runs]
            if len(repeats) != len(set(repeats)):
                coverage_errors.append(f"{task_id}: {model}/{client}: duplicate repeat indices")
            if len(pair_runs) < required_repeat:
                coverage_errors.append(
                    f"{task_id}: {model}/{client}: {len(pair_runs)} runs < required {required_repeat}"
                )
        if len(task_runs) < required_repeat * required_models * required_clients:
            coverage_errors.append(
                f"{task_id}: {len(task_runs)} runs < required {required_repeat * required_models * required_clients}"
            )
    if len(models) < required_models:
        coverage_errors.append(f"models: {len(models)} < required {required_models}")
    if len(clients) < required_clients:
        coverage_errors.append(f"clients: {len(clients)} < required {required_clients}")

    expected_runs = len(task_ids) * required_models * required_clients * required_repeat
    tokens = [float(run["tokens"]) for run in arm_runs]
    latency = [float(run["latency_ms"]) for run in arm_runs]
    disk_values = [float(run["disk_bytes"]) for run in arm_runs]

    cache_read_vals = [float(run["cache_read_tokens"]) for run in arm_runs if run.get("cache_read_tokens") is not None]
    cache_coverage_ok = bool(arm_runs) and len(cache_read_vals) == len(arm_runs)
    cache_inclusive_vals = (
        [float(run["tokens"]) + float(run["cache_read_tokens"]) for run in arm_runs]
        if cache_coverage_ok
        else []
    )
    turns_vals = [float(run["turns"]) for run in arm_runs if run.get("turns") is not None]
    turns_coverage_ok = bool(arm_runs) and len(turns_vals) == len(arm_runs)

    per_task = {}
    for task_id in sorted(task_ids):
        task_runs = by_task[task_id]
        task_cache_ok = bool(task_runs) and all(run.get("cache_read_tokens") is not None for run in task_runs)
        task_turns_ok = bool(task_runs) and all(run.get("turns") is not None for run in task_runs)
        per_task[task_id] = {
            "runs": len(task_runs),
            "success_rate": sum(bool(run["success"]) for run in task_runs) / len(task_runs) if task_runs else 0.0,
            "tokens_median": statistics.median([float(run["tokens"]) for run in task_runs]) if task_runs else None,
            "cache_inclusive_tokens_median": (
                statistics.median([float(run["tokens"]) + float(run["cache_read_tokens"]) for run in task_runs])
                if task_cache_ok
                else None
            ),
            "turns_median": (
                statistics.median([float(run["turns"]) for run in task_runs])
                if task_turns_ok
                else None
            ),
        }

    return {
        "run_count": len(arm_runs),
        "expected_runs": expected_runs,
        "models": sorted(models),
        "clients": sorted(clients),
        "coverage_ok": not coverage_errors,
        "coverage_errors": coverage_errors,
        "success_rate": (sum(bool(run["success"]) for run in arm_runs) / len(arm_runs)) if arm_runs else 0.0,
        "tokens_median": statistics.median(tokens) if tokens else None,
        "tokens_mean": statistics.mean(tokens) if tokens else None,
        "tokens_p95": percentile(tokens, 0.95),
        "tokens_total": sum(tokens),
        "cache_coverage_ok": cache_coverage_ok,
        "cache_recorded_runs": len(cache_read_vals),
        "cache_read_tokens_median": statistics.median(cache_read_vals) if cache_coverage_ok else None,
        "cache_read_tokens_total": sum(cache_read_vals) if cache_coverage_ok else None,
        "cache_inclusive_tokens_median": statistics.median(cache_inclusive_vals) if cache_coverage_ok else None,
        "cache_inclusive_tokens_mean": statistics.mean(cache_inclusive_vals) if cache_coverage_ok else None,
        "cache_inclusive_tokens_p95": percentile(cache_inclusive_vals, 0.95) if cache_coverage_ok else None,
        "cache_inclusive_tokens_total": sum(cache_inclusive_vals) if cache_coverage_ok else None,
        "turns_coverage_ok": turns_coverage_ok,
        "turns_median": statistics.median(turns_vals) if turns_coverage_ok else None,
        "turns_total": sum(turns_vals) if turns_coverage_ok else None,
        "disk_bytes_total": sum(disk_values),
        "disk_bytes_median": statistics.median(disk_values) if disk_values else None,
        "latency_ms_median": statistics.median(latency) if latency else None,
        "latency_ms_p50": percentile(latency, 0.50),
        "latency_ms_p95": percentile(latency, 0.95),
        "corrections": sum(int(run.get("corrections", 0)) for run in arm_runs),
        "rework": sum(int(run.get("rework", 0)) for run in arm_runs),
        "rollback": sum(int(run.get("rollback", 0)) for run in arm_runs),
        "per_task": per_task,
    }


def validate_report_args(args: argparse.Namespace) -> None:
    if args.repeat < 1 or args.models < 1 or args.clients < 1:
        raise ValueError("repeat, models, and clients must be >= 1")
    if not 0.0 <= args.non_inferiority_margin <= 1.0:
        raise ValueError("non_inferiority_margin must be between 0 and 1")
    if not 0.0 <= args.max_overhead_pct <= 1.0:
        raise ValueError("max_overhead_pct must be between 0 and 1")
    if args.token_reduction_target is not None and not 0.0 <= args.token_reduction_target <= 1.0:
        raise ValueError("token_reduction_target must be between 0 and 1")
    if args.baseline_success_rate is not None and not 0.0 <= args.baseline_success_rate <= 1.0:
        raise ValueError("baseline_success_rate must be between 0 and 1")
    if args.baseline_tokens_median is not None and args.baseline_tokens_median <= 0:
        raise ValueError("baseline_tokens_median must be > 0")
    token_metric = getattr(args, "token_metric", "uncached")
    if token_metric not in VALID_TOKEN_METRICS:
        raise ValueError(f"token_metric must be one of {VALID_TOKEN_METRICS}")
    baseline_ci = getattr(args, "baseline_cache_inclusive_tokens_median", None)
    if baseline_ci is not None and baseline_ci <= 0:
        raise ValueError("baseline_cache_inclusive_tokens_median must be > 0")


def _ratio_reduction(treatment_val: float | None, baseline_val: float | None) -> float | None:
    if treatment_val is None or baseline_val is None or baseline_val <= 0:
        return None
    return 1.0 - treatment_val / baseline_val


DISCLOSURE_ARMS = ("core10", "full43", "defer_loading")


def compare_progressive_disclosure_arms(
    arm_records: dict[str, list[dict]],
    *,
    active_tool_count: int,
    meta_search_forced: bool = False,
) -> dict:
    """Compare core10 vs full43 vs defer_loading (2-tool meta-search) arms.

    Enforces the anti-pattern rule: when active_tool_count < 20, direct core10
    exposure MUST be preferred over forced 2-tool meta-search.
    """
    if active_tool_count < 1:
        raise ValueError("active_tool_count must be >= 1")
    missing = [arm for arm in DISCLOSURE_ARMS if not arm_records.get(arm)]
    if missing:
        raise ValueError(f"missing progressive-disclosure arms: {missing}")

    summaries: dict[str, dict] = {}
    for arm in DISCLOSURE_ARMS:
        rows = arm_records[arm]
        schema_tokens: list[float] = []
        turns: list[float] = []
        passed_count = 0
        for row in rows:
            st = row.get("schema_input_tokens")
            tv = row.get("turns")
            ok = row.get("success")
            if (
                isinstance(st, bool)
                or not isinstance(st, (int, float))
                or not math.isfinite(st)
                or st < 0
            ):
                raise ValueError(f"arm '{arm}' schema_input_tokens must be non-negative finite number")
            if (
                isinstance(tv, bool)
                or not isinstance(tv, (int, float))
                or not math.isfinite(tv)
                or tv < 0
            ):
                raise ValueError(f"arm '{arm}' turns must be non-negative finite number")
            if not isinstance(ok, bool):
                raise ValueError(f"arm '{arm}' success must be boolean")
            schema_tokens.append(float(st))
            turns.append(float(tv))
            if ok:
                passed_count += 1
        summaries[arm] = {
            "runs": len(rows),
            "schema_input_tokens_median": statistics.median(schema_tokens),
            "turns_median": statistics.median(turns),
            "pass_rate": passed_count / len(rows),
        }

    core = summaries["core10"]
    full = summaries["full43"]
    defer = summaries["defer_loading"]

    defer_schema_reduction_vs_full = _ratio_reduction(
        defer["schema_input_tokens_median"], full["schema_input_tokens_median"]
    )
    core_schema_reduction_vs_full = _ratio_reduction(
        core["schema_input_tokens_median"], full["schema_input_tokens_median"]
    )
    defer_turn_overhead_vs_core = defer["turns_median"] - core["turns_median"]
    defer_pass_rate_delta_vs_core = defer["pass_rate"] - core["pass_rate"]
    defer_pass_rate_delta_vs_full = defer["pass_rate"] - full["pass_rate"]
    core_pass_rate_delta_vs_full = core["pass_rate"] - full["pass_rate"]

    anti_pattern_triggered = active_tool_count < 20 and meta_search_forced
    if active_tool_count < 20:
        recommended_mode = "core10"
        recommendation_reason = (
            "active_tool_count < 20: prefer direct core10 exposure over forced 2-tool meta-search"
        )
    elif (
        defer["pass_rate"] >= full["pass_rate"]
        and (defer_schema_reduction_vs_full or 0.0) > 0.0
        and defer_turn_overhead_vs_core <= 2.0
    ):
        recommended_mode = "defer_loading"
        recommendation_reason = (
            "active_tool_count >= 20: defer_loading reduces schema input tokens with non-inferior pass rate"
        )
    else:
        recommended_mode = "core10" if core["pass_rate"] >= full["pass_rate"] else "full43"
        recommendation_reason = (
            "defer_loading did not satisfy non-inferiority, token-saving, and turn-overhead criteria"
        )

    return {
        "active_tool_count": active_tool_count,
        "meta_search_forced": meta_search_forced,
        "anti_pattern_triggered": anti_pattern_triggered,
        "recommended_mode": recommended_mode,
        "recommendation_reason": recommendation_reason,
        "arms": summaries,
        "deltas": {
            "core10_schema_token_reduction_vs_full43": core_schema_reduction_vs_full,
            "defer_loading_schema_token_reduction_vs_full43": defer_schema_reduction_vs_full,
            "defer_loading_schema_token_delta_vs_full43": (
                defer["schema_input_tokens_median"] - full["schema_input_tokens_median"]
            ),
            "defer_loading_turn_overhead_vs_core10": defer_turn_overhead_vs_core,
            "defer_loading_pass_rate_delta_vs_core10": defer_pass_rate_delta_vs_core,
            "defer_loading_pass_rate_delta_vs_full43": defer_pass_rate_delta_vs_full,
            "core10_pass_rate_delta_vs_full43": core_pass_rate_delta_vs_full,
        },
    }


def report(args: argparse.Namespace) -> int:
    validate_report_args(args)
    tasks = load_tasks(Path(args.task_manifest))
    task_ids = {task["id"] for task in tasks}
    runs = load_runs(Path(args.runs_dir))
    if not runs:
        raise ValueError(f"no run records found in {args.runs_dir}")

    seen_run_ids: set[str] = set()
    control_runs: list[dict] = []
    treatment_runs: list[dict] = []
    for run in runs:
        arm = validate_run(run, task_ids)
        run_id = run.get("run_id")
        if run_id is not None:
            if run_id in seen_run_ids:
                raise ValueError(f"duplicate run_id: {run_id}")
            seen_run_ids.add(run_id)
        if arm == "control":
            control_runs.append(run)
        else:
            treatment_runs.append(run)

    if args.max_overhead_pct < 0:
        raise ValueError("--max-overhead-pct must be >= 0")

    track = getattr(args, "track", "default")
    token_metric = getattr(args, "token_metric", "uncached")
    if args.token_reduction_target is not None:
        effective_target = args.token_reduction_target
    elif track == "cold_start":
        effective_target = -args.max_overhead_pct
    else:
        effective_target = 0.30

    paired_mode = bool(args.paired or control_runs)
    if args.tasks < len(task_ids):
        recorded_task_ids = sorted({run["task_id"] for run in runs})
        if len(recorded_task_ids) > args.tasks:
            raise ValueError(
                f"recorded task count ({len(recorded_task_ids)}) exceeds --tasks ({args.tasks})"
            )
        missing_slots = args.tasks - len(recorded_task_ids)
        fill_ids = [tid for tid in sorted(task_ids) if tid not in recorded_task_ids][:missing_slots]
        eval_task_ids = set(recorded_task_ids + fill_ids)
    else:
        eval_task_ids = task_ids
    treatment_eval = evaluate_arm(treatment_runs, eval_task_ids, args.models, args.clients, args.repeat)

    if not paired_mode:
        coverage_errors = list(treatment_eval["coverage_errors"])
        if token_metric == "cache_inclusive" and treatment_runs and not treatment_eval["cache_coverage_ok"]:
            coverage_errors.append(
                "cache_read_tokens missing on one or more runs (required for --token-metric cache_inclusive)"
            )
        success_rate = treatment_eval["success_rate"]
        tokens_median = treatment_eval["tokens_median"]
        cache_coverage_ok = treatment_eval["cache_coverage_ok"]
        out: dict = {
            "track": track,
            "token_metric": token_metric,
            "task_count": len(eval_task_ids),
            "run_count": treatment_eval["run_count"],
            "expected_runs": treatment_eval["expected_runs"],
            "paired_mode": False,
            "models": treatment_eval["models"],
            "clients": treatment_eval["clients"],
            "coverage_ok": not coverage_errors,
            "coverage_errors": coverage_errors,
            "success_rate": success_rate,
            "tokens_median": tokens_median,
            "tokens_mean": treatment_eval["tokens_mean"],
            "tokens_total": treatment_eval["tokens_total"],
            "cache_coverage_ok": cache_coverage_ok,
            "cache_inclusive_tokens_median": treatment_eval["cache_inclusive_tokens_median"],
            "cache_inclusive_tokens_total": treatment_eval["cache_inclusive_tokens_total"],
            "turns_median": treatment_eval["turns_median"],
            "turns_total": treatment_eval["turns_total"],
            "disk_bytes_total": treatment_eval["disk_bytes_total"],
            "disk_bytes_median": treatment_eval["disk_bytes_median"],
            "latency_ms_median": treatment_eval["latency_ms_median"],
            "latency_ms_p50": treatment_eval["latency_ms_p50"],
            "latency_ms_p95": treatment_eval["latency_ms_p95"],
            "corrections": treatment_eval["corrections"],
            "rework": treatment_eval["rework"],
            "rollback": treatment_eval["rollback"],
            "per_task": treatment_eval["per_task"],
            "claim_scope": "canary baseline only; no causal claim without a registered control",
        }
        baseline_sr = args.baseline_success_rate
        baseline_tok = args.baseline_tokens_median
        baseline_ci_tok = getattr(args, "baseline_cache_inclusive_tokens_median", None)
    else:
        control_eval = evaluate_arm(control_runs, eval_task_ids, args.models, args.clients, args.repeat)
        coverage_errors = [f"[control] {msg}" for msg in control_eval["coverage_errors"]] + [
            f"[treatment] {msg}" for msg in treatment_eval["coverage_errors"]
        ]
        if token_metric == "cache_inclusive":
            if control_runs and not control_eval["cache_coverage_ok"]:
                coverage_errors.append(
                    "[control] cache_read_tokens missing on one or more runs (required for --token-metric cache_inclusive)"
                )
            if treatment_runs and not treatment_eval["cache_coverage_ok"]:
                coverage_errors.append(
                    "[treatment] cache_read_tokens missing on one or more runs (required for --token-metric cache_inclusive)"
                )
        success_rate = treatment_eval["success_rate"]
        tokens_median = treatment_eval["tokens_median"]
        cache_coverage_ok = control_eval["cache_coverage_ok"] and treatment_eval["cache_coverage_ok"]
        baseline_sr = (
            args.baseline_success_rate
            if args.baseline_success_rate is not None
            else (control_eval["success_rate"] if control_runs else None)
        )
        baseline_tok = (
            args.baseline_tokens_median
            if args.baseline_tokens_median is not None
            else control_eval["tokens_median"]
        )
        baseline_ci_tok = (
            args.baseline_cache_inclusive_tokens_median
            if getattr(args, "baseline_cache_inclusive_tokens_median", None) is not None
            else control_eval["cache_inclusive_tokens_median"]
        )
        out = {
            "track": track,
            "token_metric": token_metric,
            "task_count": len(eval_task_ids),
            "run_count": len(runs),
            "expected_runs": treatment_eval["expected_runs"] * 2,
            "paired_mode": True,
            "models": sorted({run["model"] for run in runs}),
            "clients": sorted({run["client"] for run in runs}),
            "coverage_ok": not coverage_errors,
            "coverage_errors": coverage_errors,
            "success_rate": success_rate,
            "tokens_median": tokens_median,
            "tokens_mean": treatment_eval["tokens_mean"],
            "tokens_total": treatment_eval["tokens_total"],
            "cache_coverage_ok": cache_coverage_ok,
            "cache_inclusive_tokens_median": treatment_eval["cache_inclusive_tokens_median"],
            "cache_inclusive_tokens_total": treatment_eval["cache_inclusive_tokens_total"],
            "turns_median": treatment_eval["turns_median"],
            "turns_total": treatment_eval["turns_total"],
            "disk_bytes_total": treatment_eval["disk_bytes_total"],
            "disk_bytes_median": treatment_eval["disk_bytes_median"],
            "latency_ms_median": treatment_eval["latency_ms_median"],
            "latency_ms_p50": treatment_eval["latency_ms_p50"],
            "latency_ms_p95": treatment_eval["latency_ms_p95"],
            "corrections": treatment_eval["corrections"],
            "rework": treatment_eval["rework"],
            "rollback": treatment_eval["rollback"],
            "per_task": treatment_eval["per_task"],
            "arms": {"control": control_eval, "treatment": treatment_eval},
        }

    if track == "cold_start":
        out["max_overhead_pct"] = args.max_overhead_pct

    if baseline_sr is not None and treatment_runs:
        out["baseline_success_rate"] = baseline_sr
        out["success_rate_non_inferior"] = success_rate >= baseline_sr - args.non_inferiority_margin
    else:
        out["success_rate_non_inferior"] = None

    uncached_reduction = _ratio_reduction(tokens_median, baseline_tok)
    if uncached_reduction is not None:
        out["baseline_tokens_median"] = baseline_tok
        out["uncached_token_reduction_actual"] = uncached_reduction
        out["uncached_token_target_met"] = (uncached_reduction + 1e-12) >= effective_target

    cache_inclusive_reduction = _ratio_reduction(
        treatment_eval["cache_inclusive_tokens_median"], baseline_ci_tok
    )
    if cache_inclusive_reduction is not None:
        out["baseline_cache_inclusive_tokens_median"] = baseline_ci_tok
        out["cache_inclusive_token_reduction_actual"] = cache_inclusive_reduction

    active_reduction = uncached_reduction if token_metric == "uncached" else cache_inclusive_reduction
    if active_reduction is not None:
        out["token_reduction_actual"] = active_reduction
        out["token_reduction_target"] = effective_target
        out["token_target_met"] = (active_reduction + 1e-12) >= effective_target
        if track == "cold_start":
            out["token_overhead_actual"] = -active_reduction
            out["overhead_guard_met"] = out["token_target_met"]
    else:
        out["token_target_met"] = None

    if paired_mode:
        disk_delta = (
            treatment_eval["disk_bytes_median"] - out["arms"]["control"]["disk_bytes_median"]
            if (
                treatment_eval["disk_bytes_median"] is not None
                and out["arms"]["control"]["disk_bytes_median"] is not None
            )
            else None
        )
        turns_reduction = _ratio_reduction(
            treatment_eval["turns_median"], out["arms"]["control"]["turns_median"]
        )
        latency_reduction = _ratio_reduction(
            treatment_eval["latency_ms_median"], out["arms"]["control"]["latency_ms_median"]
        )
        out["treatment_vs_control"] = {
            "success_rate_delta": (
                round(success_rate - baseline_sr, 6)
                if baseline_sr is not None and treatment_runs
                else None
            ),
            "token_metric": token_metric,
            "token_reduction_actual": out.get("token_reduction_actual"),
            "uncached_token_reduction_actual": uncached_reduction,
            "cache_inclusive_token_reduction_actual": cache_inclusive_reduction,
            "turns_reduction_actual": turns_reduction,
            "latency_reduction_actual": latency_reduction,
            "disk_bytes_median_delta": disk_delta,
        }
        if coverage_errors:
            out["claim_scope"] = "incomplete paired experiment (blocked); both control and treatment arms required"
        elif out["success_rate_non_inferior"] is False or out["token_target_met"] is False:
            out["claim_scope"] = "paired canary failed gate (blocked)"
        elif token_metric == "cache_inclusive":
            if track == "cold_start":
                out["claim_scope"] = (
                    "paired cold-start cache-inclusive non-inferiority & overhead guard "
                    "(NOT a >=30% reduction claim; uncached reported separately)"
                )
            elif track == "long_horizon":
                out["claim_scope"] = (
                    "paired long-horizon/high-noise cache-inclusive total-context reduction benchmark "
                    "(uncached reported separately)"
                )
            elif track == "cross_session":
                out["claim_scope"] = (
                    "paired cross-session cache-inclusive total-context reduction benchmark "
                    "(uncached reported separately)"
                )
            else:
                out["claim_scope"] = (
                    "paired control vs treatment cache-inclusive total-context canary "
                    "(uncached reported separately)"
                )
        elif track == "cold_start":
            out["claim_scope"] = "paired cold-start non-inferiority & overhead guard (NOT a >=30% reduction claim)"
        elif track == "long_horizon":
            out["claim_scope"] = "paired long-horizon/high-noise reduction benchmark"
        elif track == "cross_session":
            out["claim_scope"] = "paired cross-session continuity & warm-memory reduction benchmark"
        else:
            out["claim_scope"] = "paired control vs treatment canary"

    out["passed"] = (
        not coverage_errors
        and out["success_rate_non_inferior"] is not False
        and out["token_target_met"] is not False
        and (not paired_mode or (bool(control_runs) and bool(treatment_runs)))
    )

    rendered = json.dumps(out, ensure_ascii=False, indent=2)
    if args.json_out:
        Path(args.json_out).write_text(rendered + "\n", encoding="utf-8")
    print(rendered)

    if coverage_errors:
        print("ERROR: incomplete real-task coverage", file=sys.stderr)
        return 2
    if not getattr(args, "no_gate", False):
        if out["success_rate_non_inferior"] is False:
            print("ERROR: task success rate is below the registered non-inferiority margin", file=sys.stderr)
            return 1
        if out["token_target_met"] is False:
            if track == "cold_start":
                print("ERROR: median token overhead exceeds the registered cold-start overhead guard", file=sys.stderr)
            else:
                print("ERROR: median token usage is below the registered reduction target", file=sys.stderr)
            return 1
    elif out["success_rate_non_inferior"] is False or out["token_target_met"] is False:
        print("WARN: gate threshold not met (ignored due to --no-gate; see JSON 'passed: false')", file=sys.stderr)
    return 0


def build_parser() -> argparse.ArgumentParser:
    parser = argparse.ArgumentParser(description=__doc__)
    subparsers = parser.add_subparsers(dest="command")

    record = subparsers.add_parser("record", help="record one externally observed task run")
    record.add_argument("--runs-dir", default=str(DEFAULT_RUNS))
    record.add_argument("--task-manifest", default=str(DEFAULT_TASKS))
    record.add_argument("--arm", choices=VALID_ARMS, default="treatment")
    record.add_argument("--task-id", required=True)
    record.add_argument("--model", required=True)
    record.add_argument("--client", required=True)
    record.add_argument("--repeat", type=int, default=1)
    record.add_argument("--success", action=argparse.BooleanOptionalAction, required=True)
    record.add_argument("--tokens", type=int, default=0)
    record.add_argument(
        "--cache-read-tokens",
        type=int,
        default=None,
        help="prompt-cache read tokens, separate from --tokens; cache_inclusive = tokens + cache_read_tokens",
    )
    record.add_argument(
        "--cache-creation-tokens",
        type=int,
        default=None,
        help="optional prompt-cache creation tokens",
    )
    record.add_argument("--input-tokens", type=int, default=None, help="optional uncached input tokens")
    record.add_argument("--output-tokens", type=int, default=None, help="optional output tokens")
    record.add_argument("--turns", type=int, default=None, help="optional LLM reasoning turns")
    record.add_argument(
        "--turn1-input-tokens",
        type=int,
        default=None,
        help="optional Turn-1 uncached input tokens",
    )
    record.add_argument("--disk-bytes", type=int, default=0)
    record.add_argument("--corrections", type=int, default=0)
    record.add_argument("--rework", type=int, default=0)
    record.add_argument("--rollback", type=int, default=0)
    record.add_argument("--latency-ms", type=int, default=0)
    record.add_argument("--notes", default="")

    report_parser = subparsers.add_parser("report", help="validate coverage and summarize full cost")
    report_parser.add_argument("--runs-dir", default=str(DEFAULT_RUNS))
    report_parser.add_argument("--task-manifest", default=str(DEFAULT_TASKS))
    report_parser.add_argument("--tasks", type=int, default=20)
    report_parser.add_argument("--models", type=int, default=2)
    report_parser.add_argument("--clients", type=int, default=2)
    report_parser.add_argument("--repeat", type=int, default=3)
    report_parser.add_argument(
        "--paired",
        action="store_true",
        help="require complete coverage for both control and treatment arms",
    )
    report_parser.add_argument(
        "--track",
        choices=VALID_TRACKS,
        default="default",
        help="evaluation track: default/long_horizon/cross_session require >=30%% reduction; cold_start guards non-inferiority & overhead",
    )
    report_parser.add_argument(
        "--token-metric",
        choices=VALID_TOKEN_METRICS,
        default="uncached",
        help="token gate metric: uncached (default, backwards compatible) or cache_inclusive (requires cache_read_tokens on every run)",
    )
    report_parser.add_argument(
        "--max-overhead-pct",
        type=float,
        default=0.05,
        help="maximum allowed median token overhead ratio under --track cold_start (default 0.05)",
    )
    report_parser.add_argument("--baseline-success-rate", type=float)
    report_parser.add_argument("--non-inferiority-margin", type=float, default=0.05)
    report_parser.add_argument("--baseline-tokens-median", type=float)
    report_parser.add_argument("--baseline-cache-inclusive-tokens-median", type=float)
    report_parser.add_argument(
        "--token-reduction-target",
        type=float,
        default=None,
        help="target token reduction ratio (defaults to 0.30 for default/long_horizon, -max_overhead_pct for cold_start)",
    )
    report_parser.add_argument("--json-out")
    report_parser.add_argument(
        "--no-gate",
        action="store_true",
        help="still compute 'passed' in JSON, but exit 0 even if success/token gate thresholds are not met",
    )

    disclosure_parser = subparsers.add_parser(
        "compare-disclosure",
        help="compare core10 vs full43 vs defer_loading progressive-disclosure arms from a JSON file",
    )
    disclosure_parser.add_argument("--input", required=True, help="JSON file with keys core10, full43, defer_loading")
    disclosure_parser.add_argument("--active-tool-count", type=int, required=True)
    disclosure_parser.add_argument("--meta-search-forced", action="store_true")
    return parser


def main() -> int:
    parser = build_parser()
    args = parser.parse_args()
    if args.command is None:
        args = parser.parse_args(["report", *sys.argv[1:]])
    try:
        if args.command == "record":
            return record_run(args)
        if args.command == "compare-disclosure":
            payload = json.loads(Path(args.input).read_text(encoding="utf-8"))
            if not isinstance(payload, dict):
                raise ValueError("disclosure comparison input must be a JSON object")
            result = compare_progressive_disclosure_arms(
                payload,
                active_tool_count=args.active_tool_count,
                meta_search_forced=args.meta_search_forced,
            )
            print(json.dumps(result, ensure_ascii=False, indent=2))
            return 1 if result["anti_pattern_triggered"] else 0
        if args.command == "report":
            task_total = len(load_tasks(Path(args.task_manifest)))
            if args.tasks < 1 or args.tasks > task_total:
                raise ValueError(
                    f"--tasks must be between 1 and manifest size {task_total} (got {args.tasks})"
                )
            return report(args)
        parser.error("unknown command")
    except (ValueError, OSError, json.JSONDecodeError) as exc:
        print(f"ERROR: {exc}", file=sys.stderr)
        return 2
    return 0


if __name__ == "__main__":
    raise SystemExit(main())
