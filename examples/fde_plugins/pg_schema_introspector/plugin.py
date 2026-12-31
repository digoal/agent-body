#!/usr/bin/env python3
"""fde_plugin.v1 reference plugin: pg_schema_introspector (kind = introspector).

Pure Python 3 stdlib. Parses SQL DDL (CREATE TABLE ... REFERENCES ...) from
params.sql or params.sql_path into corpus_items, fact_nodes (table), and
fact_edges (references).
"""

import json
import os
import re
import sys

_CREATE_TABLE_RE = re.compile(
    r"CREATE\s+TABLE\s+(?:IF\s+NOT\s+EXISTS\s+)?(?:([a-zA-Z_][a-zA-Z0-9_]*)\.)?\"?([a-zA-Z_][a-zA-Z0-9_]*)\"?\s*\((.*?)\)\s*;",
    re.IGNORECASE | re.DOTALL,
)
_REF_RE = re.compile(
    r"REFERENCES\s+(?:([a-zA-Z_][a-zA-Z0-9_]*)\.)?\"?([a-zA-Z_][a-zA-Z0-9_]*)\"?",
    re.IGNORECASE,
)


def _split_top_level(body: str):
    parts = []
    buf = []
    depth = 0
    for ch in body:
        if ch == "(":
            depth += 1
        elif ch == ")" and depth > 0:
            depth -= 1
        elif ch == "," and depth == 0:
            part = "".join(buf).strip()
            if part:
                parts.append(part)
            buf = []
            continue
        buf.append(ch)
    tail = "".join(buf).strip()
    if tail:
        parts.append(tail)
    return parts


def main() -> int:
    try:
        req = json.load(sys.stdin)
    except Exception as exc:
        print(json.dumps({"ok": False, "summary": f"invalid request json: {exc}"}))
        return 1

    params = req.get("params") or {}
    sql_text = params.get("sql")
    sql_path = params.get("sql_path")

    if sql_text is None and sql_path:
        if not os.path.isfile(sql_path):
            print(json.dumps({"ok": False, "summary": f"sql_path not found: {sql_path}"}))
            return 1
        with open(sql_path, "r", encoding="utf-8", errors="replace") as f:
            sql_text = f.read()

    sql_text = str(sql_text or "")
    # Strip line comments
    sql_clean = re.sub(r"--[^\n]*", "", sql_text)

    fact_nodes = []
    fact_edges = []
    seen_edges = set()
    md_sections = ["# Database Schema Summary"]

    for match in _CREATE_TABLE_RE.finditer(sql_clean):
        schema_name = (match.group(1) or "public").lower()
        table_name = match.group(2).lower()
        body = match.group(3)
        full_name = f"{schema_name}.{table_name}" if schema_name != "public" else table_name
        node_id = f"tbl:{full_name}"

        columns = []
        primary_keys = []
        for entry in _split_top_level(body):
            upper = entry.upper()
            for ref in _REF_RE.finditer(entry):
                ref_schema = (ref.group(1) or "public").lower()
                ref_table = ref.group(2).lower()
                ref_full = f"{ref_schema}.{ref_table}" if ref_schema != "public" else ref_table
                target_id = f"tbl:{ref_full}"
                edge_key = (node_id, target_id, "references")
                if edge_key not in seen_edges:
                    seen_edges.add(edge_key)
                    fact_edges.append({
                        "source": node_id,
                        "target": target_id,
                        "relation": "references",
                    })
            if upper.startswith(("CONSTRAINT ", "FOREIGN KEY ", "UNIQUE ", "CHECK ")):
                continue
            if upper.startswith("PRIMARY KEY"):
                pk_m = re.search(r"\(([^)]+)\)", entry)
                if pk_m:
                    for col in pk_m.group(1).split(","):
                        c = col.strip().strip('"').lower()
                        if c and c not in primary_keys:
                            primary_keys.append(c)
                continue
            col_m = re.match(r"\"?([a-zA-Z_][a-zA-Z0-9_]*)\"?\s+(\S+)", entry)
            if col_m:
                col_name = col_m.group(1).lower()
                col_type = col_m.group(2)
                columns.append(f"{col_name}:{col_type}")
                if "PRIMARY KEY" in upper and col_name not in primary_keys:
                    primary_keys.append(col_name)

        fact_nodes.append({
            "id": node_id,
            "node_type": "table",
            "label": full_name,
            "properties": {
                "schema": schema_name,
                "columns": columns,
                "primary_keys": primary_keys,
            },
        })

        md_sections.append(f"\n## Table `{full_name}`")
        if columns:
            md_sections.append("- Columns: " + ", ".join(columns))
        if primary_keys:
            md_sections.append("- Primary Keys: " + ", ".join(primary_keys))

    corpus_items = []
    if fact_nodes:
        corpus_items.append({
            "id": "schema-summary",
            "slot": "doc",
            "filename": "schema-summary.md",
            "content": "\n".join(md_sections),
        })

    resp = {
        "ok": True,
        "summary": f"introspected {len(fact_nodes)} table(s) and {len(fact_edges)} reference(s)",
        "corpus_items": corpus_items,
        "fact_nodes": fact_nodes,
        "fact_edges": fact_edges,
        "exam_cases": [],
    }
    print(json.dumps(resp, ensure_ascii=False))
    return 0


if __name__ == "__main__":
    raise SystemExit(main())
