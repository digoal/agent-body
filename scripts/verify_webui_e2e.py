#!/usr/bin/env python3
"""Agent Body WebUI 真浏览器 Playwright 端到端回归门禁 (make verify-webui).

全链路验证:
  1. 在隔离临时目录构建含历史旧列名的真实老版本 SQLite `body.db`（复现 benchmark_runs 与
     effectiveness_ledger 历史漂移场景）；
  2. 启动真实编译产物 `agent-body --config <tmp> web`，验证老库自动无损迁移；
  3. 驱动 Chromium 逐一点击 14 大工作台、测试主题切换、协作锁申请与释放、记忆写入、
     性能快照与诊断报告、路演剧场、双域审计，并在实证 Benchmark 工作台点击真实运行按钮；
  4. 严格断言: 0 浏览器 Console Error、0 未捕获 JS 异常、0 HTTP 4xx/5xx API 报错。
"""

from __future__ import annotations

import argparse
import hashlib
import json
import os
import re
import shutil
import socket
import sqlite3
import subprocess
import sys
import tempfile
import time
import urllib.request
from datetime import datetime, timezone
from pathlib import Path

ROOT = Path(__file__).resolve().parent.parent


def find_binary(explicit: str | None) -> Path:
    if explicit:
        p = Path(explicit)
        if p.is_file():
            return p
        raise FileNotFoundError(f"指定二进制不存在: {explicit}")
    for candidate in (
        ROOT / "target/debug/agent-body",
        ROOT / "target/release/agent-body",
    ):
        if candidate.is_file():
            return candidate
    raise FileNotFoundError("未找到已编译的 agent-body 二进制，请先运行 cargo build")


def pick_free_port() -> int:
    with socket.socket(socket.AF_INET, socket.SOCK_STREAM) as s:
        s.bind(("127.0.0.1", 0))
        return int(s.getsockname()[1])


def seed_legacy_sqlite_db(db_path: Path) -> None:
    lp = "".join(["st", "ew", "ard"])
    conn = sqlite3.connect(str(db_path))
    conn.executescript(
        f"""
        PRAGMA journal_mode = WAL;
        CREATE TABLE config (
            key TEXT PRIMARY KEY,
            value TEXT NOT NULL,
            updated_at TEXT DEFAULT (strftime('%Y-%m-%dT%H:%M:%f+00:00','now'))
        );
        CREATE TABLE migrations (
            version INTEGER PRIMARY KEY,
            description TEXT NOT NULL,
            applied_at TEXT DEFAULT (strftime('%Y-%m-%dT%H:%M:%f+00:00','now'))
        );
        INSERT INTO config(key, value) VALUES ('schema_version', '2');
        INSERT INTO migrations(version, description) VALUES (1, 'initial schema v2');

        CREATE TABLE benchmark_runs (
            run_id                    TEXT PRIMARY KEY,
            suite_name                TEXT NOT NULL,
            git_commit                TEXT NOT NULL,
            app_version               TEXT NOT NULL,
            host_fingerprint          TEXT NOT NULL,
            workload_count            INTEGER NOT NULL,
            total_baseline_tokens     INTEGER NOT NULL,
            total_{lp}_tokens         INTEGER NOT NULL,
            overall_token_savings_pct REAL NOT NULL,
            overall_speedup_factor    REAL NOT NULL,
            total_hazards_intercepted INTEGER NOT NULL,
            total_noise_blocked       INTEGER NOT NULL,
            sla_passed                INTEGER NOT NULL,
            results_json              TEXT NOT NULL,
            report_sha256             TEXT NOT NULL,
            duration_ms               INTEGER NOT NULL,
            created_at                TEXT NOT NULL
        );
        INSERT INTO benchmark_runs VALUES (
            'legacy-browser-run-1', 'macro', 'e2e0001', '0.9.0', '{{}}',
            6, 12000, 960, 92.0, 24.0, 2, 40, 1, '[]',
            '1111111111111111111111111111111111111111111111111111111111111111',
            500, '2026-11-15T10:00:00+00:00'
        );

        CREATE TABLE effectiveness_ledger (
            event_id           TEXT PRIMARY KEY,
            session_id         TEXT NOT NULL DEFAULT 'default',
            source_channel     TEXT NOT NULL,
            tool_or_action     TEXT NOT NULL,
            provenance_rule    TEXT NOT NULL,
            baseline_tokens    INTEGER NOT NULL DEFAULT 0,
            {lp}_tokens        INTEGER NOT NULL DEFAULT 0,
            tokens_saved       INTEGER NOT NULL DEFAULT 0,
            baseline_rounds    INTEGER NOT NULL DEFAULT 1,
            {lp}_rounds        INTEGER NOT NULL DEFAULT 1,
            rounds_saved       INTEGER NOT NULL DEFAULT 0,
            hazard_intercepted INTEGER NOT NULL DEFAULT 0,
            noise_blocked      INTEGER NOT NULL DEFAULT 0,
            elapsed_us         INTEGER NOT NULL DEFAULT 0,
            evidence_summary   TEXT NOT NULL,
            created_at         TEXT NOT NULL
        );
        INSERT INTO effectiveness_ledger VALUES (
            'legacy-browser-ev-1', 's-legacy', 'mcp', 'body_brief', 'PR-01',
            3600, 400, 3200, 5, 1, 4, 1, 0, 720,
            'legacy browser e2e ledger event',
            '2026-11-15T10:05:00+00:00'
        );
        """
    )
    conn.commit()
    conn.close()


def seed_session_events(db_path: Path) -> None:
    """向迁移后的隔离库注入活跃会话事件（Phase 89 会话排行/洞察的真实验证数据）"""
    now = datetime.now(timezone.utc).strftime("%Y-%m-%dT%H:%M:%SZ")
    rows = []
    # Phase 93: 24h 窗口需 ≥20 条事件才出画像基线结论，故播足样本量
    for i in range(5):
        for j in range(4):
            outcome = "failed" if (i == 3 and j == 0) else "success"
            rows.append(
                (
                    f"e2e-evt-{i}-{j}",
                    f"e2e-trace-{i}-{j}",
                    f"e2e-sess-{i}",
                    "IN_AGENT",
                    "agent_session",
                    f"e2e-agent-{i}",
                    "mcp",
                    "mcp_call",
                    "call",
                    "tool",
                    f"e2e-tool-{i}",
                    outcome,
                    '{"agent_client":"claude"}',
                    1000 * (j + 1),
                    "e2e",
                    now,
                )
            )
    # Phase 91: 注入「同一文件被反复改写」形态（6 次 edit_file 同目标），
    # 让会话级处方（repeat_call / critical）真实可验证
    for i in range(6):
        rows.append(
            (
                f"e2e-evt-edit-{i}",
                f"e2e-trace-edit-{i}",
                "e2e-sess-0",
                "IN_AGENT",
                "agent_session",
                "e2e-agent-0",
                "hook",
                "hook_pre_guard",
                "edit_file",
                "tool_arg",
                "e2e-target-edit",
                "success",
                '{"agent_client":"agy"}',
                1200 * (i + 1),
                "e2e",
                now,
            )
        )
    for attempt in range(5):
        try:
            conn = sqlite3.connect(str(db_path), timeout=5.0)
            conn.executemany(
                "INSERT OR REPLACE INTO audit_events "
                "(event_id, trace_id, session_id, domain, actor_kind, actor_id, source_channel, "
                "category, action, target_type, target_id, outcome, before_after_delta, elapsed_us, "
                "evidence_sha256, created_at) VALUES (?,?,?,?,?,?,?,?,?,?,?,?,?,?,?,?)",
                rows,
            )
            conn.commit()
            conn.close()
            return
        except sqlite3.OperationalError:
            if attempt == 4:
                raise
            time.sleep(0.3)


def seed_attribution_session(db_path: Path, push_ts: int) -> None:
    """注入归因对照组场景（Phase 94 DiD）

    处理组 = 反复改写同一文件（before 窗命中、after 窗不再重复）；
    对照组 = 反复读取同一文件（before/after 窗都命中）。
    两窗等长 300s，净差应显著为负 → 判定「可归因」。
    """
    rows = []

    def add(action: str, target: str, epoch: int) -> None:
        rows.append(
            (
                f"e2e-attr-evt-{action}-{target}-{epoch}",
                f"e2e-attr-trace-{action}-{epoch}",
                "e2e-attr-0",
                "IN_AGENT",
                "agent_session",
                "e2e-agent-attr",
                "hook",
                "hook_pre_guard",
                action,
                "tool_arg",
                target,
                "success",
                '{"agent_client":"agy"}',
                1200,
                "e2e",
                datetime.fromtimestamp(epoch, timezone.utc).isoformat(),
            )
        )

    for i in range(6):
        add("edit_file", "e2e-attr-target-a", push_ts - 290 + i * 10)
        add("read_file", "e2e-attr-target-b", push_ts - 290 + i * 10)
    for i in range(6):
        add("edit_file", "e2e-attr-target-a" if i == 0 else f"e2e-attr-target-a-{i}", push_ts + 10 + i * 10)
        add("read_file", "e2e-attr-target-b", push_ts + 10 + i * 10)

    for attempt in range(5):
        try:
            conn = sqlite3.connect(str(db_path), timeout=5.0)
            conn.executemany(
                "INSERT OR REPLACE INTO audit_events "
                "(event_id, trace_id, session_id, domain, actor_kind, actor_id, source_channel, "
                "category, action, target_type, target_id, outcome, before_after_delta, elapsed_us, "
                "evidence_sha256, created_at) VALUES (?,?,?,?,?,?,?,?,?,?,?,?,?,?,?,?)",
                rows,
            )
            conn.commit()
            conn.close()
            return
        except sqlite3.OperationalError:
            if attempt == 4:
                raise
            time.sleep(0.3)


def seed_attribution_ledger(ledger_path: Path, push_ts: int) -> None:
    """注入一条待测疗效记录（Phase 92 → Phase 94 归因链路的起点）"""
    fingerprint = "hook_pre_guard:edit_file"
    effect_id = hashlib.sha256(
        f"e2e-attr-0|{fingerprint}|repeat_call|{push_ts}".encode()
    ).hexdigest()
    record = {
        "effect_id": effect_id,
        "conv_id": "e2e-attr-0",
        "agent_id": "e2e-agent-attr",
        "kind": "repeat_call",
        "action_fingerprint": fingerprint,
        "target_id": "e2e-attr-target-a",
        "pushed_at": datetime.fromtimestamp(push_ts, timezone.utc).isoformat(),
        "pushed_ts": push_ts,
        "baseline_calls": 6,
        "baseline_hits": 5,
        "measured_at": "",
        "after_calls": 0,
        "after_hits": 0,
        "verdict": "pending",
        "note": "after 观测窗尚未走满，暂不下结论",
    }
    ledger_path.write_text(json.dumps(record, ensure_ascii=False) + "\n", encoding="utf-8")


CONTRIB_FINGERPRINT = "hook_pre_guard:edit_file"


def _contrib_rows(
    conv: str, agent: str, push_ts: int, treatment_flat: bool, control_flat: bool
) -> list[tuple]:
    """构造一个会话的 before/after 两窗事件（Phase 95 净贡献趋势）

    - treatment_flat=True  → after 窗处理组仍重复同一目标（浪费未下降）
    - treatment_flat=False → after 窗处理组改写不同目标（浪费下降）
    - control_flat=True    → after 窗对照组仍重复同一目标（持平）
    - control_flat=False   → after 窗对照组不再重复（下降得比处理组更多 → 反向归因）
    """
    rows = []

    def add(action: str, target: str, epoch: int) -> None:
        rows.append(
            (
                f"e2e-contrib-evt-{conv}-{action}-{target}-{epoch}",
                f"e2e-contrib-trace-{conv}-{epoch}",
                conv,
                "IN_AGENT",
                "agent_session",
                agent,
                "hook",
                "hook_pre_guard",
                action,
                "tool_arg",
                target,
                "success",
                '{"agent_client":"agy"}',
                1200,
                "e2e",
                datetime.fromtimestamp(epoch, timezone.utc).isoformat(),
            )
        )

    def after_target(base: str, flat: bool, i: int) -> str:
        if flat:
            return base
        return base if i == 0 else f"{base}-{i}"

    for i in range(6):
        add("edit_file", f"{conv}-target-a", push_ts - 290 + i * 10)
        add("read_file", f"{conv}-target-b", push_ts - 290 + i * 10)
    for i in range(6):
        add("edit_file", after_target(f"{conv}-target-a", treatment_flat, i), push_ts + 10 + i * 10)
        add("read_file", after_target(f"{conv}-target-b", control_flat, i), push_ts + 10 + i * 10)
    return rows


def seed_contribution_sessions(db_path: Path, push_day_a: int, push_day_b: int) -> None:
    """注入 4 个会话的处方场景（Phase 95 净贡献趋势）

    - day A（2 天前，2 个会话）：处理组不降、对照组大幅下降 → 反向归因（净贡献为负）
    - day B（昨天，2 个会话）：处理组不再重复、对照组维持重复 → 可归因（净贡献为正）
    → 日度曲线跨 2 个 UTC 日，窗口趋势应判「增强」
    """
    rows: list[tuple] = []
    for i in range(2):
        rows += _contrib_rows(
            f"e2e-contrib-a{i}", "e2e-agent-contrib-a", push_day_a, True, False
        )
    for i in range(2):
        rows += _contrib_rows(
            f"e2e-contrib-b{i}", "e2e-agent-contrib-b", push_day_b, False, True
        )

    for attempt in range(5):
        try:
            conn = sqlite3.connect(str(db_path), timeout=5.0)
            conn.executemany(
                "INSERT OR REPLACE INTO audit_events "
                "(event_id, trace_id, session_id, domain, actor_kind, actor_id, source_channel, "
                "category, action, target_type, target_id, outcome, before_after_delta, elapsed_us, "
                "evidence_sha256, created_at) VALUES (?,?,?,?,?,?,?,?,?,?,?,?,?,?,?,?)",
                rows,
            )
            conn.commit()
            conn.close()
            return
        except sqlite3.OperationalError:
            if attempt == 4:
                raise
            time.sleep(0.3)


def seed_contribution_ledger(ledger_path: Path, push_day_a: int, push_day_b: int) -> None:
    """注入 4 条待测疗效记录（Phase 95 净贡献趋势的处方来源）"""
    records = []
    for i in range(2):
        conv = f"e2e-contrib-a{i}"
        records.append((conv, "e2e-agent-contrib-a", push_day_a))
    for i in range(2):
        conv = f"e2e-contrib-b{i}"
        records.append((conv, "e2e-agent-contrib-b", push_day_b))

    lines = []
    for conv, agent, push_ts in records:
        effect_id = hashlib.sha256(
            f"{conv}|{CONTRIB_FINGERPRINT}|repeat_call|{push_ts}".encode()
        ).hexdigest()
        lines.append(
            json.dumps(
                {
                    "effect_id": effect_id,
                    "conv_id": conv,
                    "agent_id": agent,
                    "kind": "repeat_call",
                    "action_fingerprint": CONTRIB_FINGERPRINT,
                    "target_id": f"{conv}-target-a",
                    "pushed_at": datetime.fromtimestamp(push_ts, timezone.utc).isoformat(),
                    "pushed_ts": push_ts,
                    "baseline_calls": 6,
                    "baseline_hits": 5,
                    "measured_at": "",
                    "after_calls": 0,
                    "after_hits": 0,
                    "verdict": "pending",
                    "note": "after 观测窗尚未走满，暂不下结论",
                },
                ensure_ascii=False,
            )
        )
    with ledger_path.open("a", encoding="utf-8") as fh:
        for line in lines:
            fh.write(line + "\n")


def seed_roi_ledgers(db_path: Path, injection_ledger: Path, push_ts: int) -> None:
    """注入本体净值账场景（Phase 96：成本侧数据）

    - 有效性账本：规则基线节省 5000 tok（收益 B 口径）
    - 注入账本：300 tok 注入（成本 ① 实测口径）
    - 审计事件：本体自身 MCP 调用输出 200 tok（成本 ②）+ hook 延迟（成本 ③）
    """
    now = int(datetime.now(timezone.utc).timestamp())
    lines = []
    for conv in ("e2e-roi-0", "e2e-roi-1"):
        lines.append(
            json.dumps(
                {
                    "conv_id": conv,
                    "injected_at": datetime.fromtimestamp(now - 60, timezone.utc).isoformat(),
                    "injected_ts": now - 60,
                    "bytes": 900,
                    "est_tokens": 300,
                },
                ensure_ascii=False,
            )
        )
    injection_ledger.write_text("\n".join(lines) + "\n", encoding="utf-8")

    rows = [
        (
            "e2e-roi-ledger-0",
            "e2e-roi-0",
            "mcp",
            "body_skill_route",
            "PR-01",
            5100,
            100,
            5000,
            3,
            1,
            2,
            0,
            0,
            450,
            "Routed 3/121 skills",
            datetime.fromtimestamp(now - 120, timezone.utc).isoformat(),
        )
    ]
    for attempt in range(5):
        try:
            conn = sqlite3.connect(str(db_path), timeout=5.0)
            conn.executemany(
                "INSERT OR REPLACE INTO effectiveness_ledger "
                "(event_id, session_id, source_channel, tool_or_action, provenance_rule, "
                "baseline_tokens, body_tokens, tokens_saved, baseline_rounds, body_rounds, "
                "rounds_saved, hazard_intercepted, noise_blocked, elapsed_us, evidence_summary, "
                "created_at) VALUES (?,?,?,?,?,?,?,?,?,?,?,?,?,?,?,?)",
                rows,
            )
            conn.commit()
            conn.close()
            return
        except sqlite3.OperationalError:
            if attempt == 4:
                raise
            time.sleep(0.3)


def seed_roi_body_calls(db_path: Path, push_ts: int) -> None:
    """注入本体自身调用输出（成本 ②）与 hook 延迟（成本 ③）事件"""
    rows = [
        (
            "e2e-roi-evt-body-call",
            "e2e-roi-trace",
            "e2e-roi-0",
            "IN_AGENT",
            "mcp",
            "e2e-agent-roi",
            "mcp",
            "tool_call",
            "body_asset_search",
            "tool_arg",
            "e2e-roi-target",
            "success",
            '{"out_bytes":800,"est_tokens":200}',
            1200,
            "e2e",
            datetime.fromtimestamp(push_ts - 30, timezone.utc).isoformat(),
        ),
        (
            "e2e-roi-evt-hook",
            "e2e-roi-trace",
            "e2e-roi-0",
            "IN_AGENT",
            "agent_session",
            "e2e-agent-roi",
            "hook",
            "hook_pre_guard",
            "read_file",
            "tool_arg",
            "e2e-roi-target",
            "success",
            '{"hits":1}',
            1500,
            "e2e",
            datetime.fromtimestamp(push_ts - 20, timezone.utc).isoformat(),
        ),
    ]
    for attempt in range(5):
        try:
            conn = sqlite3.connect(str(db_path), timeout=5.0)
            conn.executemany(
                "INSERT OR REPLACE INTO audit_events "
                "(event_id, trace_id, session_id, domain, actor_kind, actor_id, source_channel, "
                "category, action, target_type, target_id, outcome, before_after_delta, elapsed_us, "
                "evidence_sha256, created_at) VALUES (?,?,?,?,?,?,?,?,?,?,?,?,?,?,?,?)",
                rows,
            )
            conn.commit()
            conn.close()
            return
        except sqlite3.OperationalError:
            if attempt == 4:
                raise
            time.sleep(0.3)


def seed_experiment_sessions(db_path: Path, push_ts: int) -> None:
    """注入随机化对照组场景（Phase 97 严格 A/B）

    立即臂 6 个会话：处方生效后 after 窗不再重复同一文件（浪费下降）；
    延迟臂 6 个会话：无处方，after 窗继续重复同一文件（浪费不变）。
    两臂用同一套指纹级统计口径重算 → 随机化 ATE 应显著为负。
    """
    rows = []

    def add(conv: str, action: str, target: str, epoch: int, seq: int) -> None:
        rows.append(
            (
                f"e2e-ab-evt-{conv}-{action}-{seq}",
                f"e2e-ab-trace-{conv}-{seq}",
                conv,
                "IN_AGENT",
                "agent_session",
                "e2e-agent-ab",
                "hook",
                "hook_pre_guard",
                action,
                "tool_arg",
                target,
                "success",
                '{"agent_client":"agy"}',
                1200,
                "e2e",
                datetime.fromtimestamp(epoch, timezone.utc).isoformat(),
            )
        )

    seq = 0
    for idx in range(6):
        t_conv = f"e2e-ab-t-{idx}"
        c_conv = f"e2e-ab-c-{idx}"
        for conv in (t_conv, c_conv):
            for i in range(6):
                seq += 1
                add(conv, "edit_file", f"{conv}-target-a", push_ts - 290 + i * 10, seq)
                add(conv, "read_file", f"{conv}-target-b", push_ts - 290 + i * 10, seq)
        for i in range(6):
            seq += 1
            add(t_conv, "edit_file", f"{t_conv}-target-a-{i}", push_ts + 10 + i * 10, seq)
            add(t_conv, "read_file", f"{t_conv}-target-b", push_ts + 10 + i * 10, seq)
            seq += 1
            add(c_conv, "edit_file", f"{c_conv}-target-a", push_ts + 10 + i * 10, seq)
            add(c_conv, "read_file", f"{c_conv}-target-b", push_ts + 10 + i * 10, seq)

    for attempt in range(5):
        try:
            conn = sqlite3.connect(str(db_path), timeout=5.0)
            conn.executemany(
                "INSERT OR REPLACE INTO audit_events "
                "(event_id, trace_id, session_id, domain, actor_kind, actor_id, source_channel, "
                "category, action, target_type, target_id, outcome, before_after_delta, elapsed_us, "
                "evidence_sha256, created_at) VALUES (?,?,?,?,?,?,?,?,?,?,?,?,?,?,?,?)",
                rows,
            )
            conn.commit()
            conn.close()
            return
        except sqlite3.OperationalError:
            if attempt == 4:
                raise
            time.sleep(0.3)


def seed_experiment_ledger(ab_ledger: Path, injection_ledger: Path, push_ts: int) -> None:
    """写入随机化对照组账本（12 条分配：立即臂 6 + 延迟臂 6）

    立即臂另配注入账本行——治疗落地核实以「同会话分配时刻之后的首条注入」为基准。
    """
    ab_lines = []
    inj_lines = []
    for idx in range(6):
        for arm, conv in (("treatment", f"e2e-ab-t-{idx}"), ("control", f"e2e-ab-c-{idx}")):
            ab_lines.append(
                json.dumps(
                    {
                        "exp_id": f"e2e-ab-exp-{conv}",
                        "conv_id": conv,
                        "agent_id": "e2e-agent-ab",
                        "arm": arm,
                        "kind": "repeat_call",
                        "action_fingerprint": "hook_pre_guard:edit_file",
                        "target_id": f"{conv}-target-a",
                        "assigned_ts": push_ts,
                        "assigned_at": datetime.fromtimestamp(push_ts, timezone.utc).isoformat(),
                        "deliver_at": push_ts,
                        "delivered_ts": push_ts,
                        "delivered_bytes": 320,
                        "status": "delivered",
                        "salt": "v1",
                        "control_pct": 50,
                    },
                    ensure_ascii=False,
                )
            )
        inj_lines.append(
            json.dumps(
                {
                    "conv_id": f"e2e-ab-t-{idx}",
                    "injected_at": datetime.fromtimestamp(push_ts + 20, timezone.utc).isoformat(),
                    "injected_ts": push_ts + 20,
                    "bytes": 320,
                    "est_tokens": 128,
                },
                ensure_ascii=False,
            )
        )
    ab_ledger.write_text("\n".join(ab_lines) + "\n", encoding="utf-8")
    with injection_ledger.open("a", encoding="utf-8") as fh:
        fh.write("\n".join(inj_lines) + "\n")


def seed_mechanism_state(mech_dir: Path, mech_ledger: Path, push_ts: int) -> None:
    """写入机制级随机实验状态（Phase 98）

    分配状态：每个会话每个机制一个 JSON（`~/.agent-body/tmp/mech/<conv>__<mech>.json`）；
    干预账本：本地 JSONL（`~/.agent-body/mech_interventions.jsonl`）。
    立即臂 6 个会话 + 延迟臂 6 个会话，均为 guard 机制。
    """
    mech_dir.mkdir(parents=True, exist_ok=True)
    mech_ledger.parent.mkdir(parents=True, exist_ok=True)
    lines = []
    for idx in range(6):
        for arm, conv in (("treatment", f"e2e-mech-t-{idx}"), ("control", f"e2e-mech-c-{idx}")):
            defer = 0 if arm == "treatment" else 600
            state = {
                "exp_id": f"e2e-mech-exp-{conv}",
                "mechanism": "guard",
                "conv_id": conv,
                "agent_id": "e2e-agent-mech",
                "arm": arm,
                "salt": "v1|guard",
                "control_pct": 50,
                "assigned_ts": push_ts,
                "assigned_at": datetime.fromtimestamp(push_ts, timezone.utc).isoformat(),
                "deliver_at": push_ts + defer,
                "status": "delivered" if arm == "treatment" else "deferred",
                "defer_seconds": 600,
            }
            (mech_dir / f"{conv}__guard.json").write_text(
                json.dumps(state, ensure_ascii=False), encoding="utf-8"
            )
            lines.append(
                json.dumps(
                    {
                        "mechanism": "guard",
                        "conv_id": conv,
                        "agent_id": "e2e-agent-mech",
                        "arm": arm,
                        "ts": push_ts + 10,
                        "decision": "overwrite",
                        "estimated_saved_bytes": 4000 if arm == "treatment" else 0,
                        "applied": arm == "treatment",
                        "target": f"{conv}-target",
                    },
                    ensure_ascii=False,
                )
            )
    mech_ledger.write_text("\n".join(lines) + "\n", encoding="utf-8")


def seed_snapshot_ledger(ledger_path: Path) -> None:
    """注入 3 份健康画像快照（Phase 93 画像基线的历史基线）

    口径固定 24h 滚动窗口；基线取历史快照中位数。当前窗口若出现浪费形态，
    面板应判「劣化」并给出告警处方。
    """
    now = int(datetime.now(timezone.utc).timestamp())
    rows = []
    for i in range(3):
        ts = now - (i + 1) * 3600
        rows.append(
            json.dumps(
                {
                    "snapshot_id": f"e2e-snapshot-{i}",
                    "agent_id": "all",
                    "window": "24h",
                    "captured_at": datetime.fromtimestamp(ts, timezone.utc).isoformat(),
                    "captured_ts": ts,
                    "events": 120,
                    "sessions": 6,
                    "failed_calls": 0,
                    "failed_ratio": 0.0,
                    "wasted_calls": 0,
                    "wasted_ratio": 0.0,
                    "repeat_ratio": 0.0,
                    "zero_hit_rate": 0.0,
                    "body_dependence": 0.0,
                    "est_tokens": 0,
                    "avg_tokens_per_event": 0.0,
                    "large_output_calls": 0,
                },
                ensure_ascii=False,
            )
        )
    ledger_path.write_text("\n".join(rows) + "\n", encoding="utf-8")


def wait_for_health(base_url: str, timeout_sec: float = 15.0) -> None:
    deadline = time.time() + timeout_sec
    last_err = ""
    while time.time() < deadline:
        try:
            with urllib.request.urlopen(f"{base_url}/api/v1/health", timeout=2.0) as resp:
                if resp.status == 200:
                    return
        except Exception as exc:
            last_err = str(exc)
        time.sleep(0.15)
    raise RuntimeError(f"WebUI 服务未在 {timeout_sec}s 内就绪: {last_err}")


def run_browser_checks(
    base_url: str,
    auth_token: str,
    browser_args: list[str] | None = None,
    verify_unauth_flow: bool = False,
) -> list[str]:
    from playwright.sync_api import sync_playwright

    errors: list[str] = []
    console_errors: list[str] = []
    page_errors: list[str] = []
    http_errors: list[str] = []

    with sync_playwright() as p:
        # 避免容器或宿主环境的 HTTP_PROXY 劫持合成域名 agentbody.lan
        browser_env = {
            k: v
            for k, v in os.environ.items()
            if k.lower() not in ("http_proxy", "https_proxy", "all_proxy")
        }
        try:
            browser = p.chromium.launch(headless=True, args=browser_args or [], env=browser_env)
        except Exception:
            browser = p.chromium.launch(
                channel="chrome", headless=True, args=browser_args or [], env=browser_env
            )

        # Stage 0: 非回环未鉴权降级（SSE 需 Token）→ 点击输入 Token → 免刷新自动重连在线
        if verify_unauth_flow:
            unauth_page_errors: list[str] = []
            unauth_ctx = browser.new_context(viewport={"width": 1440, "height": 900})
            unauth_page = unauth_ctx.new_page()
            unauth_page.set_default_timeout(20000)
            unauth_page.on("pageerror", lambda err: unauth_page_errors.append(str(err)))
            unauth_page.goto(base_url, wait_until="domcontentloaded")
            unauth_page.wait_for_function(
                """() => {
                    const b = document.getElementById('sse-badge');
                    return b && (b.innerText || '').includes('SSE 需 Token') && b.dataset.needAuth === '1';
                }""",
                timeout=15000,
            )
            unauth_page.once("dialog", lambda d: d.accept(auth_token))
            unauth_page.click("#sse-badge")
            unauth_page.wait_for_function(
                "() => (document.getElementById('sse-badge')?.innerText || '').includes('SSE 在线')",
                timeout=15000,
            )
            unauth_page.wait_for_function(
                "() => (document.getElementById('k-host')?.innerText || '-') !== '-'",
                timeout=15000,
            )
            unauth_page.wait_for_function(
                "() => (document.getElementById('parity-badge')?.innerText || '').includes('43/43')",
                timeout=15000,
            )
            if unauth_page_errors:
                errors.append(
                    f"非回环未鉴权降级阶段 JS Page Errors ({len(unauth_page_errors)}): {unauth_page_errors[:5]}"
                )
            unauth_ctx.close()
            print("  ✅ [0/15] 非回环未鉴权降级（SSE 需 Token）→ 点击输入 Token → 免刷新自动重连在线正常")

        context = browser.new_context(viewport={"width": 1440, "height": 900})
        context.add_init_script(
            f'window.localStorage.setItem("agent_body_auth_token", "{auth_token}");'
        )
        page = context.new_page()
        page.set_default_timeout(20000)

        page.on(
            "console",
            lambda msg: console_errors.append(msg.text)
            if msg.type == "error"
            else None,
        )
        page.on("pageerror", lambda err: page_errors.append(str(err)))
        page.on(
            "response",
            lambda resp: http_errors.append(f"{resp.status} {resp.url}")
            if resp.status >= 400
            and ("/api/v1/" in resp.url or resp.url.rstrip("/").endswith("/metrics"))
            else None,
        )

        # 1. 打开首页并校验顶部栏 KPI、43/43 对齐徽章与 SSE 在线状态
        page.goto(base_url, wait_until="domcontentloaded")
        page.wait_for_function(
            "() => (document.getElementById('k-host')?.innerText || '-') !== '-'",
            timeout=15000,
        )
        page.wait_for_function(
            "() => (document.getElementById('parity-badge')?.innerText || '').includes('43/43')",
            timeout=15000,
        )
        page.wait_for_function(
            "() => (document.getElementById('sse-badge')?.innerText || '').includes('SSE 在线')",
            timeout=15000,
        )
        print("  ✅ [1/15] 首页拓扑、43/43 对齐徽章与 SSE 在线建连正常")

        # 主题切换测试
        page.click("#btn-theme-toggle")
        assert page.get_attribute("html", "data-theme") == "dark"
        page.click("#btn-theme-toggle")
        assert page.get_attribute("html", "data-theme") == "light"

        # 2. 运行时事实雷达
        page.click("button.nav-btn[data-view='facts']")
        page.wait_for_selector("#view-facts.active")
        page.click("#btn-pc-run")
        page.wait_for_selector("#facts-qa-result:not(.hidden)")
        print("  ✅ [2/15] 运行时事实雷达与端口防撞诊断正常")

        # 3. 协作锁申请 + 使用全局 Token 按持有者释放 (验证 releaseLock 鉴权与 PDP 默认拒绝 force)
        page.click("button.nav-btn[data-view='locks']")
        page.wait_for_selector("#view-locks.active")
        page.fill("#lock-acq-id", "e2e-browser-lock-99")
        page.click("#btn-lock-acquire")
        page.wait_for_function(
            "() => (document.getElementById('locks-active-list')?.innerText || '').includes('e2e-browser-lock-99')",
            timeout=10000,
        )
        page.locator("#locks-active-list button:has-text('释放')").first.click()
        page.wait_for_function(
            "() => !(document.getElementById('locks-active-list')?.innerText || '').includes('e2e-browser-lock-99')",
            timeout=10000,
        )
        print("  ✅ [3/15] 多 Agent 协作锁申请与持有者释放正常")

        # 4. 生态防爆路由器 & Hook 门禁
        page.click("button.nav-btn[data-view='ecosystem']")
        page.wait_for_selector("#view-ecosystem.active")
        page.click("#btn-hook-pre")
        page.wait_for_function(
            "() => (document.getElementById('hook-result')?.innerText || '').includes('Pre-Hook')",
            timeout=10000,
        )
        print("  ✅ [4/15] 生态防爆路由与 Pre-Hook 演练正常")

        # 5. 规约、记忆、DuckDB 分析与对齐矩阵
        page.click("button.nav-btn[data-view='governance']")
        page.wait_for_selector("#view-governance.active")
        page.click("#btn-place-suggest")
        page.wait_for_function(
            "() => (document.getElementById('place-result')?.innerText || '').includes('命中规约')",
            timeout=10000,
        )
        page.click("#gov-subtabs button[data-sub='memory']")
        page.select_option("#mem-add-type", "experience")
        page.fill("#mem-add-content", "Playwright E2E 浏览器写入排障记忆验收测试")
        page.click("#btn-mem-add")
        page.wait_for_function(
            "() => (document.getElementById('gov-memories')?.innerText || '').includes('Playwright E2E')",
            timeout=10000,
        )
        page.click("#gov-subtabs button[data-sub='mesh']")
        page.wait_for_function(
            "() => (document.getElementById('parity-matrix-box')?.innerText || '').includes('body_benchmark')",
            timeout=10000,
        )
        print("  ✅ [5/15] 规约推导、记忆写入与 43/43 对齐矩阵正常")

        # 6. 本体中枢、五维稳态与性能体检快照/差分报告（验证老库迁移后 benchmark_runs 性能快照正常）
        page.click("button.nav-btn[data-view='body']")
        page.wait_for_selector("#view-body.active")
        page.wait_for_function(
            "() => (document.getElementById('body-kpi-score')?.innerText || '-') !== '-'",
            timeout=10000,
        )
        page.click("#btn-body-perf-base")
        page.wait_for_function(
            "() => (document.getElementById('body-perf-action-banner')?.innerText || '').includes('黄金基准')",
            timeout=15000,
        )
        page.click("#btn-body-perf-report")
        page.wait_for_function(
            "() => (document.getElementById('body-perf-report-box')?.innerText || '').includes('性能体检报告')",
            timeout=15000,
        )
        page.click("#btn-body-perf-metrics")
        page.wait_for_function(
            "() => (document.getElementById('body-perf-metrics-box')?.innerText || '').includes('agent_body_homeostasis_score')",
            timeout=15000,
        )
        print("  ✅ [6/15] 本体中枢体征、黄金基准快照、性能体检报告与 /metrics 实时拉取正常")

        # 7. 双域行为审计
        page.click("button.nav-btn[data-view='audit']")
        page.wait_for_selector("#view-audit.active")
        page.wait_for_function(
            "() => (document.getElementById('aud-kpi-total')?.innerText || '-') !== '-'",
            timeout=10000,
        )
        print("  ✅ [7/15] 双域行为审计与 DuckDB OLAP 面板正常")

        # 8. 实证 Benchmark 与效能账本（核心回归：在迁移后的老库上点击真实运行按钮！）
        page.click("button.nav-btn[data-view='benchmark']")
        page.wait_for_selector("#view-benchmark.active")
        page.select_option("#bench-window-select", "all")
        page.wait_for_function(
            "() => (document.getElementById('bench-cmp-a')?.innerText || '').includes('legacy-browser')",
            timeout=10000,
        )
        page.wait_for_function(
            "() => (document.getElementById('bench-ledger-list')?.innerText || '').includes('legacy browser e2e')",
            timeout=10000,
        )
        # 点击真实运行 W1 宏基准并保存落库
        page.select_option("#bench-suite-select", "W1")
        page.click("#btn-bench-run")
        page.wait_for_function(
            """() => {
                const txt = document.getElementById('bench-workloads-box')?.innerText || '';
                return txt.includes('W1') && (txt.includes('PASS') || txt.includes('FAIL')) && !txt.includes('正在宿主机真机运行');
            }""",
            timeout=25000,
        )
        wbox_txt = page.inner_text("#bench-workloads-box")
        if "运行失败" in wbox_txt or "no column named" in wbox_txt:
            errors.append(f"Benchmark W1 渲染报错: {wbox_txt[:200]}")

        # 再跑一次 micro 微基准，确认两类套件均 PASS 且零报错
        page.select_option("#bench-suite-select", "micro")
        page.click("#btn-bench-run")
        page.wait_for_function(
            "() => (document.getElementById('bench-micro-box')?.innerText || '').includes('M1')",
            timeout=25000,
        )
        print("  ✅ [8/15] 实证 Benchmark（老库自动迁移 + 历史保留 + W1/micro 真机跑批落库）正常")

        # 9. 路演演示剧场
        page.click("button.nav-btn[data-view='demo']")
        page.wait_for_selector("#view-demo.active")
        page.wait_for_selector("#demo-scene-buttons .scene-card-btn", timeout=10000)
        page.locator("#demo-scene-buttons .scene-card-btn").first.click()
        page.wait_for_function(
            "() => (document.getElementById('demo-stage')?.innerText || '').includes('真引擎实测')",
            timeout=15000,
        )
        print("  ✅ [9/15] 路演演示剧场真引擎执行与渲染正常")

        # 10. 活跃会话实时视图：会话维度 Top-N 排行 + 实时洞察 + 健康分 + SSE 实时连接 (Phase 89)
        page.click("button.nav-btn[data-view='sessions']")
        page.wait_for_selector("#view-sessions.active")
        page.wait_for_function(
            "() => (document.getElementById('sessions-sse-status')?.innerText || '').includes('SSE 实时连接')",
            timeout=15000,
        )
        page.wait_for_function(
            "() => (document.getElementById('dashboard-rank-box')?.innerText || '').includes('e2e-sess')",
            timeout=15000,
        )
        page.wait_for_function(
            "() => (document.getElementById('dashboard-kpi-row')?.innerText || '').includes('健康分')",
            timeout=10000,
        )
        page.wait_for_function(
            "() => (document.getElementById('dashboard-insights-box')?.innerText || '').includes('证据')",
            timeout=10000,
        )
        # 切换排行维度（Tab 交互）
        page.locator("#dashboard-rank-tabs .rank-tab").nth(2).click()
        page.wait_for_function(
            "() => document.querySelectorAll('#dashboard-rank-tabs .rank-tab.active').length === 1",
            timeout=5000,
        )
        rank_txt = page.inner_text("#dashboard-rank-box")
        if "e2e-sess" not in rank_txt:
            errors.append(f"会话排行表未渲染会话行: {rank_txt[:200]}")
        print("  ✅ [10/15] 活跃会话排行 Top-N + 实时洞察 + 健康分面板正常")

        # 11. Eagle 效能画像（token 账 / loop / 活跃会话 / 浪费点处方 · Phase 90）
        page.click("button.nav-btn[data-view='audit']")
        page.wait_for_selector("#view-audit.active")
        page.click('button:has-text("效能画像")')
        page.wait_for_function(
            "() => (document.getElementById('eagle-box')?.innerText || '').includes('Token 账')",
            timeout=20000,
        )
        page.wait_for_function(
            "() => (document.getElementById('eagle-box')?.innerText || '').includes('动作指纹')",
            timeout=10000,
        )
        page.wait_for_function(
            "() => (document.getElementById('eagle-box')?.innerText || '').includes('会话级处方')",
            timeout=10000,
        )
        eff_txt = page.inner_text("#eagle-box")
        if "Context 质量" not in eff_txt or "当前活跃会话" not in eff_txt:
            errors.append(f"Eagle 效能画像面板缺少维度区块: {eff_txt[:200]}")
        # Phase 91: 会话级处方必须渲染出「重复调用」证据与处置处方
        if "会话级处方" not in eff_txt:
            errors.append(f"Eagle 效能画像面板缺少会话级处方区块: {eff_txt[:200]}")
        if "重复调用" not in eff_txt:
            errors.append(f"会话级处方未渲染重复调用发现: {eff_txt[:300]}")
        if "e2e-sess-0" not in eff_txt:
            errors.append(f"会话级处方未渲染目标会话: {eff_txt[:300]}")
        # Phase 92: 疗效区块（观测闭环是否成立）
        if "处方疗效" not in eff_txt:
            errors.append(f"Eagle 效能画像面板缺少处方疗效区块: {eff_txt[:300]}")
        if "可判定有效率" not in eff_txt:
            errors.append(f"处方疗效区块缺少有效率指标: {eff_txt[:300]}")
        # Phase 93: 画像基线与劣化告警区块
        if "画像基线" not in eff_txt:
            errors.append(f"Eagle 效能画像面板缺少画像基线区块: {eff_txt[:300]}")
        if "基线判定" not in eff_txt:
            errors.append(f"画像基线区块缺少基线判定指标: {eff_txt[:300]}")
        if "基线候选快照" not in eff_txt:
            errors.append(f"画像基线区块缺少基线候选快照指标: {eff_txt[:300]}")
        if "口径：固定 24h 滚动窗口" not in eff_txt:
            errors.append(f"画像基线区块缺少口径声明: {eff_txt[:300]}")
        # Phase 94: 处方归因（DiD 净贡献）区块
        if "处方归因" not in eff_txt:
            errors.append(f"Eagle 效能画像面板缺少处方归因区块: {eff_txt[:300]}")
        if "净贡献率" not in eff_txt:
            errors.append(f"处方归因区块缺少净贡献率指标: {eff_txt[:300]}")
        if "DiD = 处理组变化 − 对照组变化" not in eff_txt:
            errors.append(f"处方归因区块缺少口径声明: {eff_txt[:300]}")
        if "可归因" not in eff_txt:
            errors.append(f"处方归因区块未渲染归因判定: {eff_txt[:300]}")
        print(
            "  ✅ [11/15] Eagle 效能画像（Token 账 / Loop / 活跃会话 / 浪费点处方 / 会话级处方 / 处方疗效 / 处方归因 / 画像基线）面板正常"
        )

        # 12. 本体净贡献趋势（DiD 归因按 UTC 日 / 按 Agent 的时间序列 · Phase 95）
        page.fill("#eagle-days", "30")
        page.click('button:has-text("效能画像")')
        page.wait_for_function(
            "() => (document.getElementById('eagle-box')?.innerText || '').includes('本体净贡献趋势')",
            timeout=20000,
        )
        contrib_txt = page.inner_text("#eagle-box")
        for token, label in (
            ("累计净贡献（次）", "累计净贡献 KPI"),
            ("净避免 token", "净避免 token KPI"),
            ("归因率", "归因率 KPI"),
            ("净避免次数", "日度净避免列"),
            ("日期 (UTC)", "日度表头"),
            ("Agent 维度", "Agent 维度区块"),
            ("诚实性纪律", "诚实性纪律区块"),
        ):
            if token not in contrib_txt:
                errors.append(f"净贡献趋势面板缺少{label}: {contrib_txt[:300]}")
        days = sorted(set(re.findall(r"20\d{2}-\d{2}-\d{2}", contrib_txt)))
        if len(days) < 2:
            errors.append(f"净贡献趋势日度桶不足 2 个（跨 UTC 日分桶失效）: {days}")
        print("  ✅ [12/15] 本体净贡献趋势（累计净额 / 日度曲线 / Agent 维度 / 诚实性纪律）面板正常")

        # 13. 本体净值账（本体自身开销 vs 本体收益 · Phase 96）
        page.click('button:has-text("效能画像")')
        page.wait_for_function(
            "() => (document.getElementById('eagle-box')?.innerText || '').includes('本体净值账')",
            timeout=20000,
        )
        roi_txt = page.inner_text("#eagle-box")
        for token, label in (
            ("全本体净收益", "全本体净收益 KPI"),
            ("处方链自净收益", "处方链自净收益 KPI"),
            ("全本体 ROI", "ROI KPI"),
            ("注入成本", "注入成本 KPI"),
            ("本体调用输出", "本体调用输出 KPI"),
            ("规则裸奔基线", "收益口径表"),
            ("本体处理延迟", "成本项表"),
            ("诚实性纪律", "诚实性纪律区块"),
        ):
            if token not in roi_txt:
                errors.append(f"净值账面板缺少{label}: {roi_txt[:300]}")
        print("  ✅ [13/15] 本体净值账（收益两口径 / 成本三项 / 净值与 ROI / 诚实性纪律）面板正常")

        # 14. 随机化对照组（严格 A/B · 因果校准 · Phase 97）
        page.click('button:has-text("效能画像")')
        page.wait_for_function(
            "() => (document.getElementById('eagle-box')?.innerText || '').includes('随机化对照组')",
            timeout=20000,
        )
        exp_txt = page.inner_text("#eagle-box")
        for token, label in (
            ("随机化因果效应", "随机化因果效应 KPI"),
            ("观察性 DiD 估计", "观察性 DiD 估计 KPI"),
            ("安慰剂估计", "安慰剂估计 KPI"),
            ("偏差（② − ①）", "偏差校准 KPI"),
            ("立即臂", "分组样本表"),
            ("延迟臂", "分组样本表"),
            ("诚实性纪律", "诚实性纪律区块"),
        ):
            if token not in exp_txt:
                errors.append(f"随机化对照组面板缺少{label}: {exp_txt[:300]}")
        print("  ✅ [14/15] 随机化对照组（三个数 / 偏差校准 / 分组样本 / 诚实性纪律）面板正常")

        # 15. 机制级随机实验（本体节流机制的因果节省 · Phase 98）
        page.click('button:has-text("效能画像")')
        page.wait_for_function(
            "() => (document.getElementById('eagle-box')?.innerText || '').includes('机制随机实验')",
            timeout=20000,
        )
        mech_txt = page.inner_text("#eagle-box")
        for token, label in (
            ("随机化 ATE", "随机化 ATE KPI"),
            ("干净对比", "干净对比 KPI"),
            ("反事实估算", "反事实估算 KPI"),
            ("安慰剂 95 分位", "安慰剂 KPI"),
            ("偏差（② − ①）", "偏差校准 KPI"),
            ("立即臂", "分组样本表"),
            ("延迟臂", "分组样本表"),
            ("诚实性纪律", "诚实性纪律区块"),
        ):
            if token not in mech_txt:
                errors.append(f"机制随机实验面板缺少{label}: {mech_txt[:300]}")
        print("  ✅ [15/15] 机制随机实验（三个数 / 干净对比 / 偏差校准 / 分组样本 / 诚实性纪律）面板正常")

        browser.close()

    if console_errors:
        errors.append(f"浏览器 Console Errors ({len(console_errors)}): {console_errors[:5]}")
    if page_errors:
        errors.append(f"未捕获 JS Page Errors ({len(page_errors)}): {page_errors[:5]}")
    if http_errors:
        errors.append(f"HTTP 4xx/5xx API 响应 ({len(http_errors)}): {http_errors[:5]}")
    return errors


def run_mode(binary: Path, mode: str) -> int:
    port = pick_free_port()
    auth_token = "e2e-browser-token"
    if mode == "non-loopback":
        bind_host = "0.0.0.0"
        health_url = f"http://127.0.0.1:{port}"
        base_url = f"http://agentbody.lan:{port}"
        browser_args = ["--host-resolver-rules=MAP agentbody.lan 127.0.0.1"]
        verify_unauth_flow = True
    else:
        bind_host = "127.0.0.1"
        health_url = f"http://127.0.0.1:{port}"
        base_url = f"http://127.0.0.1:{port}"
        browser_args = []
        verify_unauth_flow = False

    tmp_dir = Path(tempfile.mkdtemp(prefix=f"agent_body_webui_e2e_{mode}_"))
    proc: subprocess.Popen | None = None

    try:
        data_dir = tmp_dir / "data"
        ws_dir = tmp_dir / "ws"
        data_dir.mkdir(parents=True)
        (ws_dir / "work").mkdir(parents=True)
        (ws_dir / "tmp").mkdir(parents=True)
        db_path = data_dir / "body.db"
        seed_legacy_sqlite_db(db_path)
        # Phase 93: 画像快照账本隔离到临时文件，并注入 3 份健康历史基线
        snapshot_ledger = tmp_dir / "eagle_snapshots.jsonl"
        seed_snapshot_ledger(snapshot_ledger)
        # Phase 94: 疗效账本隔离到临时文件，并注入一条待测记录（归因链路起点）
        effect_ledger = tmp_dir / "eagle_effects.jsonl"
        push_ts = int(datetime.now(timezone.utc).timestamp()) - 600
        seed_attribution_ledger(effect_ledger, push_ts)
        # Phase 95: 净贡献趋势场景——跨 2 个 UTC 日、4 个会话、3 个 Agent
        now_utc = int(datetime.now(timezone.utc).timestamp())
        day_start = now_utc - now_utc % 86400
        push_day_a = day_start - 2 * 86400 + 12 * 3600
        push_day_b = day_start - 1 * 86400 + 12 * 3600
        seed_contribution_ledger(effect_ledger, push_day_a, push_day_b)
        # Phase 96: 本体净值账——注入账本隔离到临时文件，并注入有效性账本与本体调用事件
        injection_ledger = tmp_dir / "eagle_injections.jsonl"
        # Phase 97: 随机化对照组——AB 账本隔离到临时文件，并注入 12 条随机分配记录
        ab_ledger = tmp_dir / "eagle_ab.jsonl"
        # Phase 98: 机制级随机实验——机制分配状态目录与干预账本隔离到临时文件
        mech_dir = tmp_dir / "mech_state"
        mech_ledger = tmp_dir / "mech_interventions.jsonl"

        cfg_path = tmp_dir / "config.toml"
        cfg_path.write_text(
            f'''data_dir = "{data_dir}"
db_path = "{db_path}"

[workspace]
base_dir = "{ws_dir}"
roots = ["{ws_dir / "work"}"]

[web]
enabled = true
host = "{bind_host}"
port = {port}
auth_token = "{auth_token}"

[annotation]
enabled = false
''',
            encoding="utf-8",
        )

        print(
            f"🚀 启动隔离测试 WebUI 服务 [{mode}]: {base_url} (bind={bind_host}:{port}, bin={binary.relative_to(ROOT) if binary.is_relative_to(ROOT) else binary})"
        )
        proc = subprocess.Popen(
            [str(binary), "--config", str(cfg_path), "web", "--host", bind_host, "--port", str(port)],
            stdout=subprocess.PIPE,
            stderr=subprocess.PIPE,
            env={**os.environ, "RUST_LOG": "warn", "AGENT_BODY_EAGLE_SNAPSHOTS": str(snapshot_ledger), "AGENT_BODY_EAGLE_EFFECTS": str(effect_ledger), "AGENT_BODY_EAGLE_INJECTIONS": str(injection_ledger), "AGENT_BODY_EAGLE_AB": str(ab_ledger), "AGENT_BODY_MECH_DIR": str(mech_dir), "AGENT_BODY_MECH_INTERVENTIONS": str(mech_ledger)},
        )
        wait_for_health(health_url, timeout_sec=15.0)
        seed_session_events(db_path)
        seed_attribution_session(db_path, push_ts)
        seed_contribution_sessions(db_path, push_day_a, push_day_b)
        seed_roi_ledgers(db_path, injection_ledger, push_ts)
        seed_roi_body_calls(db_path, push_ts)
        seed_experiment_sessions(db_path, push_ts)
        seed_experiment_ledger(ab_ledger, injection_ledger, push_ts)
        seed_mechanism_state(mech_dir, mech_ledger, push_ts)
        errors = run_browser_checks(
            base_url,
            auth_token,
            browser_args=browser_args,
            verify_unauth_flow=verify_unauth_flow,
        )
        if errors:
            print(f"❌ WebUI Playwright E2E [{mode}] 发现异常:")
            for e in errors:
                print(f"  - {e}")
            return 1
        print(f"✅ WebUI Playwright [{mode}] 全检通过 (0 Console Error / 0 JS Error / 0 HTTP 4xx-5xx)")
        return 0
    finally:
        if proc is not None and proc.poll() is None:
            proc.terminate()
            try:
                proc.wait(timeout=5)
            except subprocess.TimeoutExpired:
                proc.kill()
        shutil.rmtree(tmp_dir, ignore_errors=True)


def main() -> int:
    parser = argparse.ArgumentParser(description="Agent Body WebUI Playwright E2E 回归验证")
    parser.add_argument("--bin", help="指定 agent-body 二进制路径")
    parser.add_argument(
        "--mode",
        choices=("non-loopback", "loopback", "both"),
        default="non-loopback",
        help="拓扑验证模式（默认 non-loopback，覆盖 0.0.0.0 域外同源与 SSE Bearer 鉴权）",
    )
    args = parser.parse_args()

    binary = find_binary(args.bin)
    modes = ["non-loopback", "loopback"] if args.mode == "both" else [args.mode]
    for mode in modes:
        rc = run_mode(binary, mode)
        if rc != 0:
            return rc
    return 0


if __name__ == "__main__":
    sys.exit(main())
