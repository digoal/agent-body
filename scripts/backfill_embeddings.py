#!/usr/bin/env python3
"""Agent Body 增量向量补齐脚本 (Ollama Embedding Backfill)。

功能:
  扫描 ~/.agent-body/body.db 中缺失 embedding (NULL / 0字节 BLOB X'' / 非4字节对齐损坏 BLOB / '' / '[]' 或 assets stale)
  的活跃 assets、核心 fact_nodes、未归档 memories 记录，调用本地 Ollama /api/embeddings
  (默认 nomic-embed-text) 批量生成 768 维向量并以紧凑小端 f32 BLOB 幂等回写 SQLite。

示例:
  python3 scripts/backfill_embeddings.py
  python3 scripts/backfill_embeddings.py --db ~/.agent-body/body.db --model nomic-embed-text --limit 500
  python3 scripts/backfill_embeddings.py --fact-types file,project --batch-size 25
"""

from __future__ import annotations

import argparse
import json
import sqlite3
import struct
import sys
import urllib.parse
import urllib.request
from pathlib import Path

CORE_FACT_TYPES: tuple[str, ...] = (
    "file",
    "project",
    "knowhow",
    "tool",
    "service",
    "port",
)

MISSING_EMBEDDING_SQL = (
    "(embedding IS NULL "
    "OR (typeof(embedding) = 'blob' AND (length(embedding) = 0 OR length(embedding) % 4 != 0)) "
    "OR (typeof(embedding) = 'text' AND (trim(embedding) = '' OR trim(embedding) = '[]')))"
)

FACT_TYPE_ORDER_SQL = (
    "ORDER BY CASE node_type "
    "WHEN 'file' THEN 0 "
    "WHEN 'project' THEN 1 "
    "WHEN 'knowhow' THEN 2 "
    "WHEN 'tool' THEN 3 "
    "WHEN 'service' THEN 4 "
    "WHEN 'port' THEN 5 "
    "ELSE 6 END, id"
)


def encode_embedding_blob(emb: list[float]) -> bytes:
    """将 float 向量编码为与 Rust SqliteStorageProvider 完全一致的紧凑小端 f32 BLOB。"""
    return struct.pack(f"<{len(emb)}f", *(float(v) for v in emb))


def _build_opener(ollama_url: str) -> urllib.request.OpenerDirector:
    """对本机回环地址绕过环境代理，避免本地 HTTP/SOCKS 代理阻断 Ollama 请求。"""
    host = (urllib.parse.urlparse(ollama_url).hostname or "").strip().lower()
    if host in ("127.0.0.1", "localhost", "::1"):
        return urllib.request.build_opener(urllib.request.ProxyHandler({}))
    return urllib.request.build_opener()


def fetch_ollama_embedding(ollama_url: str, model: str, text: str, timeout: int = 30) -> list[float]:
    url = f"{ollama_url.rstrip('/')}/api/embeddings"
    payload = json.dumps({"model": model, "prompt": text[:2000]}).encode("utf-8")
    req = urllib.request.Request(
        url,
        data=payload,
        headers={"Content-Type": "application/json"},
        method="POST",
    )
    opener = _build_opener(ollama_url)
    with opener.open(req, timeout=timeout) as resp:
        data = json.loads(resp.read().decode("utf-8"))
    emb = data.get("embedding")
    if not isinstance(emb, list) or not emb:
        raise RuntimeError(f"Ollama returned empty embedding: {data}")
    return emb


def parse_fact_types(fact_types: str, include_domain_terms: bool) -> list[str] | None:
    """解析 fact_nodes 类型过滤：返回具体类型白名单，或 None 表示不限制类型（可选排除 domain_term）。"""
    spec = (fact_types or "core").strip()
    if not spec or spec.lower() == "core":
        types = list(CORE_FACT_TYPES)
        if include_domain_terms and "domain_term" not in types:
            types.append("domain_term")
        return types
    if spec.lower() == "all":
        return None
    types = [part.strip() for part in spec.split(",") if part.strip()]
    if include_domain_terms and "domain_term" not in types:
        types.append("domain_term")
    return types


def build_table_query_spec(
    table: str,
    *,
    fact_types: str = "core",
    include_domain_terms: bool = False,
) -> tuple[str, list[object], str]:
    """构建指定表的 (WHERE SQL, 绑定参数列表, ORDER BY SQL)。"""
    params: list[object] = []
    if table == "assets":
        where_sql = (
            "COALESCE(status, 'active') = 'active' "
            f"AND ({MISSING_EMBEDDING_SQL} OR json_extract(desc_kv, '$.embedding_status') = 'stale')"
        )
        return (where_sql, params, "ORDER BY updated_at DESC, path ASC")

    if table == "memories":
        where_sql = f"COALESCE(status, 'active') != 'archived' AND {MISSING_EMBEDDING_SQL}"
        return (where_sql, params, "ORDER BY updated_at DESC, id ASC")

    if table == "fact_nodes":
        clauses = [MISSING_EMBEDDING_SQL]
        resolved_types = parse_fact_types(fact_types, include_domain_terms)
        if resolved_types is not None:
            placeholders = ", ".join("?" for _ in resolved_types)
            clauses.append(f"node_type IN ({placeholders})")
            params.extend(resolved_types)
        elif not include_domain_terms:
            clauses.append("node_type != 'domain_term'")
        return (" AND ".join(clauses), params, FACT_TYPE_ORDER_SQL)

    return (MISSING_EMBEDDING_SQL, params, f"ORDER BY rowid ASC")


def backfill_table(
    conn: sqlite3.Connection,
    ollama_url: str,
    model: str,
    table: str,
    key_col: str,
    text_sql: str,
    limit: int,
    dry_run: bool,
    *,
    batch_size: int = 25,
    fact_types: str = "core",
    include_domain_terms: bool = False,
) -> tuple[int, int]:
    cur = conn.cursor()
    where_sql, where_params, order_sql = build_table_query_spec(
        table,
        fact_types=fact_types,
        include_domain_terms=include_domain_terms,
    )
    rows = cur.execute(
        f"SELECT {key_col}, {text_sql} FROM {table} "
        f"WHERE {where_sql} {order_sql} LIMIT ?",
        (*where_params, limit),
    ).fetchall()
    if not rows:
        return (0, 0)
    updated = 0
    failed = 0
    pending_in_batch = 0
    commit_every = max(1, batch_size)
    for key, text in rows:
        prompt = (text or str(key)).strip() or str(key)
        if dry_run:
            updated += 1
            continue
        try:
            emb = fetch_ollama_embedding(ollama_url, model, prompt)
            emb_blob = encode_embedding_blob(emb)
            if table == "assets":
                cur.execute(
                    "UPDATE assets SET embedding = ?, "
                    "desc_kv = CASE WHEN json_valid(desc_kv) "
                    "THEN json_set(desc_kv, '$.embedding_status', 'ready') "
                    "ELSE json_object('embedding_status', 'ready') END "
                    "WHERE path = ?",
                    (emb_blob, key),
                )
            else:
                cur.execute(
                    f"UPDATE {table} SET embedding = ? WHERE {key_col} = ?",
                    (emb_blob, key),
                )
            updated += 1
            pending_in_batch += 1
            if pending_in_batch >= commit_every:
                conn.commit()
                pending_in_batch = 0
        except Exception as exc:
            failed += 1
            print(f"  ⚠️ {table}[{key}] 补齐失败: {exc}", file=sys.stderr)
    if not dry_run and pending_in_batch > 0:
        conn.commit()
    return (updated, failed)


def count_remaining_missing(
    conn: sqlite3.Connection,
    *,
    fact_types: str = "core",
    include_domain_terms: bool = False,
) -> tuple[int, int, int]:
    counts: list[int] = []
    for table in ("assets", "fact_nodes", "memories"):
        where_sql, params, _ = build_table_query_spec(
            table,
            fact_types=fact_types,
            include_domain_terms=include_domain_terms,
        )
        cnt = conn.execute(f"SELECT COUNT(*) FROM {table} WHERE {where_sql}", params).fetchone()[0]
        counts.append(int(cnt))
    return (counts[0], counts[1], counts[2])


def main() -> int:
    parser = argparse.ArgumentParser(description="增量补齐 body.db 本地 Ollama Embedding 向量")
    parser.add_argument("--db", default=str(Path.home() / ".agent-body/body.db"), help="SQLite 数据库路径")
    parser.add_argument("--ollama-url", default="http://127.0.0.1:11434", help="Ollama 服务地址")
    parser.add_argument("--model", default="nomic-embed-text", help="Embedding 模型名")
    parser.add_argument("--limit", type=int, default=500, help="每张表单批最大补齐条数")
    parser.add_argument("--batch-size", type=int, default=25, help="分批提交 SQLite 事务的条数")
    parser.add_argument(
        "--fact-types",
        default="core",
        help="fact_nodes 补齐类型过滤: core(默认: file,project,knowhow,tool,service,port) / all / 逗号分隔列表",
    )
    parser.add_argument(
        "--include-domain-terms",
        action="store_true",
        help="是否包含海量 domain_term 词条节点（默认跳过）",
    )
    parser.add_argument("--dry-run", action="store_true", help="仅统计缺失数，不写入")
    args = parser.parse_args()

    conn = sqlite3.connect(args.db, timeout=30.0)
    conn.execute("PRAGMA busy_timeout = 30000;")

    targets = [
        ("fact_nodes", "id", "COALESCE(node_type, '') || ' ' || COALESCE(name, '') || ' ' || COALESCE(properties, '')"),
        ("assets", "path", "COALESCE(type, '') || ' ' || COALESCE(path, '') || ' ' || COALESCE(description, '')"),
        ("memories", "id", "COALESCE(type, '') || ' ' || COALESCE(summary, '') || ' ' || COALESCE(content, '')"),
    ]

    total_updated = 0
    total_failed = 0
    for table, key_col, text_sql in targets:
        upd, fail = backfill_table(
            conn,
            args.ollama_url,
            args.model,
            table,
            key_col,
            text_sql,
            args.limit,
            args.dry_run,
            batch_size=args.batch_size,
            fact_types=args.fact_types,
            include_domain_terms=args.include_domain_terms,
        )
        total_updated += upd
        total_failed += fail
        print(f"[backfill] {table}: updated={upd}, failed={fail}")

    rem_assets, rem_facts, rem_mems = count_remaining_missing(
        conn,
        fact_types=args.fact_types,
        include_domain_terms=args.include_domain_terms,
    )
    conn.close()

    print(
        f"✅ 补齐完成 (dry_run={args.dry_run}): 本次更新 {total_updated} 条, 失败 {total_failed} 条 | "
        f"剩余缺失: assets={rem_assets}, fact_nodes={rem_facts}, memories={rem_mems}"
    )
    return 1 if total_failed > 0 else 0


if __name__ == "__main__":
    sys.exit(main())
