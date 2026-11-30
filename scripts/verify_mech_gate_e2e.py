#!/usr/bin/env python3
"""Phase 98 机制级随机实验 —— 实机端到端验证（合成场景）

验证链：
  1. 实验开启 → 命中 Token 守卫 → 写入分配状态 + 干预账本
  2. 立即臂会话：守卫照常生效（返回切片 overwrite）
  3. 延迟臂会话：守卫被搁置（返回纯 allow，无 overwrite）→ 干预账本记 applied=false
  4. 延迟时长下限：配置 60s 被强制抬到 360s（结局窗 300s + 60s）
  5. 实验关闭：行为与开启前完全一致，且不产生任何分配/账本
  6. CLI 报告可跑、字段齐备（表格 + --json）

用法：
  python3 scripts/verify_mech_gate_e2e.py
  # 需要先 `cargo build` 产出 target/debug/agent-body
"""

from __future__ import annotations

import hashlib
import json
import os
import shutil
import subprocess
import tempfile
import sys
from pathlib import Path

REPO = Path(__file__).resolve().parent.parent
BIN = REPO / "target/debug/agent-body"
if not BIN.exists():
    BIN = REPO / "target/release/agent-body"
WORK = Path(tempfile.gettempdir()) / "agent-body-mech-gate-e2e"
STATE = WORK / "mech_state"
LEDGER = WORK / "mech_interventions.jsonl"
SALT = "e2e-v1"

FAILURES: list[str] = []


def check(cond: bool, label: str) -> None:
    print(f"  {'✅' if cond else '❌'} {label}")
    if not cond:
        FAILURES.append(label)


def arm_of(conv_id: str, mech: str, pct: int = 50) -> str:
    digest = hashlib.sha256(f"{SALT}|{mech}|{conv_id}".encode()).hexdigest()
    score = int(digest[:8], 16) % 100
    return "control" if score < pct else "treatment"


def write_config(path: Path, enabled: bool, defer: int = 600) -> None:
    path.write_text(
        f"""data_dir = "{WORK}/data"
db_path = "{WORK}/data/body.db"
api_port = 19527
api_bind = "127.0.0.1"

[runtime]
mode = "body_only"
token_guard_mech_ab_enabled = {str(enabled).lower()}
token_guard_mech_ab_control_pct = 50
token_guard_mech_ab_defer_seconds = {defer}
token_guard_mech_ab_salt = "{SALT}"
token_guard_mech_ab_mechanisms = "guard,distill,read_ledger"
""",
        encoding="utf-8",
    )


def run_bridge(cfg: Path, conv: str, tool: str, args: dict) -> dict:
    payload = {
        "conversationId": conv,
        "cwd": str(WORK),
        "toolCall": {"name": tool, "args": args},
    }
    env = {
        **os.environ,
        "AGENT_BODY_MECH_DIR": str(STATE),
        "AGENT_BODY_MECH_INTERVENTIONS": str(LEDGER),
    }
    proc = subprocess.run(
        [str(BIN), "--config", str(cfg), "hooks", "bridge", "pre_tool", "--client", "agy"],
        input=json.dumps(payload),
        capture_output=True,
        text=True,
        env=env,
        timeout=60,
    )
    out = (proc.stdout or "").strip()
    try:
        return json.loads(out)
    except json.JSONDecodeError:
        return {"_raw": out, "_stderr": proc.stderr[-800:], "_code": proc.returncode}


def main() -> int:
    if not BIN.exists():
        print(f"❌ 未找到二进制 {BIN}")
        return 1
    shutil.rmtree(WORK, ignore_errors=True)
    WORK.mkdir(parents=True, exist_ok=True)
    STATE.mkdir(parents=True, exist_ok=True)

    big = WORK / "big.txt"
    big.write_text("\n".join(f"line {i} " + "x" * 60 for i in range(3000)) + "\n", encoding="utf-8")

    cfg_on = WORK / "config_on.toml"
    write_config(cfg_on, True, defer=60)  # 故意配置 60s，验证程序下限抬升
    cfg_off = WORK / "config_off.toml"
    write_config(cfg_off, False)

    print("【1】查找立即臂 / 延迟臂会话（确定性分组）")
    conv_t = conv_c = None
    for i in range(200):
        cand = f"e2e-conv-{i}"
        if arm_of(cand, "guard") == "treatment" and conv_t is None:
            conv_t = cand
        elif arm_of(cand, "guard") == "control" and conv_c is None:
            conv_c = cand
        if conv_t and conv_c:
            break
    check(conv_t is not None and conv_c is not None, f"找到立即臂 {conv_t} / 延迟臂 {conv_c}")
    check(arm_of(conv_t, "guard") == "treatment", "立即臂会话分组可复算")
    check(arm_of(conv_c, "guard") == "control", "延迟臂会话分组可复算")

    print("【2】立即臂：守卫照常生效")
    res_t = run_bridge(cfg_on, conv_t, "read_file", {"path": str(big)})
    check("overwrite" in res_t, f"立即臂返回切片 overwrite（实际={json.dumps(res_t, ensure_ascii=False)[:160]}）")

    print("【3】延迟臂：守卫被搁置（不生效）")
    res_c = run_bridge(cfg_on, conv_c, "read_file", {"path": str(big)})
    check("overwrite" not in res_c, f"延迟臂无 overwrite（实际={json.dumps(res_c, ensure_ascii=False)[:160]}）")
    check(res_c.get("decision") == "allow", "延迟臂放行（不是 deny）")

    print("【4】分配状态与干预账本")
    st_t = STATE / f"{conv_t}__guard.json"
    st_c = STATE / f"{conv_c}__guard.json"
    check(st_t.exists() and st_c.exists(), "两侧均写入分配状态文件")
    if st_t.exists() and st_c.exists():
        a_t = json.loads(st_t.read_text())
        a_c = json.loads(st_c.read_text())
        check(a_t["arm"] == "treatment" and a_c["arm"] == "control", "分配状态臂别正确")
        check(a_t["status"] == "delivered" and a_c["status"] == "deferred", "分配状态状态位正确")
        check(
            a_c["deliver_at"] - a_c["assigned_ts"] == 360,
            f"延迟时长被强制抬到下限 360s（实际 {a_c['deliver_at'] - a_c['assigned_ts']}s）",
        )
        check(a_c["deliver_at"] - a_c["assigned_ts"] > 300, "延迟时长 > 结局窗 300s")

    lines = [json.loads(x) for x in LEDGER.read_text().splitlines() if x.strip()] if LEDGER.exists() else []
    check(len(lines) >= 2, f"干预账本写入 {len(lines)} 行")
    it = [x for x in lines if x["conv_id"] == conv_t]
    ic = [x for x in lines if x["conv_id"] == conv_c]
    check(len(it) >= 1 and it[0]["applied"] is True, "立即臂干预记为 applied=true")
    check(len(ic) >= 1 and ic[0]["applied"] is False, "延迟臂干预记为 applied=false（被搁置）")
    check(
        len(ic) >= 1 and ic[0]["estimated_saved_bytes"] > 0,
        f"延迟臂仍记录本可节省字节（反事实数据源）：{ic[0]['estimated_saved_bytes'] if ic else 0}",
    )

    print("【5】延迟到期后自动恢复生效（延迟而非剥夺）")
    st_c_obj = json.loads(st_c.read_text())
    st_c_obj["deliver_at"] = 1  # 模拟已到期
    st_c.write_text(json.dumps(st_c_obj))
    res_c2 = run_bridge(cfg_on, conv_c, "read_file", {"path": str(big)})
    check("overwrite" in res_c2, "延迟臂到期后守卫自动恢复生效")
    check(json.loads(st_c.read_text())["status"] == "delivered", "到期后状态位翻为 delivered")

    print("【6】实验关闭：行为与未开实验一致")
    shutil.rmtree(STATE, ignore_errors=True)
    STATE.mkdir(parents=True, exist_ok=True)
    LEDGER.unlink(missing_ok=True)
    res_off = run_bridge(cfg_off, conv_c, "read_file", {"path": str(big)})
    check("overwrite" in res_off, "关闭实验时守卫照常生效")
    check(
        not any(STATE.iterdir()) if STATE.exists() else True,
        "关闭实验时不写分配状态（零副作用）",
    )
    check(not LEDGER.exists(), "关闭实验时不写干预账本（零副作用）")

    print("【7】CLI 报告可跑且字段齐备")
    proc = subprocess.run(
        [str(BIN), "--config", str(cfg_on), "audit", "eagle", "mechanism", "--days", "7"],
        capture_output=True,
        text=True,
        timeout=120,
        env={**os.environ, "AGENT_BODY_MECH_DIR": str(STATE), "AGENT_BODY_MECH_INTERVENTIONS": str(LEDGER)},
    )
    out = proc.stdout
    check(proc.returncode == 0, f"CLI 退出码 0（实际 {proc.returncode}）")
    for token in ("随机化因果效应 ATE", "干净对比", "本体反事实估算", "安慰剂", "偏差", "诚实性纪律"):
        check(token in out, f"CLI 输出含「{token}」")

    proc = subprocess.run(
        [str(BIN), "--config", str(cfg_on), "audit", "eagle", "mechanism", "--days", "7", "--json"],
        capture_output=True,
        text=True,
        timeout=120,
        env={**os.environ, "AGENT_BODY_MECH_DIR": str(STATE), "AGENT_BODY_MECH_INTERVENTIONS": str(LEDGER)},
    )
    check(proc.returncode == 0, "CLI --json 退出码 0")
    try:
        rep = json.loads(proc.stdout)
        for key in ("scope", "summary", "discipline", "records", "truncated", "basis_note"):
            check(key in rep, f"JSON 顶层键「{key}」存在")
        check(len(rep["discipline"]) == 12, f"纪律条数 = 12（实际 {len(rep['discipline'])}）")
    except json.JSONDecodeError as e:
        check(False, f"CLI --json 可解析：{e}")

    print("【8】生产账本零污染（测试二进制守卫）")
    prod = Path(os.path.expanduser("~/.agent-body/mech_interventions.jsonl"))
    check(not prod.exists() or prod.stat().st_size == 0, "生产干预账本未被本次验证写入")

    print()
    if FAILURES:
        print(f"❌ 实机验证失败 {len(FAILURES)} 项：")
        for f in FAILURES:
            print(f"   - {f}")
        return 1
    print("✅ Phase 98 机制级随机实验：实机端到端验证全部通过")
    return 0


if __name__ == "__main__":
    sys.exit(main())
