#!/usr/bin/env python3
"""fde_plugin.v1 reference plugin: doc_parser (kind = parser).

Pure Python 3 stdlib. Converts raw text, Markdown, CSV, or HTML input
(from params.text or params.input_path) into normalized corpus_items.
"""

import csv
import io
import json
import os
import re
import sys
from html.parser import HTMLParser


class _TextExtractor(HTMLParser):
    def __init__(self) -> None:
        super().__init__()
        self._skip_depth = 0
        self._parts = []

    def handle_starttag(self, tag: str, attrs) -> None:
        if tag.lower() in ("script", "style"):
            self._skip_depth += 1
        elif tag.lower() in ("p", "div", "br", "li", "tr", "h1", "h2", "h3", "h4"):
            self._parts.append("\n")

    def handle_endtag(self, tag: str) -> None:
        if tag.lower() in ("script", "style") and self._skip_depth > 0:
            self._skip_depth -= 1

    def handle_data(self, data: str) -> None:
        if self._skip_depth == 0:
            self._parts.append(data)

    def get_text(self) -> str:
        raw = "".join(self._parts)
        return re.sub(r"\n{3,}", "\n\n", raw).strip()


def _sanitize_id(raw: str, fallback: str) -> str:
    cleaned = re.sub(r"[^a-zA-Z0-9_-]+", "-", raw.strip().lower()).strip("-")
    return cleaned[:64] if cleaned else fallback


def _csv_to_markdown(raw: str) -> str:
    reader = csv.reader(io.StringIO(raw))
    rows = [r for r in reader if any(cell.strip() for cell in r)]
    if not rows:
        return ""
    header = [c.strip() for c in rows[0]]
    lines = [
        "| " + " | ".join(header) + " |",
        "| " + " | ".join("---" for _ in header) + " |",
    ]
    for row in rows[1:]:
        padded = [row[i].strip() if i < len(row) else "" for i in range(len(header))]
        lines.append("| " + " | ".join(padded) + " |")
    return "\n".join(lines)


def _strip_html(raw: str) -> str:
    parser = _TextExtractor()
    parser.feed(raw)
    return parser.get_text()


def main() -> int:
    try:
        req = json.load(sys.stdin)
    except Exception as exc:
        print(json.dumps({"ok": False, "summary": f"invalid request json: {exc}"}))
        return 1

    params = req.get("params") or {}
    raw_text = params.get("text")
    input_path = params.get("input_path")
    fmt = str(params.get("format") or "").strip().lower()
    slot = str(params.get("slot") or "sop").strip().lower()
    if slot not in ("sop", "doc"):
        slot = "sop"
    base_name = str(params.get("id") or "parsed-doc")

    if raw_text is None and input_path:
        if not os.path.isfile(input_path):
            print(json.dumps({"ok": False, "summary": f"input_path not found: {input_path}"}))
            return 1
        with open(input_path, "r", encoding="utf-8", errors="replace") as f:
            raw_text = f.read()
        if not fmt:
            ext = os.path.splitext(input_path)[1].lower()
            if ext == ".csv":
                fmt = "csv"
            elif ext in (".html", ".htm"):
                fmt = "html"
            elif ext in (".md", ".markdown"):
                fmt = "markdown"
        if not params.get("id"):
            base_name = os.path.splitext(os.path.basename(input_path))[0]

    if raw_text is None:
        raw_text = ""
    raw_text = str(raw_text)

    if not fmt:
        if "<html" in raw_text.lower() or "<body" in raw_text.lower() or re.search(r"<[a-z]+[^>]*>.*</[a-z]+>", raw_text, re.I | re.S):
            fmt = "html"
        elif raw_text.lstrip().startswith("#"):
            fmt = "markdown"
        else:
            fmt = "text"

    if fmt == "html":
        normalized = _strip_html(raw_text)
    elif fmt == "csv":
        normalized = _csv_to_markdown(raw_text)
    else:
        normalized = raw_text.replace("\r\n", "\n").strip()

    item_id = _sanitize_id(base_name, "parsed-doc")
    items = []
    if normalized:
        items.append({
            "id": item_id,
            "slot": slot,
            "filename": f"{item_id}.md",
            "content": normalized,
        })

    resp = {
        "ok": True,
        "summary": f"parsed {len(items)} corpus item(s) as {fmt}",
        "corpus_items": items,
        "fact_nodes": [],
        "fact_edges": [],
        "exam_cases": [],
    }
    print(json.dumps(resp, ensure_ascii=False))
    return 0


if __name__ == "__main__":
    raise SystemExit(main())
