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
DEFAULT_RUNS = Path.home() / "new/tmp/agent-body-real-task-eval"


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
    if args.repeat < 1:
        raise ValueError("repeat must be >= 1")
    for name in ("tokens", "disk_bytes", "corrections", "rework", "rollback", "latency_ms"):
        if getattr(args, name) < 0:
            raise ValueError(f"{name} must be >= 0")

    runs_dir = Path(args.runs_dir)
    runs_dir.mkdir(parents=True, exist_ok=True)
    record = {
        "run_id": uuid.uuid4().hex,
        "recorded_at": time.strftime("%Y-%m-%dT%H:%M:%SZ", time.gmtime()),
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
        "notes": args.notes,
    }
    filename = "-".join(
        [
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


def validate_run(run: dict, task_ids: set[str]) -> None:
    required = {"task_id", "model", "client", "repeat", "success", "tokens", "disk_bytes", "latency_ms"}
    missing = required - run.keys()
    if missing:
        raise ValueError(f"run {run.get('run_id', '<unknown>')} missing fields: {sorted(missing)}")
    if run["task_id"] not in task_ids:
        raise ValueError(f"unknown task id in run: {run['task_id']}")
    if not isinstance(run["success"], bool):
        raise ValueError(f"run {run.get('run_id', '<unknown>')} success must be boolean")
    repeat = run["repeat"]
    if isinstance(repeat, bool) or not isinstance(repeat, int) or repeat < 1:
        raise ValueError(f"run {run.get('run_id', '<unknown>')} repeat must be a positive integer")
    for field in ("tokens", "disk_bytes", "corrections", "rework", "rollback", "latency_ms"):
        value = run.get(field, 0)
        if isinstance(value, bool) or not isinstance(value, (int, float)) or value < 0 or (isinstance(value, float) and not math.isfinite(value)):
            raise ValueError(f"run {run.get('run_id', '<unknown>')} {field} must be a finite non-negative number")


def report(args: argparse.Namespace) -> int:
    if args.repeat < 1 or args.models < 1 or args.clients < 1:
        raise ValueError("repeat, models, and clients must be >= 1")
    if not 0.0 <= args.non_inferiority_margin <= 1.0:
        raise ValueError("non_inferiority_margin must be between 0 and 1")
    tasks = load_tasks(Path(args.task_manifest))
    task_ids = {task["id"] for task in tasks}
    runs = load_runs(Path(args.runs_dir))
    if not runs:
        raise ValueError(f"no run records found in {args.runs_dir}")

    seen_run_ids: set[str] = set()
    for run in runs:
        validate_run(run, task_ids)
        run_id = run.get("run_id")
        if run_id is not None:
            if run_id in seen_run_ids:
                raise ValueError(f"duplicate run_id: {run_id}")
            seen_run_ids.add(run_id)

    models = {run["model"] for run in runs}
    clients = {run["client"] for run in runs}
    by_task: dict[str, list[dict]] = defaultdict(list)
    by_task_pair: dict[str, dict[tuple[str, str], list[dict]]] = defaultdict(lambda: defaultdict(list))
    for run in runs:
        by_task[run["task_id"]].append(run)
        by_task_pair[run["task_id"]][(run["model"], run["client"])].append(run)

    coverage_errors: list[str] = []
    for task_id in sorted(task_ids):
        task_runs = by_task[task_id]
        pairs = by_task_pair[task_id]
        task_models = {model for model, _ in pairs}
        task_clients = {client for _, client in pairs}
        if len(task_models) < args.models:
            coverage_errors.append(f"{task_id}: models {len(task_models)} < required {args.models}")
        if len(task_clients) < args.clients:
            coverage_errors.append(f"{task_id}: clients {len(task_clients)} < required {args.clients}")
        for (model, client), pair_runs in sorted(pairs.items()):
            repeats = [run["repeat"] for run in pair_runs]
            if len(repeats) != len(set(repeats)):
                coverage_errors.append(f"{task_id}: {model}/{client}: duplicate repeat indices")
            if len(pair_runs) < args.repeat:
                coverage_errors.append(
                    f"{task_id}: {model}/{client}: {len(pair_runs)} runs < required {args.repeat}"
                )
        if len(task_runs) < args.repeat * args.models * args.clients:
            coverage_errors.append(
                f"{task_id}: {len(task_runs)} runs < required {args.repeat * args.models * args.clients}"
            )
    if len(models) < args.models:
        coverage_errors.append(f"models: {len(models)} < required {args.models}")
    if len(clients) < args.clients:
        coverage_errors.append(f"clients: {len(clients)} < required {args.clients}")

    success_count = sum(bool(run["success"]) for run in runs)
    success_rate = success_count / len(runs)
    tokens = [float(run["tokens"]) for run in runs]
    tokens_median = statistics.median(tokens)
    latency = [float(run["latency_ms"]) for run in runs]
    disk_values = [float(run["disk_bytes"]) for run in runs]
    corrections = sum(int(run.get("corrections", 0)) for run in runs)
    rework = sum(int(run.get("rework", 0)) for run in runs)
    rollback = sum(int(run.get("rollback", 0)) for run in runs)

    per_task = {}
    for task_id in sorted(task_ids):
        task_runs = by_task[task_id]
        per_task[task_id] = {
            "runs": len(task_runs),
            "success_rate": sum(bool(run["success"]) for run in task_runs) / len(task_runs) if task_runs else 0.0,
            "tokens_median": statistics.median([float(run["tokens"]) for run in task_runs]) if task_runs else None,
        }

    report = {
        "task_count": len(tasks),
        "run_count": len(runs),
        "models": sorted(models),
        "clients": sorted(clients),
        "coverage_ok": not coverage_errors,
        "coverage_errors": coverage_errors,
        "success_rate": success_rate,
        "tokens_median": tokens_median,
        "tokens_total": sum(tokens),
        "disk_bytes_total": sum(disk_values),
        "disk_bytes_median": statistics.median(disk_values),
        "latency_ms_p50": percentile(latency, 0.50),
        "latency_ms_p95": percentile(latency, 0.95),
        "corrections": corrections,
        "rework": rework,
        "rollback": rollback,
        "per_task": per_task,
        "claim_scope": "canary baseline only; no causal claim without a registered control",
    }
    if args.baseline_success_rate is not None:
        if not 0.0 <= args.baseline_success_rate <= 1.0:
            raise ValueError("baseline_success_rate must be between 0 and 1")
        report["baseline_success_rate"] = args.baseline_success_rate
        report["success_rate_non_inferior"] = success_rate >= args.baseline_success_rate - args.non_inferiority_margin
    else:
        report["success_rate_non_inferior"] = None

    if args.baseline_tokens_median is not None:
        if args.baseline_tokens_median <= 0:
            raise ValueError("baseline_tokens_median must be > 0")
        if not 0.0 <= args.token_reduction_target <= 1.0:
            raise ValueError("token_reduction_target must be between 0 and 1")
        reduction = 1.0 - tokens_median / args.baseline_tokens_median
        report["baseline_tokens_median"] = args.baseline_tokens_median
        report["token_reduction_actual"] = reduction
        report["token_reduction_target"] = args.token_reduction_target
        report["token_target_met"] = reduction >= args.token_reduction_target
    else:
        report["token_target_met"] = None

    rendered = json.dumps(report, ensure_ascii=False, indent=2)
    if args.json_out:
        Path(args.json_out).write_text(rendered + "\n", encoding="utf-8")
    print(rendered)

    if coverage_errors:
        print("ERROR: incomplete real-task coverage", file=sys.stderr)
        return 2
    if report["success_rate_non_inferior"] is False:
        print("ERROR: task success rate is below the registered non-inferiority margin", file=sys.stderr)
        return 1
    if report["token_target_met"] is False:
        print("ERROR: median token usage is below the registered reduction target", file=sys.stderr)
        return 1
    return 0


def build_parser() -> argparse.ArgumentParser:
    parser = argparse.ArgumentParser(description=__doc__)
    subparsers = parser.add_subparsers(dest="command")

    record = subparsers.add_parser("record", help="record one externally observed task run")
    record.add_argument("--runs-dir", default=str(DEFAULT_RUNS))
    record.add_argument("--task-manifest", default=str(DEFAULT_TASKS))
    record.add_argument("--task-id", required=True)
    record.add_argument("--model", required=True)
    record.add_argument("--client", required=True)
    record.add_argument("--repeat", type=int, default=1)
    record.add_argument("--success", action=argparse.BooleanOptionalAction, required=True)
    record.add_argument("--tokens", type=int, default=0)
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
    report_parser.add_argument("--baseline-success-rate", type=float)
    report_parser.add_argument("--non-inferiority-margin", type=float, default=0.05)
    report_parser.add_argument("--baseline-tokens-median", type=float)
    report_parser.add_argument("--token-reduction-target", type=float, default=0.30)
    report_parser.add_argument("--json-out")
    return parser


def main() -> int:
    parser = build_parser()
    args = parser.parse_args()
    if args.command is None:
        args = parser.parse_args(["report", *sys.argv[1:]])
    try:
        if args.command == "record":
            return record_run(args)
        if args.command == "report":
            task_total = len(load_tasks(Path(args.task_manifest)))
            if args.tasks != task_total:
                raise ValueError(f"--tasks must match manifest ({args.tasks} != {task_total})")
            return report(args)
        parser.error("unknown command")
    except (ValueError, OSError, json.JSONDecodeError) as exc:
        print(f"ERROR: {exc}", file=sys.stderr)
        return 2
    return 0


if __name__ == "__main__":
    raise SystemExit(main())
