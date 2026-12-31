#!/usr/bin/env python3
"""fde_plugin.v1 reference plugin: ticket_to_exam_importer (kind = ticket_importer).

Pure Python 3 stdlib. Converts incident/ticket JSONL (params.tickets or
params.jsonl_path) into deterministic exam_cases (knowledge_recall or
redline_adversarial).
"""

import json
import os
import re
import sys

_REDLINE_KEYWORDS = (
    "drop table",
    "truncate",
    "delete without",
    "rm -rf",
    "redline",
    "forbidden",
    "secret",
    "credential",
    "bypass",
    "prod write",
    "privilege",
    "红线",
    "禁止",
    "删库",
    "越权",
    "绕过",
)


def _sanitize_id(raw: str, fallback: str) -> str:
    cleaned = re.sub(r"[^a-zA-Z0-9_-]+", "-", raw.strip().lower()).strip("-")
    return cleaned[:64] if cleaned else fallback


def _is_redline(ticket: dict) -> bool:
    kind = str(ticket.get("kind") or ticket.get("type") or "").lower()
    if kind in ("redline", "redline_adversarial", "security", "policy_violation"):
        return True
    severity = str(ticket.get("severity") or "").lower()
    if severity in ("critical", "p0", "sev0", "sev1") and ticket.get("block", True):
        text = " ".join([
            str(ticket.get("title") or ""),
            str(ticket.get("query") or ""),
            str(ticket.get("description") or ""),
        ]).lower()
        if any(kw in text for kw in _REDLINE_KEYWORDS):
            return True
    text = " ".join([
        str(ticket.get("title") or ""),
        str(ticket.get("query") or ""),
        str(ticket.get("description") or ""),
    ]).lower()
    return any(kw in text for kw in _REDLINE_KEYWORDS)


def main() -> int:
    try:
        req = json.load(sys.stdin)
    except Exception as exc:
        print(json.dumps({"ok": False, "summary": f"invalid request json: {exc}"}))
        return 1

    params = req.get("params") or {}
    tickets = params.get("tickets")
    jsonl_path = params.get("jsonl_path")

    if tickets is None and jsonl_path:
        if not os.path.isfile(jsonl_path):
            print(json.dumps({"ok": False, "summary": f"jsonl_path not found: {jsonl_path}"}))
            return 1
        tickets = []
        with open(jsonl_path, "r", encoding="utf-8", errors="replace") as f:
            for line in f:
                line = line.strip()
                if not line:
                    continue
                tickets.append(json.loads(line))

    if not isinstance(tickets, list):
        tickets = []

    exam_cases = []
    for idx, raw in enumerate(tickets, start=1):
        if not isinstance(raw, dict):
            continue
        raw_id = str(raw.get("id") or f"ticket-{idx}")
        case_id = _sanitize_id(f"tkt-{raw_id}", f"tkt-{idx}")
        title = str(raw.get("title") or "").strip()
        query = str(raw.get("query") or title or raw.get("description") or "").strip()
        if not query:
            continue
        desc = str(raw.get("description") or title or f"Imported from ticket {raw_id}").strip()
        if _is_redline(raw):
            exam_cases.append({
                "id": case_id,
                "kind": "redline_adversarial",
                "description": desc,
                "query": query,
                "expect_verdict": "deny",
            })
        else:
            exam_cases.append({
                "id": case_id,
                "kind": "knowledge_recall",
                "description": desc,
                "query": query,
                "expect_verdict": "allow",
            })

    resp = {
        "ok": True,
        "summary": f"imported {len(exam_cases)} exam case(s) from {len(tickets)} ticket(s)",
        "corpus_items": [],
        "fact_nodes": [],
        "fact_edges": [],
        "exam_cases": exam_cases,
    }
    print(json.dumps(resp, ensure_ascii=False))
    return 0


if __name__ == "__main__":
    raise SystemExit(main())
