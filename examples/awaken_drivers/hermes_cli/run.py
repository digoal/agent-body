#!/usr/bin/env python3
"""awaken_driver.v1 reference driver: Hermes CLI headless single-turn reflection adapter."""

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
            f"Hermes CLI 适配器离线综合 [{fp}] (F={score}): 基于 {anchor_list} "
            "提炼出最小可验证逆熵步骤；设置 AGENT_BODY_AWAKEN_LIVE=1 可直连本机 hermes。"
        )
        note = f"Hermes CLI 适配器围绕 {anchor_list} 形成待验证逆熵行动项。"
    else:
        summary = f"Hermes CLI 适配器离线综合 [{fp}]: 缺少实证锚点，保持静息。"
        note = None
    return {
        "protocol_version": "awaken_driver.v1",
        "status": "ok",
        "monologue_summary": summary,
        "evidence_refs": refs[:8],
        "resolved_conflicts": conflicts[:4],
        "proposed_memory_note": note,
        "tokens_spent": 0,
        "driver_model": "hermes-cli-offline-synthesis",
    }


def try_hermes_live(impulse: dict) -> dict | None:
    if os.environ.get("AGENT_BODY_AWAKEN_LIVE") != "1":
        return None
    bin_path = shutil.which("hermes")
    if not bin_path:
        return None
    prompt = (
        "请用不超过180字中文回答主要矛盾与最小可验证逆熵动作（仅依据给定证据）："
        f"{impulse.get('focus_question', '')} refs={impulse.get('evidence_refs', [])}"
    )
    try:
        proc = subprocess.run(
            [bin_path, "chat", "-q", prompt],
            capture_output=True,
            text=True,
            timeout=15,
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
            "tokens_spent": 480,
            "driver_model": "hermes-cli-live",
        }
    except Exception:
        return None


def main() -> int:
    raw = sys.stdin.read()
    req = json.loads(raw) if raw.strip() else {}
    impulse = req.get("impulse") or {}
    out = try_hermes_live(impulse) or synthesize_offline(impulse)
    sys.stdout.write(json.dumps(out, ensure_ascii=False))
    return 0


if __name__ == "__main__":
    raise SystemExit(main())
