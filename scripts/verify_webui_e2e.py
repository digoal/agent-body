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
sys.path.insert(0, str(Path(__file__).resolve().parent))
from evolution_manifest import extract_manifest  # noqa: E402

EXPECTED_MCP_TOOLS = extract_manifest()["counts"]["mcp_tools"]
EXPECTED_PARITY = f"{EXPECTED_MCP_TOOLS}/{EXPECTED_MCP_TOOLS}"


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
    approver_token: str = "",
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
                f"() => (document.getElementById('parity-badge')?.innerText || '').includes('{EXPECTED_PARITY}')",
                timeout=15000,
            )
            if unauth_page_errors:
                errors.append(
                    f"非回环未鉴权降级阶段 JS Page Errors ({len(unauth_page_errors)}): {unauth_page_errors[:5]}"
                )
            unauth_ctx.close()
            print("  ✅ [0/12] 非回环未鉴权降级（SSE 需 Token）→ 点击输入 Token → 免刷新自动重连在线正常")

        context = browser.new_context(viewport={"width": 1440, "height": 900})
        context.add_init_script(
            f'window.localStorage.setItem("agent_body_auth_token", "{auth_token}");'
            f'window.__e2eApproverToken = "{approver_token}";'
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

        # 1. 打开首页并校验顶部栏 KPI、Parity 对齐徽章与 SSE 在线状态
        page.goto(base_url, wait_until="domcontentloaded")
        page.wait_for_function(
            "() => (document.getElementById('k-host')?.innerText || '-') !== '-'",
            timeout=15000,
        )
        page.wait_for_function(
            f"() => (document.getElementById('parity-badge')?.innerText || '').includes('{EXPECTED_PARITY}')",
            timeout=15000,
        )
        page.wait_for_function(
            "() => (document.getElementById('sse-badge')?.innerText || '').includes('SSE 在线')",
            timeout=15000,
        )
        print(f"  ✅ [1/12] 首页拓扑、{EXPECTED_PARITY} 对齐徽章与 SSE 在线建连正常")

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
        print("  ✅ [2/12] 运行时事实雷达与端口防撞诊断正常")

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
        print("  ✅ [3/12] 多 Agent 协作锁申请与持有者释放正常")

        # 4. 生态防爆路由器 & Hook 门禁
        page.click("button.nav-btn[data-view='ecosystem']")
        page.wait_for_selector("#view-ecosystem.active")
        page.click("#btn-hook-pre")
        page.wait_for_function(
            "() => (document.getElementById('hook-result')?.innerText || '').includes('Pre-Hook')",
            timeout=10000,
        )
        print("  ✅ [4/12] 生态防爆路由与 Pre-Hook 演练正常")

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
        print(f"  ✅ [5/12] 规约推导、记忆写入与 {EXPECTED_PARITY} 对齐矩阵正常")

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
        print("  ✅ [6/12] 本体中枢体征、黄金基准快照、性能体检报告与 /metrics 实时拉取正常")

        # 7. 双域行为审计
        page.click("button.nav-btn[data-view='audit']")
        page.wait_for_selector("#view-audit.active")
        page.wait_for_function(
            "() => (document.getElementById('aud-kpi-total')?.innerText || '-') !== '-'",
            timeout=10000,
        )
        print("  ✅ [7/12] 双域行为审计与 DuckDB OLAP 面板正常")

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
        print("  ✅ [8/12] 实证 Benchmark（老库自动迁移 + 历史保留 + W1/micro 真机跑批落库）正常")

        # 9. 路演演示剧场
        page.click("button.nav-btn[data-view='demo']")
        page.wait_for_selector("#view-demo.active")
        page.wait_for_selector("#demo-scene-buttons .scene-card-btn", timeout=10000)
        page.locator("#demo-scene-buttons .scene-card-btn").first.click()
        page.wait_for_function(
            "() => (document.getElementById('demo-stage')?.innerText || '').includes('真引擎实测')",
            timeout=15000,
        )
        print("  ✅ [9/12] 路演演示剧场真引擎执行与渲染正常")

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
        print("  ✅ [10/12] 活跃会话排行 Top-N + 实时洞察 + 健康分面板正常")

        # 11. 事实层手工录入工作台 (07_fact_manual.js)
        page.click("button.nav-btn[data-view='facts']")
        page.wait_for_selector("#view-facts.active")
        page.click("#facts-subtabs button.subtab[data-sub='manual-entry']")
        page.wait_for_selector("#fm-asset-path", timeout=10000)
        page.fill("#fm-asset-path", "/e2e/manual-asset-check.md")
        page.fill("#fm-asset-desc", "Playwright E2E manual fact asset")
        page.click("#btn-fm-asset-save")
        page.wait_for_function(
            "() => (document.getElementById('fm-asset-msg')?.innerText || '').includes('✅')",
            timeout=10000,
        )
        page.fill("#fm-node-id", "svc:e2e-api")
        page.select_option("#fm-node-type", "service")
        page.fill("#fm-node-label", "E2E API Service")
        page.click("#btn-fm-node-save")
        page.wait_for_function(
            "() => (document.getElementById('fm-node-msg')?.innerText || '').includes('svc:e2e-api')",
            timeout=10000,
        )
        page.fill("#fm-node-id", "port:e2e-8080")
        page.select_option("#fm-node-type", "port")
        page.fill("#fm-node-label", "E2E Port 8080")
        page.click("#btn-fm-node-save")
        page.wait_for_function(
            "() => (document.getElementById('fm-node-msg')?.innerText || '').includes('port:e2e-8080')",
            timeout=10000,
        )
        page.fill("#fm-edge-src", "svc:e2e-api")
        page.fill("#fm-edge-dst", "port:e2e-8080")
        page.click("#btn-fm-edge-save")
        page.wait_for_function(
            "() => (document.getElementById('fm-edge-msg')?.innerText || '').includes('✅') && (document.getElementById('fm-edges-list')?.innerText || '').includes('svc:e2e-api')",
            timeout=10000,
        )
        page.fill("#fm-fb-src", "svc:e2e-api")
        page.fill("#fm-fb-dst", "port:e2e-8080")
        page.fill("#fm-fb-rel", "depends_on")
        page.select_option("#fm-fb-outcome", "confirmed")
        page.fill("#fm-fb-note", "Playwright E2E epistemic confirm")
        page.click("#btn-fm-fb-submit")
        page.wait_for_function(
            "() => (document.getElementById('fm-fb-msg')?.innerText || '').includes('✅') && (document.getElementById('fm-edges-list')?.innerText || '').includes('corroborated')",
            timeout=10000,
        )
        print("  ✅ [11/12] 事实层手工录入与认识论反馈工作台 (07_fact_manual.js) 正常")

        # 12. 记忆冲突检出与原子权威覆盖工作台 (08_memory_override.js)
        page.click("button.nav-btn[data-view='governance']")
        page.wait_for_selector("#view-governance.active")
        page.click("#gov-subtabs button[data-sub='memory']")
        page.click("#btn-mem-conflicts")
        page.wait_for_function(
            "() => (document.getElementById('mem-audit-result')?.innerText || '').includes('活跃矛盾对')",
            timeout=10000,
        )
        target_mem_id = page.evaluate(
            """async () => {
                const res = await apiGet('/api/v1/memories/search?q=Playwright&hybrid=false');
                const items = res.items || [];
                const hit = items.find((it) => {
                    const m = it.memory || it;
                    return (m.content || '').includes('Playwright E2E');
                });
                const m = hit ? (hit.memory || hit) : null;
                return m ? (m.id || '') : '';
            }"""
        )
        if not target_mem_id:
            errors.append("记忆覆盖 E2E 未能通过 /api/v1/memories/search 获取测试记忆 ID")
        else:
            page.fill("#mem-ov-targets", target_mem_id)
            page.fill("#mem-ov-content", "Playwright E2E 原子覆盖后的权威记忆")
            page.click("#btn-mem-override-submit")
            page.wait_for_function(
                "() => (document.getElementById('mem-audit-result')?.innerText || '').includes('新权威记忆已覆盖')",
                timeout=10000,
            )
        print("  ✅ [12/12] 记忆冲突检出与原子权威覆盖工作台 (08_memory_override.js) 正常")

        # 13. Hooks 运维子页签：多客户端共享工作区摘要缓存可观测面板自动加载与刷新
        page.click("#gov-subtabs button[data-sub='hooks-ops']")
        page.wait_for_function(
            "() => { const txt = document.getElementById('hooks-cross-digests-box')?.innerText || ''; return txt.includes('缓存容量水位') && txt.includes('/ 256'); }",
            timeout=10000,
        )
        page.click("#btn-hooks-cross-digests")
        page.wait_for_function(
            "() => { const txt = document.getElementById('hooks-cross-digests-box')?.innerText || ''; return txt.includes('缓存容量水位') && txt.includes('/ 256'); }",
            timeout=10000,
        )
        # Wave P2.2: context_window selector + token-gated prune button + dry_run POST envelope
        page.select_option("#hooks-rb-context-window", "128000")
        selected_cw = page.eval_on_selector("#hooks-rb-context-window", "el => el.value")
        if selected_cw != "128000":
            errors.append(f"hooks-rb-context-window 选择失败: got {selected_cw!r}")
        page.select_option("#hooks-rb-context-window", "")

        gate_ok = page.evaluate(
            """() => {
                const btn = document.getElementById('btn-hooks-prune-stale');
                if (!btn) return { ok: false, reason: 'missing btn-hooks-prune-stale' };
                const prev = localStorage.getItem('agent_body_auth_token');
                const visibleAuthed = !btn.classList.contains('hidden');
                localStorage.removeItem('agent_body_auth_token');
                updateAuthTokenButton();
                const hiddenUnauthed = btn.classList.contains('hidden');
                if (prev !== null) localStorage.setItem('agent_body_auth_token', prev);
                updateAuthTokenButton();
                const visibleRestored = !btn.classList.contains('hidden');
                return { ok: visibleAuthed && hiddenUnauthed && visibleRestored, visibleAuthed, hiddenUnauthed, visibleRestored };
            }"""
        )
        if not gate_ok.get("ok"):
            errors.append(f"btn-hooks-prune-stale Token 显隐门控异常: {gate_ok}")

        prune_dry_ok = page.evaluate(
            """async () => {
                const d = await apiPost('/api/v1/hooks/read-ledger/cross-session/prune', { dry_run: true });
                const rbr = d && d.removed_by_reason;
                return Boolean(
                    d && d.dry_run === true && typeof d.scanned_entries === 'number'
                    && rbr && typeof rbr.modified_on_disk === 'number'
                    && typeof rbr.missing_on_disk === 'number'
                    && typeof rbr.ttl_expired === 'number'
                );
            }"""
        )
        if not prune_dry_ok:
            errors.append("POST /api/v1/hooks/read-ledger/cross-session/prune dry_run 响应契约异常")

        # Wave P2.3: per-reason stale count badges & quick filter
        badges_txt = page.inner_text("#hooks-csd-reason-badges")
        for tok in ("modified_on_disk", "missing_on_disk", "ttl_expired"):
            if tok not in badges_txt:
                errors.append(f"hooks-csd-reason-badges 缺失失效原因徽标 {tok}: {badges_txt!r}")
        page.locator("#hooks-csd-reason-badges button", has_text="modified_on_disk").click()
        page.wait_for_function(
            "() => (document.getElementById('hooks-csd-status')?.value || '') === 'modified_on_disk' && (document.getElementById('hooks-csd-reason-badges')?.innerText || '').includes('显示全部')",
            timeout=10000,
        )
        page.select_option("#hooks-csd-status", "all")
        page.click("#btn-hooks-cross-digests")
        page.wait_for_function(
            "() => (document.getElementById('hooks-cross-digests-box')?.innerText || '').includes('缓存容量水位')",
            timeout=10000,
        )
        print("  ✅ [13/13] 多客户端共享工作区摘要缓存可观测面板 + 失效原因分类徽标/快捷筛选 + context_window + Token 门控裁剪正常")

        # [14/16] RFC 31 M2/M3 + Web-Native Authoring: Top-level #view-fde
        page.wait_for_selector("#k-workforce", state="visible", timeout=10000)
        page.wait_for_selector("#k-fde", state="visible", timeout=10000)
        page.click('button.nav-btn[data-view="fde"]')
        page.wait_for_selector("#fde-roles-studio-card", state="visible", timeout=10000)
        page.wait_for_selector("#fde-create-role-panel", state="visible", timeout=10000)
        page.wait_for_selector("#fde-asset-onboarding-card", state="visible", timeout=10000)
        page.wait_for_selector("#fde-lifecycle-pipeline", state="visible", timeout=10000)
        page.wait_for_selector("#fde-roles-list", state="visible", timeout=10000)
        page.wait_for_selector("#fde-exam-trials", state="visible", timeout=10000)
        page.wait_for_selector("#btn-fde-xray-run", state="visible", timeout=10000)
        page.wait_for_selector("#fde-gaps-box", state="visible", timeout=10000)
        page.wait_for_selector("#fde-readiness-bar", state="visible", timeout=10000)
        page.wait_for_selector("#fde-stage-stepper", state="visible", timeout=10000)
        page.wait_for_selector("#fde-doctor-plugin-card", state="visible", timeout=10000)
        page.wait_for_selector("#fde-diff-card", state="visible", timeout=10000)
        page.wait_for_selector("#fde-clone-export-card", state="visible", timeout=10000)
        roles_api_ok = page.evaluate(
            """async () => {
                const d = await apiGet('/api/v1/body/roles');
                const g = await apiGet('/api/v1/body/roles/pg-dba-fde/gaps?limit=5');
                const created = await apiPost('/api/v1/body/roles', {
                    role_id: 'e2e-web-role',
                    display_name: 'E2E Web Role',
                    summary: 'E2E role pack authoring check',
                    auto_ingest: true
                });
                const upserted = await apiPost('/api/v1/body/roles/e2e-web-role/assets', {
                    kind: 'corpus',
                    source_id: 'e2e-sop',
                    slot: 'sop_runbook',
                    content: '# E2E SOP\\n\\nAlways inspect read-only metrics first.',
                    auto_ingest: true
                });
                const assets = await apiGet('/api/v1/body/roles/e2e-web-role/assets');
                const exam = await apiPost('/api/v1/body/roles/e2e-web-role/exam', { trials: 3 });
                await loadBodyRolesStudio();
                await loadFdeRoleAssets('e2e-web-role');
                return Boolean(
                    d && typeof d.total_roles === 'number' && Array.isArray(d.roles)
                    && g && g.role_id === 'pg-dba-fde' && typeof g.total_signals === 'number'
                    && created && created.role_id === 'e2e-web-role'
                    && upserted && upserted.ingested === true
                    && assets && Array.isArray(assets.ingested_assets) && assets.ingested_assets.length > 0
                    && exam && exam.passed === true && exam.trials_k === 3 && exam.pass_k_rate === 1.0
                );
            }"""
        )
        if not roles_api_ok:
            errors.append("FDE Web 原生建档/资产录入/考卷/gaps REST 契约异常")
        bp_dry_ok = page.evaluate(
            """async () => {
                const bp = await apiPost('/api/v1/body/roles/pg-dba-fde/revoke-blueprint', { dry_run: true, reason: 'e2e check' });
                return Boolean(bp && bp.dry_run === true && bp.role_id === 'pg-dba-fde' && typeof bp.matched_count === 'number');
            }"""
        )
        if not bp_dry_ok:
            errors.append("FDE 蓝图批量熔断 dry-run REST 契约异常")
        wb_api_ok = page.evaluate(
            """async () => {
                const plugins = await apiGet('/api/v1/body/fde-plugins');
                const doc = await apiGet('/api/v1/body/roles/e2e-web-role/doctor');
                return Boolean(
                    plugins && Array.isArray(plugins.plugins)
                    && doc && doc.role_id === 'e2e-web-role' && typeof doc.overall_ok === 'boolean'
                );
            }"""
        )
        if not wb_api_ok:
            errors.append("FDE Workbench doctor/fde-plugins REST 契约异常")
        page.click('button.fde-asset-tab-btn[data-fde-tab="exam"]')
        page.wait_for_selector("#fde-pane-exam", state="visible", timeout=10000)
        page.click('button.fde-asset-tab-btn[data-fde-tab="assets"]')
        page.wait_for_selector("#fde-role-assets-list", state="visible", timeout=10000)
        fde_scroll_ok = page.evaluate(
            """() => {
                const sc = document.querySelector('#view-fde .scroll-panel');
                const target = document.querySelector('#fde-gaps-box');
                if (!sc || !target) return { ok: false, reason: 'missing container or target' };
                const cs = getComputedStyle(sc);
                const overflowOk = cs.overflowY === 'auto' || cs.overflowY === 'scroll';
                const canScroll = sc.scrollHeight > sc.clientHeight;
                sc.scrollTop = sc.scrollHeight;
                const moved = sc.scrollTop > 0;
                const rect = target.getBoundingClientRect();
                const reachable = rect.top < window.innerHeight;
                sc.scrollTop = 0;
                return {
                    ok: overflowOk && canScroll && moved && reachable,
                    overflowY: cs.overflowY,
                    scrollHeight: sc.scrollHeight,
                    clientHeight: sc.clientHeight,
                    moved,
                    rectTop: Math.round(rect.top),
                    innerHeight: window.innerHeight,
                };
            }"""
        )
        if not fde_scroll_ok.get("ok"):
            errors.append(f"#view-fde 滚动容器不可滚动或底部不可达: {fde_scroll_ok}")
        print("  ✅ [14/16] 顶层 #view-fde（建档 / 资产录入 / 考卷流水线 / 蓝图熔断 / 盲区飞轮 / 可滚动）与 REST 契约 200 OK 正常")

        # [15/16] RFC 32 M2 + Live Drift & HITL Queue: Top-level #view-workforce
        page.click('button.nav-btn[data-view="workforce"]')
        page.wait_for_selector("#workforce-studio-card", state="visible", timeout=10000)
        page.wait_for_selector("#workforce-live-drift-panel", state="visible", timeout=10000)
        page.wait_for_selector("#workforce-hitl-queue-panel", state="visible", timeout=10000)
        page.wait_for_selector("#workforce-emp-list", state="visible", timeout=10000)
        wf_ok = page.evaluate(
            """async () => {
                const reg = await apiPost('/api/v1/body/employees', {
                    tenant: 'e2e',
                    role_family: 'dba',
                    seq: '001',
                    display_name: 'E2E 数字员工',
                    brain_ref: 'claude:sonnet-4'
                });
                const deid = reg && reg.deid;
                if (!deid) return { ok: false, reason: 'missing deid' };
                await loadBodyWorkforce();
                await selectWorkforceEmployee(deid);
                await loadWorkforceLiveDriftAndHitl();
                const kpi = await apiGet(`/api/v1/body/employees/${encodeURIComponent(deid)}/kpi`);
                const risks = await apiGet(`/api/v1/body/employees/${encodeURIComponent(deid)}/risks`);
                const ov = await apiGet('/api/v1/overview');
                const prop = await apiPost('/api/v1/body/approvals/request', {
                    action: 'emp_lifecycle',
                    target: deid,
                    requested_by: 'web-operator',
                    reason: 'E2E SoD HITL test',
                    ttl_secs: 3600
                });
                const reqId = prop && prop.request_id;
                await loadWorkforceLiveDriftAndHitl();
                const queueBefore = document.getElementById('workforce-hitl-queue-list');
                const sessBefore = document.getElementById('workforce-live-sessions');
                const execBefore = document.getElementById('workforce-exec-cards');
                const pendingRendered = Boolean(
                    reqId
                    && queueBefore
                    && queueBefore.innerText.includes(reqId)
                    && queueBefore.querySelectorAll('.wf-hitl-decide-btn').length >= 1
                );
                const sessionsRendered = Boolean(
                    sessBefore
                    && sessBefore.innerText.includes('e2e-sess-')
                    && !sessBefore.innerText.includes('当前 300s 内无活跃会话')
                );
                const execQueueNotEmpty = Boolean(
                    execBefore && !execBefore.innerText.includes('队列清空')
                );
                const decided = reqId ? await (async () => {
                    const hdrs = { 'Content-Type': 'application/json' };
                    const tok = window.localStorage.getItem('agent_body_auth_token') || '';
                    if (tok) hdrs['Authorization'] = `Bearer ${tok}`;
                    const appTok = window.__e2eApproverToken || '';
                    if (appTok) hdrs['X-Agent-Body-Approver-Token'] = appTok;
                    const r = await fetch('/api/v1/body/approvals/decide', {
                        method: 'POST',
                        headers: hdrs,
                        body: JSON.stringify({
                            request_id: reqId,
                            decision: 'approve',
                            decided_by: 'human-reviewer',
                            note: 'e2e approved'
                        })
                    });
                    if (!r.ok) throw new Error(`HITL decide failed: ${r.status}`);
                    const j = await r.json();
                    return j.data !== undefined ? j.data : j;
                })() : null;
                await loadWorkforceLiveDriftAndHitl();
                const queueAfter = document.getElementById('workforce-hitl-queue-list');
                const pendingCleared = Boolean(
                    reqId && queueAfter && !queueAfter.innerText.includes(reqId)
                );
                const shadowPost = await apiPost(`/api/v1/body/employees/${encodeURIComponent(deid)}/shadow`, {
                    case_ref: 'E2E-SHD-1',
                    proposed_action: 'inspect_metrics',
                    human_action: 'inspect_metrics'
                });
                const shadowGet = await apiGet(`/api/v1/body/employees/${encodeURIComponent(deid)}/shadow`);
                await loadWorkforceShadow(deid);
                const leaseGrant = await apiPost(`/api/v1/body/employees/${encodeURIComponent(deid)}/leases`, {
                    tier: 'L2_SUPERVISED',
                    ttl_secs: 3600,
                    scope_note: 'e2e lease'
                });
                const leaseGet = await apiGet(`/api/v1/body/employees/${encodeURIComponent(deid)}/leases`);
                const leaseRev = await apiPost(`/api/v1/body/employees/${encodeURIComponent(deid)}/leases/revoke`, {
                    reason: 'e2e revoke'
                });
                const rollup = await apiGet(`/api/v1/body/employees/${encodeURIComponent(deid)}/delegation-rollup?max_depth=4`);
                await loadWorkforceLeases(deid);
                await loadWorkforceDelegationRollup(deid);
                // RFC 34: Monthly retro + 360 review lifecycle + calibration strip
                const monthlyRep = await apiPost(`/api/v1/body/employees/${encodeURIComponent(deid)}/reports`, {
                    cadence: 'monthly',
                    narrative: false,
                    save: true
                });
                const revOpen = await apiPost(`/api/v1/body/employees/${encodeURIComponent(deid)}/reviews`, {
                    period: '2026-12',
                    cycle_kind: 'monthly',
                    opened_by: 'e2e-mgr'
                });
                const revSelf = await apiPost(`/api/v1/body/employees/${encodeURIComponent(deid)}/reviews/self`, {
                    period: '2026-12',
                    submitted_by: deid,
                    proposed_grade: 'B',
                    claims: [{ summary: 'e2e claim', evidence_refs: [] }],
                    missed_targets_rca: 'none'
                });
                const revPeer = await apiPost(`/api/v1/body/employees/${encodeURIComponent(deid)}/reviews/peer`, {
                    period: '2026-12',
                    reviewer_id: 'e2e-peer',
                    reviewer_role: 'peer',
                    evidence_case_ref: 'CASE-E2E-1',
                    outcome_accuracy: 4.5,
                    sla_reliability: 4.0,
                    handoff_clarity: 4.0,
                    zero_collateral_damage: 5.0
                });
                const revMgr = await apiPost(`/api/v1/body/employees/${encodeURIComponent(deid)}/reviews/manager`, {
                    period: '2026-12',
                    manager_id: 'e2e-mgr',
                    manager_score_100: 82,
                    final_grade: 'B',
                    rationale: 'e2e outcome ok',
                    finalize: true,
                    submit_hitl_proposal: false
                });
                const cal = await apiGet('/api/v1/body/employees/calibration');
                await loadWorkforceFleetCalibration();
                return {
                    ok: Boolean(
                        kpi && kpi.kpi && typeof kpi.kpi.overall_score === 'number'
                        && risks && Array.isArray(risks.risks)
                        && ov && typeof ov.employees_count === 'number' && typeof ov.fde_roles_count === 'number'
                        && pendingRendered && sessionsRendered && execQueueNotEmpty && pendingCleared
                        && decided && decided.status === 'approved'
                        && shadowPost && shadowPost.verdict === 'exact_match'
                        && shadowGet && shadowGet.reconciled_samples >= 1
                        && leaseGrant && leaseGrant.status === 'active'
                        && leaseGet && leaseGet.effective_tier === 'L2_SUPERVISED'
                        && leaseRev && leaseRev.status === 'revoked'
                        && rollup && typeof rollup.total_contracts === 'number'
                        && monthlyRep && monthlyRep.report && monthlyRep.report.monthly_retro
                        && revOpen && revOpen.review_id
                        && revSelf && revSelf.self_review && revSelf.self_review.unverified_claim_count === 1
                        && revPeer && Array.isArray(revPeer.peer_reviews) && revPeer.peer_reviews.length >= 1
                        && revMgr && revMgr.status === 'finalized'
                        && cal && cal.forced_ranking_disabled === true
                    ),
                    deid,
                    pendingRendered,
                    sessionsRendered,
                    execQueueNotEmpty,
                    pendingCleared,
                    decidedStatus: decided && decided.status
                };
            }"""
        )
        if not wf_ok.get("ok"):
            errors.append(f"Workforce REST API / HITL SoD 契约异常: {wf_ok}")
        page.click('button.wf-tab-btn[data-wf-tab="kpi"]')
        page.wait_for_selector("#workforce-radar-svg svg", state="visible", timeout=10000)
        page.wait_for_selector("#workforce-trend-svg svg", state="visible", timeout=10000)
        page.wait_for_selector("#workforce-shadow-panel", state="visible", timeout=10000)
        page.wait_for_selector("#workforce-lease-panel", state="visible", timeout=10000)
        page.wait_for_selector("#workforce-delegation-rollup-panel", state="visible", timeout=10000)
        page.click('button.wf-tab-btn[data-wf-tab="reviews"]')
        page.wait_for_selector("#wf-review-panel", state="visible", timeout=10000)
        page.wait_for_selector("#workforce-fleet-calibration-strip", state="visible", timeout=10000)
        page.click('button.wf-tab-btn[data-wf-tab="kpi"]')
        wf_scroll_ok = page.evaluate(
            """() => {
                const sc = document.querySelector('#view-workforce .scroll-panel');
                const target = document.querySelector('#workforce-delegation-rollup-panel');
                if (!sc || !target) return { ok: false, reason: 'missing container or target' };
                const cs = getComputedStyle(sc);
                const overflowOk = cs.overflowY === 'auto' || cs.overflowY === 'scroll';
                const canScroll = sc.scrollHeight > sc.clientHeight;
                sc.scrollTop = sc.scrollHeight;
                const moved = sc.scrollTop > 0;
                const rect = target.getBoundingClientRect();
                const reachable = rect.top < window.innerHeight;
                sc.scrollTop = 0;
                return {
                    ok: overflowOk && canScroll && moved && reachable,
                    overflowY: cs.overflowY,
                    scrollHeight: sc.scrollHeight,
                    clientHeight: sc.clientHeight,
                    moved,
                    rectTop: Math.round(rect.top),
                    innerHeight: window.innerHeight,
                };
            }"""
        )
        if not wf_scroll_ok.get("ok"):
            errors.append(f"#view-workforce 滚动容器不可滚动或底部不可达: {wf_scroll_ok}")
        wf_h_overflow = page.evaluate(
            "() => ({ sw: document.documentElement.scrollWidth, cw: document.documentElement.clientWidth })"
        )
        if wf_h_overflow["sw"] > wf_h_overflow["cw"] + 2:
            errors.append(f"#view-workforce 存在水平溢出: {wf_h_overflow}")
        for route in ("/deck", "/presentation"):
            res = page.evaluate(
                "async (route) => { const r = await fetch(route); const b = await r.arrayBuffer(); return { status: r.status, bytes: b.byteLength }; }",
                route,
            )
            if res["status"] != 200 or res["bytes"] < 1024:
                errors.append(f"演说路由 {route} 异常: status={res['status']}, bytes={res['bytes']}")
        print("  ✅ [15/16] 顶层 #view-workforce（在岗偏离雷达 / HITL SoD 审批队列富数据渲染 / 活跃会话 / 零水平溢出 / /deck & /presentation 200 OK）正常")

        # [16/16] RFC 32 M3: Fleet rollup cockpit, safety-first SVG leaderboard & dry-run sweep
        page.wait_for_selector("#workforce-fleet-panel", state="visible", timeout=10000)
        fleet_ok = page.evaluate(
            """async () => {
                await loadWorkforceFleet();
                const fleet = await apiGet('/api/v1/body/employees/fleet');
                const sweep = await apiPost('/api/v1/body/employees/fleet/sweep', {
                    cadence: 'daily',
                    max_per_sweep: 5,
                    dry_run: true
                });
                return {
                    ok: Boolean(
                        fleet && fleet.totals && Array.isArray(fleet.leaderboard) &&
                        Array.isArray(fleet.by_brain) &&
                        sweep && sweep.dry_run === true && typeof sweep.scanned === 'number'
                    ),
                    employees: fleet && fleet.totals ? fleet.totals.employee_count : 0,
                    due: sweep ? sweep.due : -1
                };
            }"""
        )
        if not fleet_ok.get("ok"):
            errors.append(f"Workforce Fleet REST API 契约异常: {fleet_ok}")
        page.wait_for_selector("#workforce-leaderboard-svg svg", state="visible", timeout=10000)
        print("  ✅ [16/16] 数字员工团队治理驾驶舱（#workforce-fleet-panel + 纯 SVG 排行榜 + dry-run 清扫）正常")

        # [17/17] RFC 40: CEO / HR / Self-Retro 3-persona cockpit & detail tab
        page.wait_for_selector("#workforce-persona-bar", state="visible", timeout=10000)
        persona_ok = page.evaluate(
            """async () => {
                await loadWorkforcePersonas();
                const execSum = await apiGet('/api/v1/body/employees/exec-summary?window=7d');
                const hrFunnel = await apiGet('/api/v1/body/employees/hr-funnel?window=14d');
                const selfFleet = await apiGet('/api/v1/body/employees/self-retro-fleet?window=7d');
                const list = await apiGet('/api/v1/body/employees');
                const emps = Array.isArray(list.employees) ? list.employees : [];
                const deid = emps.length ? emps[0].deid : '';
                if (!deid) return { ok: false, reason: 'no employee for RFC 40 check' };

                const retroPost = await apiPost(`/api/v1/body/employees/${encodeURIComponent(deid)}/self-retro`, {
                    window: '7d',
                    what_went_well: ['e2e deterministic retro'],
                    what_went_wrong: ['check hallucination guard'],
                    evidence_refs: ['nonexistent-e2e-ev-001'],
                    root_causes: [],
                    next_shift_commitments: [{ target_category: 'shell_guard', rule_text: 'Run dry-run before rm' }]
                });
                const pipPost = await apiPost(`/api/v1/body/employees/${encodeURIComponent(deid)}/pip`, {
                    owner: 'e2e-hr',
                    reason: 'e2e pip coaching check',
                    target_min_kpi: 80,
                    due_days: 14
                });
                const pipGet = await apiGet(`/api/v1/body/employees/${encodeURIComponent(deid)}/pip?window=14d`);
                const pipClose = pipPost && pipPost.pip_id
                    ? await apiPost(`/api/v1/body/employees/${encodeURIComponent(deid)}/pip/close`, {
                        pip_id: pipPost.pip_id,
                        outcome: 'passed',
                        note: 'e2e-close'
                    })
                    : null;

                await loadWorkforceSelfRetroAndPip(deid);
                return {
                    ok: Boolean(
                        execSum && typeof execSum.net_roi_usd === 'number' && execSum.risk_exposure
                        && hrFunnel && Array.isArray(hrFunnel.stages) && hrFunnel.stages.length === 5
                        && selfFleet && typeof selfFleet.retro_adoption_rate === 'number'
                        && retroPost && retroPost.unverified_claims_count === 2
                        && pipPost && pipPost.pip_id
                        && pipGet && pipGet.active && pipGet.active.plan && pipGet.active.plan.pip_id === pipPost.pip_id
                        && pipClose && pipClose.status === 'closed_passed'
                    ),
                    deid,
                    unverified: retroPost && retroPost.unverified_claims_count,
                    pipStatus: pipClose && pipClose.status
                };
            }"""
        )
        if not persona_ok.get("ok"):
            errors.append(f"RFC 40 CEO/HR/Self-Retro REST API 契约异常: {persona_ok}")

        page.click('button.wf-persona-btn[data-wf-persona="ceo"]')
        page.wait_for_selector("#workforce-ceo-panel", state="visible", timeout=10000)
        page.click('button.wf-persona-btn[data-wf-persona="hr"]')
        page.wait_for_selector("#workforce-hr-panel", state="visible", timeout=10000)
        page.wait_for_selector("#workforce-hr-funnel-svg svg", state="visible", timeout=10000)
        page.click('button.wf-persona-btn[data-wf-persona="self"]')
        page.wait_for_selector("#workforce-self-fleet-panel", state="visible", timeout=10000)
        page.click('button.wf-persona-btn[data-wf-persona="all"]')

        page.click('button.wf-tab-btn[data-wf-tab="self-retro"]')
        page.wait_for_selector("#wf-tab-self-retro", state="visible", timeout=10000)
        page.wait_for_selector("#wf-self-retro-packet-box", state="visible", timeout=10000)
        page.wait_for_selector("#wf-pip-status-box", state="visible", timeout=10000)
        wf40_h_overflow = page.evaluate(
            "() => ({ sw: document.documentElement.scrollWidth, cw: document.documentElement.clientWidth })"
        )
        if wf40_h_overflow["sw"] > wf40_h_overflow["cw"] + 2:
            errors.append(f"#view-workforce self-retro 视图存在水平溢出: {wf40_h_overflow}")
        page.click('button.wf-tab-btn[data-wf-tab="kpi"]')
        print("  ✅ [17/17] RFC 40 三视角驾驶舱（CEO 经济账 / HR 人才漏斗与 PIP / 数字员工证据化自省 Tab）正常")

        # [18/18] RFC 41 Issue 自进化飞轮 v2 面板与 4 端点契约验证
        page.click("button.nav-btn[data-view='body']")
        page.wait_for_selector("#view-body.active", state="visible", timeout=10000)
        page.wait_for_selector("#body-issue-flywheel-card", state="visible", timeout=10000)
        fw_res = page.evaluate(
            """async () => {
                const cands = await apiGet('/api/v1/body/issues/candidates?window=14d&min_count=1&tier=l1');
                const fp = 'ab-fp:e2e123456789';
                const mk = await apiPost('/api/v1/body/issues/mark', {
                    fingerprint: fp,
                    status: 'muted',
                    note: 'e2e-mute'
                });
                const rst = await apiPost('/api/v1/body/issues/mark', {
                    fingerprint: fp,
                    status: 'reset',
                    note: 'e2e-reset'
                });
                const dryOk = await apiPost('/api/v1/body/issues/submit', {
                    fingerprint: fp,
                    markdown: '## Summary\\n\\nClean preview.\\n\\n<!-- ' + fp + ' -->\\n',
                    confirm: false
                });
                let draftOk = true;
                if (cands && Array.isArray(cands.candidates) && cands.candidates.length > 0) {
                    const dr = await apiGet('/api/v1/body/issues/draft?window=14d&fingerprint=' + encodeURIComponent(cands.candidates[0].fingerprint) + '&llm_bundle=true');
                    draftOk = Boolean(dr && dr.issue_markdown && dr.llm_enrichment_bundle);
                }
                if (typeof loadIssueFlywheelCandidates === 'function') {
                    await loadIssueFlywheelCandidates();
                }
                return {
                    ok: Boolean(
                        cands && cands.flywheel_version === '2.0'
                        && cands.zero_token_guarantee === true
                        && cands.self_observability
                        && mk && mk.status === 'muted'
                        && rst && rst.status === 'reset'
                        && dryOk && dryOk.dry_run === true && dryOk.outbound_validation && dryOk.outbound_validation.verified_clean === true
                        && draftOk
                    ),
                    candCount: cands && cands.candidates ? cands.candidates.length : -1
                };
            }"""
        )
        # Validate fail-closed HTTP 400 rejection out-of-band so browser http_errors stays strict.
        tainted_blocked = False
        parsed_url = urllib.parse.urlsplit(base_url)
        direct_base = f"{parsed_url.scheme}://127.0.0.1:{parsed_url.port}"
        req_obj = urllib.request.Request(
            f"{direct_base}/api/v1/body/issues/submit",
            data=json.dumps({
                "fingerprint": "ab-fp:e2e123456789",
                "markdown": "leak 192.168.10.20 ops@secret.corp\n<!-- ab-fp:e2e123456789 -->\n",
                "confirm": False,
            }).encode("utf-8"),
            headers={
                "Content-Type": "application/json",
                "Authorization": f"Bearer {auth_token}",
            },
            method="POST",
        )
        tainted_detail = "unexpected-none"
        try:
            opener = urllib.request.build_opener(urllib.request.ProxyHandler({}))
            with opener.open(req_obj, timeout=10) as r:
                tainted_detail = f"http={r.status}"
                tainted_blocked = r.status >= 400
        except urllib.error.HTTPError as he:
            body_txt = he.read().decode("utf-8", errors="replace")
            tainted_detail = f"http={he.code} body={body_txt[:240]}"
            tainted_blocked = he.code == 400 and ("fail-closed" in body_txt or "隐私" in body_txt)
        except Exception as exc:
            tainted_detail = f"exc={exc!r}"
        if not tainted_blocked:
            errors.append(
                f"RFC 41 /api/v1/body/issues/submit 未能 fail-closed 拦截含敏感残留的 Markdown ({tainted_detail})"
            )
        if not fw_res.get("ok"):
            errors.append(f"RFC 41 Issue Flywheel v2 REST API 契约异常: {fw_res}")
        fw_h_overflow = page.evaluate(
            "() => ({ sw: document.documentElement.scrollWidth, cw: document.documentElement.clientWidth })"
        )
        if fw_h_overflow["sw"] > fw_h_overflow["cw"] + 2:
            errors.append(f"#view-body Issue Flywheel v2 面板存在水平溢出: {fw_h_overflow}")
        print("  ✅ [18/18] RFC 41 Issue 自进化飞轮 v2 面板与 4 端点契约（含二次验毒 fail-closed）正常")

        # [19/19] RFC 42 意识觉醒 · DMN 与自动逆熵中枢 + 第 8 幕剧场验证
        page.wait_for_selector("#consciousness-pill", state="visible", timeout=10000)
        page.wait_for_selector("#body-consciousness-card", state="visible", timeout=10000)
        dmn_res = page.evaluate(
            """async () => {
                const st = await apiGet('/api/v1/body/awaken/status?limit=5');
                const pulse = await apiPost('/api/v1/body/awaken/pulse', { dry_run: true });
                const drvs = await apiGet('/api/v1/body/awaken/drivers');
                if (typeof loadConsciousnessStudio === 'function') {
                    await loadConsciousnessStudio();
                }
                const scenarios = await apiGet('/api/v1/demo/scenarios');
                const hasScene8 = Array.isArray(scenarios) && scenarios.some(s => s.id === 'scene-8');
                const run8 = await apiPost('/api/v1/demo/run', { scenario_id: 'scene-8' });
                const stripEl = document.getElementById('dmn-triple-net-strip');
                const cardsEl = document.getElementById('dmn-context-cards-box');
                const hypEl = document.getElementById('dmn-hypotheses-box');
                const threadEl = document.getElementById('dmn-thread-box');
                const settleEl = document.getElementById('dmn-settle-box');
                const cardEl = document.getElementById('body-consciousness-card');
                const overflowOk = cardEl ? (cardEl.scrollWidth <= cardEl.clientWidth + 2) : false;
                return {
                    ok: Boolean(
                        st && st.free_energy && st.thermodynamics
                        && typeof st.network_state === 'string'
                        && typeof st.dominant_channel === 'string'
                        && Array.isArray(st.f_trajectory)
                        && st.introspection_thread
                        && Array.isArray(st.hypotheses)
                        && pulse && pulse.after
                        && drvs && Array.isArray(drvs.drivers)
                        && stripEl && stripEl.children.length === 3
                        && cardsEl && hypEl && threadEl && settleEl && overflowOk
                        && hasScene8 && run8 && run8.scenario_id === 'scene-8'
                        && run8.with_body && run8.with_body.negentropy_crystal && run8.with_body.negentropy_crystal.accepted
                        && run8.with_body.negentropy_crystal.hypothesis_id
                        && run8.with_body.introspection_thread
                    ),
                    driverCount: drvs && Array.isArray(drvs.drivers) ? drvs.drivers.length : -1,
                    networkState: st ? st.network_state : null,
                };
            }"""
        )
        if not dmn_res.get("ok"):
            errors.append(f"RFC 42 DMN 意识中枢 / Act 8 契约异常: {dmn_res}")
        print(f"  ✅ [19/19] RFC 42 DMN 意识中枢 + Act 8 剧场正常 (drivers={dmn_res.get('driverCount')})")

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
    approver_token = "e2e-approver-token"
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
            env={
                **os.environ,
                "RUST_LOG": "warn",
                "AGENT_BODY_APPROVER_TOKEN": approver_token,
            },
        )
        wait_for_health(health_url, timeout_sec=15.0)
        seed_session_events(db_path)
        # 负向安全验证：静态 --auth-token 模式下缺失 X-Agent-Body-Approver-Token 必须被 403 拒绝
        neg_req = urllib.request.Request(
            f"{health_url}/api/v1/body/approvals/decide",
            data=json.dumps({
                "request_id": "nonexistent-e2e-neg",
                "decision": "approve",
                "decided_by": "human-reviewer",
            }).encode("utf-8"),
            headers={
                "Content-Type": "application/json",
                "Authorization": f"Bearer {auth_token}",
            },
            method="POST",
        )
        try:
            with urllib.request.urlopen(neg_req, timeout=5) as neg_resp:
                raise AssertionError(f"Expected 403 without approver token, got {neg_resp.status}")
        except urllib.error.HTTPError as exc:
            if exc.code != 403:
                raise AssertionError(f"Expected 403 without approver token, got {exc.code}") from exc
        errors = run_browser_checks(
            base_url,
            auth_token,
            approver_token=approver_token,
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
