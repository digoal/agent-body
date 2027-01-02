#!/usr/bin/env python3
"""awaken_driver.v1 reference driver: Ollama Local Subconscious (0 Cloud Token).

When AGENT_BODY_AWAKEN_LIVE=1 and a local Ollama server responds, runs a single
compact JSON reflection prompt against OLLAMA_HOST; otherwise runs deterministic
offline evidence synthesis grounded strictly in the supplied impulse.evidence_refs.
"""

import json
import os
import sys
import urllib.request


def synthesize_offline(impulse: dict) -> dict:
    refs = list(impulse.get("evidence_refs") or [])
    conflicts = [r[len("conflict:") :] for r in refs if r.startswith("conflict:")]
    score = impulse.get("free_energy_before", 0.0)
    fp = impulse.get("impulse_fp", "ab-imp-unknown")
    if refs:
        anchor_list = ", ".join(refs[:4])
        summary = (
            f"本地潜意识复核 [{fp}] (F={score}): 主要张力集中在 {len(refs)} 处实证锚点 "
            f"({anchor_list})；建议优先闭环冲突并记录可复核逆熵动作。"
        )
        note = f"通过本地潜意识对 {anchor_list} 进行复核，已完成主要矛盾收敛建议。"
    else:
        summary = f"本地潜意识复核 [{fp}]: 当前无有效宿主实证锚点，不产生记忆结晶。"
        note = None
    return {
        "protocol_version": "awaken_driver.v1",
        "status": "ok",
        "monologue_summary": summary,
        "evidence_refs": refs[:8],
        "resolved_conflicts": conflicts[:4],
        "proposed_memory_note": note,
        "tokens_spent": 0,
        "driver_model": "ollama-local-offline-synthesis",
    }


def try_ollama_live(impulse: dict, max_tokens: int) -> dict | None:
    if os.environ.get("AGENT_BODY_AWAKEN_LIVE") != "1":
        return None
    host = os.environ.get("OLLAMA_HOST", "http://127.0.0.1:11434").rstrip("/")
    model = os.environ.get("AGENT_BODY_AWAKEN_MODEL", "qwen2.5:3b")
    prompt = (
        "你是 agent-body 的本地潜意识逆熵内核。只用一句紧凑中文指出主要矛盾与最小可验证动作：\n"
        f"{impulse.get('focus_question', '')}\n"
        f"evidence_refs={impulse.get('evidence_refs', [])}"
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
            "tokens_spent": 0,
            "driver_model": f"ollama:{model}",
        }
    except Exception:
        return None


def main() -> int:
    raw = sys.stdin.read()
    req = json.loads(raw) if raw.strip() else {}
    impulse = req.get("impulse") or {}
    max_tokens = int(req.get("max_tokens") or 256)
    out = try_ollama_live(impulse, max_tokens) or synthesize_offline(impulse)
    sys.stdout.write(json.dumps(out, ensure_ascii=False))
    return 0


if __name__ == "__main__":
    raise SystemExit(main())
