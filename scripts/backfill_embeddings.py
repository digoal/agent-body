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
import urllib.error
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


def preflight_ollama(ollama_url: str, model: str, timeout: int = 5) -> tuple[bool, str]:
    """探测 Ollama 服务可用性与目标模型是否存在，避免离线时刷屏报错。"""
    base = ollama_url.rstrip("/")
    tags_url = f"{base}/api/tags"
    req = urllib.request.Request(tags_url, method="GET")
    opener = _build_opener(ollama_url)
    try:
        with opener.open(req, timeout=timeout) as resp:
            data = json.loads(resp.read().decode("utf-8"))
    except urllib.error.HTTPError as exc:
        return (
            False,
            f"❌ Ollama 服务返回异常 HTTP {exc.code} ({tags_url})\n"
            f"💡 请检查 --ollama-url 参数或 Ollama 服务状态后重试。",
        )
    except (urllib.error.URLError, ConnectionError, TimeoutError, OSError) as exc:
        reason = getattr(exc, "reason", exc)
        return (
            False,
            f"❌ 无法连接本地 Ollama 服务 ({ollama_url}): {reason}\n"
            f"💡 请先启动 Ollama：\n"
            f"   - macOS: open -a Ollama 或 ollama serve\n"
            f"   - Linux: systemctl start ollama\n"
            f"   也可以通过 --ollama-url <URL> 指定其他地址，或加 --dry-run 仅统计缺失条数。",
        )
    except Exception as exc:
        return (
            False,
            f"❌ 解析 Ollama 服务响应失败 ({tags_url}): {exc}\n"
            f"💡 请确认 {ollama_url} 是可用的 Ollama 服务地址。",
        )

    raw_models = data.get("models", []) if isinstance(data, dict) else []
    installed: list[str] = []
    for entry in raw_models:
        if not isinstance(entry, dict):
            continue
        name = entry.get("name") or entry.get("model")
        if isinstance(name, str) and name.strip():
            installed.append(name.strip())

    target = model.strip()
    candidates = {target}
    if ":" not in target:
        candidates.add(f"{target}:latest")

    if not any(name in candidates for name in installed):
        preview = ", ".join(installed[:8]) if installed else "(无已安装模型)"
        if len(installed) > 8:
            preview += f" ... 等 {len(installed)} 个"
        return (
            False,
            f"❌ Ollama 服务在线 ({ollama_url})，但未找到模型 {model}\n"
            f"   当前已安装模型: {preview}\n"
            f"💡 请先拉取模型：ollama pull {model}，或通过 --model <NAME> 指定已安装的 Embedding 模型。",
        )
    return (True, "")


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
    max_consecutive_conn_errors: int = 3,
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
    consecutive_conn_errors = 0
    commit_every = max(1, batch_size)
    conn_limit = max(1, max_consecutive_conn_errors)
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
            consecutive_conn_errors = 0
            if pending_in_batch >= commit_every:
                conn.commit()
                pending_in_batch = 0
        except (urllib.error.URLError, ConnectionError, TimeoutError) as exc:
            failed += 1
            consecutive_conn_errors += 1
            print(f"  ⚠️ {table}[{key}] 补齐失败: {exc}", file=sys.stderr)
            if consecutive_conn_errors >= conn_limit:
                print(
                    f"  ⛔ 连续 {consecutive_conn_errors} 次连接 Ollama 失败，"
                    f"已提前中止 {table} 表补齐以避免刷屏，请检查 Ollama 服务状态后重试。",
                    file=sys.stderr,
                )
                break
        except Exception as exc:
            failed += 1
            consecutive_conn_errors = 0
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

    pre_missing = count_remaining_missing(
        conn,
        fact_types=args.fact_types,
        include_domain_terms=args.include_domain_terms,
    )
    if not args.dry_run and sum(pre_missing) == 0:
        conn.close()
        print("✅ 无需补齐: 当前缺失记录为 0 (assets=0, fact_nodes=0, memories=0)")
        return 0

    if not args.dry_run:
        ok, err_msg = preflight_ollama(args.ollama_url, args.model)
        if not ok:
            conn.close()
            print(err_msg, file=sys.stderr)
            return 2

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

    if args.dry_run:
        print(
            f"ℹ️ 演练模式 (dry_run=True): 待补齐 {total_updated} 条 | "
            f"当前缺失: assets={rem_assets}, fact_nodes={rem_facts}, memories={rem_mems}"
        )
    elif total_failed == 0:
        print(
            f"✅ 补齐完成: 本次更新 {total_updated} 条, 失败 0 条 | "
            f"剩余缺失: assets={rem_assets}, fact_nodes={rem_facts}, memories={rem_mems}"
        )
    elif total_updated > 0:
        print(
            f"⚠️ 部分补齐完成: 本次更新 {total_updated} 条, 失败 {total_failed} 条 | "
            f"剩余缺失: assets={rem_assets}, fact_nodes={rem_facts}, memories={rem_mems}"
        )
    else:
        print(
            f"❌ 补齐失败: 本次更新 0 条, 失败 {total_failed} 条 | "
            f"剩余缺失: assets={rem_assets}, fact_nodes={rem_facts}, memories={rem_mems}"
        )
    return 1 if total_failed > 0 else 0


if __name__ == "__main__":
    sys.exit(main())
