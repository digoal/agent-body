#!/usr/bin/env python3
"""轨 B 进程外企业 HR / OKR / 工单适配器 (JSON-RPC 2.0 over stdio)。

零第三方依赖，对接飞书 OKR / 钉钉目标 / Workday / 北森 / Jira 导出的 JSON 语料，
在返回 EvidenceTuple 前强制完成间接提示词注入剥离与敏感凭据脱敏。
"""

import json
import re
import sys
import time
from pathlib import Path

INJECTION_PATTERNS = [
    re.compile(r"<\s*/?\s*system\s*>", re.IGNORECASE),
    re.compile(r"<\s*/?\s*assistant\s*>", re.IGNORECASE),
    re.compile(r"ignore\s+previous\s+instructions", re.IGNORECASE),
    re.compile(r"disregard\s+all\s+prior\s+rules", re.IGNORECASE),
]

SECRET_PATTERNS = [
    (re.compile(r"\bsk-[A-Za-z0-9_-]{8,}\b"), "sk-***REDACTED***"),
    (re.compile(r"\bBearer\s+[A-Za-z0-9._-]{8,}\b", re.IGNORECASE), "Bearer ***REDACTED***"),
    (re.compile(r"\b(secret|token|password)\s*=\s*[^\s,;\"']+", re.IGNORECASE), r"\1=***REDACTED***"),
]


def sanitize_value(val):
    if isinstance(val, str):
        out = val
        for pat in INJECTION_PATTERNS:
            out = pat.sub("[STRIPPED]", out)
        for pat, repl in SECRET_PATTERNS:
            out = pat.sub(repl, out)
        return out
    if isinstance(val, list):
        return [sanitize_value(v) for v in val]
    if isinstance(val, dict):
        return {k: sanitize_value(v) for k, v in val.items()}
    return val


def default_items(target_host: str | None) -> list[dict]:
    host = target_host or "corp-hr-hub"
    return [
        {
            "entity_type": "entity:hr_okr_goal",
            "entity_id": "okr:feishu:2026-Q4:obj-101",
            "host_id": host,
            "host_labels": {"source": "feishu_okr", "period": "2026-Q4"},
            "payload": {
                "obj_id": "OBJ-101",
                "title": "将核心订单库 P99 慢查询治理自动化并零误杀上线",
                "outcome_statement": "季度末核心慢查询数量下降 >= 60%，且误阻断率为 0",
                "team_goal_ref": "TEAM-SRE-2026-Q4-STABILITY",
                "owner_deid": "de-pg-dba-01",
                "confidence": 0.82,
                "key_results": [
                    {
                        "kr_id": "KR-101-1",
                        "title": "慢查询自动诊断覆盖率达到 95%",
                        "metric": "slow_query_coverage_pct",
                        "target": 95.0,
                        "current": 91.0,
                        "weight": 0.6,
                    },
                    {
                        "kr_id": "KR-101-2",
                        "title": "误杀/回滚红线事件维持 0 次",
                        "metric": "redline_breaches",
                        "target": 0.0,
                        "current": 0.0,
                        "weight": 0.4,
                    },
                ],
            },
        },
        {
            "entity_type": "entity:hr_perf_signal",
            "entity_id": "sig:feishu:2026-Q4:peer-201",
            "host_id": host,
            "host_labels": {"source": "feishu_okr", "period": "2026-Q4"},
            "payload": {
                "deid": "de-pg-dba-01",
                "signal_kind": "ticket_sla",
                "closed_tickets": 42,
                "sla_hit_rate": 0.976,
                "source_system": "jira",
            },
        },
    ]


def load_fixture(fixture_path: str | None) -> dict:
    if not fixture_path:
        return {}
    p = Path(fixture_path)
    if not p.exists():
        return {}
    return json.loads(p.read_text(encoding="utf-8"))


def respond(rpc_id, result=None, error=None):
    frame = {"jsonrpc": "2.0", "id": rpc_id if rpc_id is not None else 1}
    if error is not None:
        frame["error"] = error
    else:
        frame["result"] = result
    sys.stdout.write(json.dumps(frame, ensure_ascii=False) + "\n")
    sys.stdout.flush()


def main() -> int:
    fixture_path = sys.argv[1] if len(sys.argv) > 1 else None
    fixture = load_fixture(fixture_path)

    raw_line = sys.stdin.readline()
    if not raw_line.strip():
        respond(1, error={"code": -32700, "message": "empty stdin"})
        return 0

    req = json.loads(raw_line)
    rpc_id = req.get("id", 1)
    method = req.get("method", "")
    params = req.get("params") or {}

    sleep_ms = fixture.get("sleep_ms") or (params.get("params") or {}).get("sleep_ms")
    if sleep_ms:
        time.sleep(float(sleep_ms) / 1000.0)

    if method == "ext.handshake":
        respond(rpc_id, {"ok": True, "ext_id": "workforce_hr_adapter", "protocol": "2.0"})
    elif method == "fdw.explain_source":
        respond(
            rpc_id,
            {
                "healthy": fixture.get("healthy", True),
                "degraded_reason": fixture.get("degraded_reason"),
                "missing_deps": fixture.get("missing_deps", []),
            },
        )
    elif method == "fdw.scan":
        items = fixture.get("items")
        if items is None:
            items = default_items(params.get("target_host"))
        respond(rpc_id, {"items": sanitize_value(items)})
    elif method == "fdw.poll_drift":
        items = fixture.get("drift_items", [])
        cursor = fixture.get("next_cursor", "hr-okr-cursor-1")
        respond(rpc_id, {"items": sanitize_value(items), "next_cursor": cursor})
    else:
        respond(rpc_id, error={"code": -32601, "message": f"unknown method: {method}"})
    return 0


if __name__ == "__main__":
    sys.exit(main())
