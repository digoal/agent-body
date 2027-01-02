#!/usr/bin/env python3
"""awaken_driver.v1 reference driver: Claude Code headless single-turn active monologue.

Consumes hydrated `context_cards` (`SomaticContextCard`, <= 4 KiB redacted) so single-turn
active monologue reasons directly over verified memory/telemetry excerpts and emits
either keyed conflict archival or `coexist:<id_a>:<id_b>` orthogonal reconciliation.
"""

import json
import os
import shutil
import subprocess
import sys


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
    out: list[str] = []
    for card in cards[:limit]:
        if not isinstance(card, dict):
            continue
        rid = str(card.get("ref_id") or "")
        title = str(card.get("title") or "").strip()[:36]
        excerpt = str(card.get("excerpt") or "").replace("\n", " ").strip()[:64]
        out.append(f"{rid}《{title}》({excerpt})" if title and excerpt else (f"{rid}《{title}》" if title else rid))
    return [x for x in out if x]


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
        anchor_list = "；".join(digests) if digests else ", ".join(refs[:4])
        t_part = f" [{thread_hint}]" if thread_hint else ""
        summary = (
            f"Claude Headless 水合推演 [{fp} | {channel}]{t_part} (F={score}): 已核验 {anchor_list}，"
            "建议按单步最小成本先闭环冲突记忆再核验自由能 ΔF；设 AGENT_BODY_AWAKEN_LIVE=1 启用真调用。"
        )
        note = (
            f"[{channel}] Claude Headless 针对 {len(cards) or len(refs)} 项水合证据给出逆熵收敛建议"
            + (f" ({', '.join(actions)})。" if actions else "。")
        )
    else:
        summary = f"Claude Headless 适配器离线推演 [{fp}]: 无宿主实证锚点，拒绝空想结晶。"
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
        "driver_model": "claude-headless-v3-introspection",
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
        "driver_model": "claude-headless-live",
    }


def try_claude_live(impulse: dict, cards: list[dict], thread: dict) -> dict:
    bin_path = shutil.which("claude")
    if not bin_path:
        return make_error("claude CLI binary not found in PATH")
    digests = summarize_cards(cards, 4)
    thread_hint = summarize_thread(thread)
    prompt = (
        "仅依据以下宿主水合证据与连续内观线程，用不超过200字中文给出主要矛盾与最小可验证逆熵动作，禁止泛泛而谈："
        f"[{impulse.get('dominant_channel', 'conflict_reconciliation')}] "
        f"thread={thread_hint or 'genesis'} "
        f"{impulse.get('focus_question', '')} cards={digests or impulse.get('evidence_refs', [])}"
    )
    try:
        proc = subprocess.run(
            [bin_path, "-p", "--max-turns", "1", prompt],
            capture_output=True,
            text=True,
            timeout=18,
            check=False,
        )
        text = proc.stdout.strip()
        if proc.returncode != 0:
            err_detail = proc.stderr.strip() or text or "no error output"
            return make_error(f"claude exited with code {proc.returncode}: {err_detail}")
        if not text:
            return make_error("claude returned empty stdout")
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
            "tokens_spent": 0,
            "driver_model": "claude-headless-live",
        }
    except Exception as exc:
        return make_error(f"claude live call failed: {exc}")


def main() -> int:
    raw = sys.stdin.read()
    req = json.loads(raw) if raw.strip() else {}
    impulse = req.get("impulse") or {}
    cards = list(req.get("context_cards") or [])
    thread = req.get("introspection_thread") or {}
    if is_live_mode():
        out = try_claude_live(impulse, cards, thread)
        sys.stdout.write(json.dumps(out, ensure_ascii=False))
        return 0 if out.get("status") == "ok" else 1
    out = synthesize_offline(impulse, cards, thread)
    sys.stdout.write(json.dumps(out, ensure_ascii=False))
    return 0


if __name__ == "__main__":
    raise SystemExit(main())
