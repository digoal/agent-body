#!/usr/bin/env python3
"""awaken_driver.v1 reference driver: Ollama Local Subconscious (0 Cloud Token).

Consumes hydrated SomaticContextCard entries (`context_cards`, <= 4 KiB redacted
by agent-body Core) alongside `impulse` so local reasoning grounds in real memory
excerpts, friction telemetry, and orthogonal vs. keyed conflict evidence instead
of blind UUIDs. When AGENT_BODY_AWAKEN_LIVE=1 and OLLAMA_HOST responds, executes
a single bounded reflection prompt; otherwise performs deterministic evidence synthesis.
"""

import json
import os
import sys
import urllib.request


def derive_conflict_actions(refs: list[str], cards: list[dict]) -> list[str]:
    actions: list[str] = []
    for ref in refs:
        if ref.startswith("conflict:"):
            key = ref[len("conflict:") :].strip()
            if key and key not in actions:
                actions.append(key)

    mem_cards: dict[str, dict] = {}
    for card in cards:
        if not isinstance(card, dict):
            continue
        rid = str(card.get("ref_id") or "")
        mid = rid[len("mem:") :] if rid.startswith("mem:") else rid
        if mid:
            mem_cards[mid] = card
        for tag in card.get("tags") or []:
            t = str(tag)
            if t.startswith("conflict:"):
                key = t[len("conflict:") :].strip()
                if key and key not in actions:
                    actions.append(key)

    seen_pairs: set[tuple[str, str]] = set()
    for mid, card in mem_cards.items():
        if card.get("kind") != "memory_conflict":
            continue
        tags_a = {
            str(t)[len("conflict:") :].strip()
            for t in (card.get("tags") or [])
            if str(t).startswith("conflict:")
        }
        for peer in card.get("conflict_peers") or []:
            pid = str(peer).strip()
            if not pid or pid == mid:
                continue
            pair = (mid, pid) if mid < pid else (pid, mid)
            if pair in seen_pairs:
                continue
            seen_pairs.add(pair)
            peer_card = mem_cards.get(pid)
            tags_b = {
                str(t)[len("conflict:") :].strip()
                for t in ((peer_card or {}).get("tags") or [])
                if str(t).startswith("conflict:")
            }
            if tags_a & tags_b:
                for shared in sorted(tags_a & tags_b):
                    ck = f"conflict:{shared}"
                    if shared and ck not in actions and shared not in actions:
                        actions.append(ck)
            elif not tags_a and not tags_b and peer_card is not None:
                proposal = f"coexist:{pair[0]}:{pair[1]}"
                if proposal not in actions:
                    actions.append(proposal)
    return actions[:6]


def derive_expected_prediction(actions: list[str], refs: list[str]) -> str | None:
    for act in actions:
        if act.startswith("coexist:"):
            return f"memory_pair_unlinked:{act[len('coexist:'):]}"
        if act.startswith("conflict:"):
            return f"zero_conflicts:{act[len('conflict:'):]}"
    for r in refs:
        if r.startswith("conflict:"):
            return f"zero_conflicts:{r[len('conflict:'):]}"
    return None


def summarize_thread(thread: dict) -> str:
    if not isinstance(thread, dict):
        return ""
    tid = str(thread.get("thread_continuity_id") or "").strip()
    open_h = list(thread.get("open_hypotheses") or [])
    fals_h = list(thread.get("recent_falsifications") or [])
    parts = []
    if tid:
        parts.append(f"thread={tid}")
    if open_h:
        parts.append(f"pending_hyp={len(open_h)}")
    if fals_h:
        parts.append(f"falsified={len(fals_h)}")
    return ", ".join(parts)


def summarize_cards(cards: list[dict], limit: int = 3) -> list[str]:
    digests: list[str] = []
    for card in cards[:limit]:
        if not isinstance(card, dict):
            continue
        rid = str(card.get("ref_id") or "")
        title = str(card.get("title") or "").strip()[:36]
        excerpt = str(card.get("excerpt") or "").replace("\n", " ").strip()[:68]
        if title and excerpt and excerpt != title:
            digests.append(f"{rid}《{title}》({excerpt})")
        elif title:
            digests.append(f"{rid}《{title}》")
        elif rid:
            digests.append(rid)
    return digests


def synthesize_offline(impulse: dict, cards: list[dict], thread: dict) -> dict:
    refs = list(impulse.get("evidence_refs") or [])
    actions = derive_conflict_actions(refs, cards)
    prediction = derive_expected_prediction(actions, refs)
    thread_hint = summarize_thread(thread)
    score = impulse.get("free_energy_before", 0.0)
    fp = impulse.get("impulse_fp", "ab-imp-unknown")
    channel = str(impulse.get("dominant_channel") or "conflict_reconciliation")
    digests = summarize_cards(cards, 3)

    if refs:
        evidence_brief = "；".join(digests) if digests else ", ".join(refs[:4])
        action_hint = (
            f"执行冲突收敛动作 [{', '.join(actions)}]"
            if actions
            else "保持证据追踪并在下轮脉冲复核自由能降幅"
        )
        t_part = f" [{thread_hint}]" if thread_hint else ""
        summary = (
            f"本地潜意识复核 [{fp} | {channel}]{t_part} (F={score}): 基于水合证据 {evidence_brief}，"
            f"建议{action_hint}。"
        )
        note = (
            f"[{channel}] 本地潜意识已核验 {len(cards) or len(refs)} 项宿主实证锚点"
            + (f"，完成 {', '.join(actions)} 对账收敛。" if actions else "，建议按最小改动闭环主要矛盾。")
        )
    else:
        summary = f"本地潜意识复核 [{fp}]: 当前无有效宿主实证锚点，不产生记忆结晶。"
        note = None
    return {
        "protocol_version": "awaken_driver.v1",
        "status": "ok",
        "monologue_summary": summary[:480],
        "evidence_refs": refs[:8],
        "resolved_conflicts": actions[:4],
        "proposed_memory_note": note[:360] if note else None,
        "expected_prediction": prediction,
        "tokens_spent": 0,
        "driver_model": "ollama-local-v3-introspection",
    }


def is_live_mode() -> bool:
    return (
        os.environ.get("AGENT_BODY_AWAKEN_LIVE") == "1"
        or os.environ.get("LIVE") == "1"
    )


def make_error(msg: str) -> dict:
    return {
        "protocol_version": "awaken_driver.v1",
        "status": "error",
        "error": msg[:400],
        "monologue_summary": "",
        "evidence_refs": [],
        "resolved_conflicts": [],
        "proposed_memory_note": None,
        "expected_prediction": None,
        "tokens_spent": 0,
        "driver_model": "ollama-local-v3-introspection",
    }


def try_ollama_live(impulse: dict, cards: list[dict], thread: dict, max_tokens: int) -> dict:
    host = os.environ.get("OLLAMA_HOST", "http://127.0.0.1:11434").rstrip("/")
    model = os.environ.get("AGENT_BODY_AWAKEN_MODEL", "qwen2.5:3b")
    digests = summarize_cards(cards, 4)
    thread_hint = summarize_thread(thread)
    prompt = (
        "你是 agent-body 的本地潜意识逆熵内核。仅依据给定具身水合证据与连续内观线程，用一句紧凑中文指出主要矛盾与最小可验证动作：\n"
        f"channel={impulse.get('dominant_channel', 'conflict_reconciliation')}\n"
        f"thread={thread_hint or 'genesis'}\n"
        f"question={impulse.get('focus_question', '')}\n"
        f"context_cards={digests or impulse.get('evidence_refs', [])}"
    )
    payload = json.dumps(
        {
            "model": model,
            "prompt": prompt,
            "stream": False,
            "options": {"num_predict": min(int(max_tokens or 256), 256)},
        }
    ).encode("utf-8")
    req = urllib.request.Request(
        f"{host}/api/generate",
        data=payload,
        headers={"Content-Type": "application/json"},
        method="POST",
    )
    try:
        with urllib.request.urlopen(req, timeout=8) as resp:
            data = json.loads(resp.read().decode("utf-8"))
        text = str(data.get("response", "")).strip()
        if not text:
            return make_error(f"ollama returned empty response from {host} (model={model})")
        prompt_tok = int(data.get("prompt_eval_count") or 0)
        eval_tok = int(data.get("eval_count") or 0)
        actual_tokens = prompt_tok + eval_tok
        refs = list(impulse.get("evidence_refs") or [])
        actions = derive_conflict_actions(refs, cards)
        return {
            "protocol_version": "awaken_driver.v1",
            "status": "ok",
            "monologue_summary": text[:480],
            "evidence_refs": refs[:8],
            "resolved_conflicts": actions[:4],
            "proposed_memory_note": text[:360],
            "expected_prediction": derive_expected_prediction(actions, refs),
            "tokens_spent": actual_tokens,
            "driver_model": f"ollama:{model}",
        }
    except Exception as exc:
        return make_error(f"ollama live call failed ({host}, model={model}): {exc}")


def main() -> int:
    raw = sys.stdin.read()
    req = json.loads(raw) if raw.strip() else {}
    impulse = req.get("impulse") or {}
    cards = list(req.get("context_cards") or [])
    thread = req.get("introspection_thread") or {}
    max_tokens = int(req.get("max_tokens") or 256)
    if is_live_mode():
        out = try_ollama_live(impulse, cards, thread, max_tokens)
        sys.stdout.write(json.dumps(out, ensure_ascii=False))
        return 0 if out.get("status") == "ok" else 1
    out = synthesize_offline(impulse, cards, thread)
    sys.stdout.write(json.dumps(out, ensure_ascii=False))
    return 0


if __name__ == "__main__":
    raise SystemExit(main())
