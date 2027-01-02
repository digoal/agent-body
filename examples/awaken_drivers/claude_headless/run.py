#!/usr/bin/env python3
"""awaken_driver.v1 reference driver: Claude Code headless single-turn active monologue."""

import json
import os
import shutil
import subprocess
import sys


def synthesize_offline(impulse: dict) -> dict:
    refs = list(impulse.get("evidence_refs") or [])
    conflicts = [r[len("conflict:") :] for r in refs if r.startswith("conflict:")]
    score = impulse.get("free_energy_before", 0.0)
    fp = impulse.get("impulse_fp", "ab-imp-unknown")
    if refs:
        anchor_list = ", ".join(refs[:4])
        summary = (
            f"Claude Headless 适配器离线推演 [{fp}] (F={score}): 已锁定实证锚点 {anchor_list}，"
            "建议按单步最小成本先闭环冲突记忆再核验自由能 ΔF；设 AGENT_BODY_AWAKEN_LIVE=1 启用真调用。"
        )
        note = f"Claude Headless 适配器针对 {anchor_list} 给出最小闭环逆熵建议。"
    else:
        summary = f"Claude Headless 适配器离线推演 [{fp}]: 无宿主实证锚点，拒绝空想结晶。"
        note = None
    return {
        "protocol_version": "awaken_driver.v1",
        "status": "ok",
        "monologue_summary": summary,
        "evidence_refs": refs[:8],
        "resolved_conflicts": conflicts[:4],
        "proposed_memory_note": note,
        "tokens_spent": 0,
        "driver_model": "claude-headless-offline-synthesis",
    }


def try_claude_live(impulse: dict) -> dict | None:
    if os.environ.get("AGENT_BODY_AWAKEN_LIVE") != "1":
        return None
    bin_path = shutil.which("claude")
    if not bin_path:
        return None
    prompt = (
        "仅依据以下宿主证据，用不超过200字中文给出主要矛盾与最小可验证逆熵动作，禁止泛泛而谈："
        f"{impulse.get('focus_question', '')} refs={impulse.get('evidence_refs', [])}"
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
        if proc.returncode != 0 or not text:
            return None
        refs = list(impulse.get("evidence_refs") or [])
        conflicts = [r[len("conflict:") :] for r in refs if r.startswith("conflict:")]
        return {
            "protocol_version": "awaken_driver.v1",
            "status": "ok",
            "monologue_summary": text[:480],
            "evidence_refs": refs[:8],
            "resolved_conflicts": conflicts[:4],
            "proposed_memory_note": text[:360],
            "tokens_spent": 650,
            "driver_model": "claude-headless-live",
        }
    except Exception:
        return None


def main() -> int:
    raw = sys.stdin.read()
    req = json.loads(raw) if raw.strip() else {}
    impulse = req.get("impulse") or {}
    out = try_claude_live(impulse) or synthesize_offline(impulse)
    sys.stdout.write(json.dumps(out, ensure_ascii=False))
    return 0


if __name__ == "__main__":
    raise SystemExit(main())
