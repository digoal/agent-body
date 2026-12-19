// 记忆冲突/修订覆盖治理面板 (1:1:1 同源映射 MCP body_state(memory_conflicts | memory_override) & CLI `agent-body memory conflicts | override`)

function splitCsvIds(raw) {
  return (raw || "")
    .split(",")
    .map((s) => s.trim())
    .filter((s) => s.length > 0);
}

function renderConflictSideHtml(side, label) {
  if (!side) return "";
  const statusBadge = side.status === "active" ? "badge-green" : "badge-orange";
  const refs = (side.contradiction_refs || []).length
    ? `<span class="muted-text"> · 隔离关联: ${esc(side.contradiction_refs.join(", "))}</span>`
    : "";
  return `
    <div class="item-box" style="margin-top:6px;">
      <div class="item-top">
        <span class="badge">${esc(label)} · ${esc(side.memory_type || "memory")}</span>
        <span class="badge ${statusBadge}">${esc(side.status || "-")} · v${esc(side.version ?? 1)} · ${esc(side.trust_level || "-")}</span>
      </div>
      <div class="mono muted-text" style="font-size:11px;margin-bottom:3px;">${esc(side.id || "")}${refs}</div>
      <div>${esc(side.content || side.summary || "")}</div>
    </div>
  `;
}

function renderMemoryConflictCards(rep) {
  const conflicts = Array.isArray(rep?.conflicts) ? rep.conflicts : [];
  const quarantined = Array.isArray(rep?.quarantined) ? rep.quarantined : [];

  const pairCards = conflicts.map((c) => {
    const a = c.side_a || { id: c.memory_id_a, content: c.content_a, memory_type: "memory", version: 1, status: "active", trust_level: "-" };
    const b = c.side_b || { id: c.memory_id_b, content: c.content_b, memory_type: "memory", version: 1, status: "active", trust_level: "-" };
    const idA = a.id || "";
    const idB = b.id || "";
    const bothIds = [idA, idB].filter(Boolean).join(",");
    return `
      <div class="item-box mem-conflict-card" style="border-left:3px solid var(--orange,#f59e0b);margin-bottom:8px;">
        <div class="item-top">
          <span class="badge">⚡ 冲突对</span>
          <span class="muted-text">${esc(c.conflict_reason || "semantic_contradiction")}</span>
        </div>
        ${renderConflictSideHtml(a, "A")}
        ${renderConflictSideHtml(b, "B")}
        <div style="display:flex;gap:6px;flex-wrap:wrap;margin-top:8px;">
          <button class="btn btn-ghost btn-xs" data-ov-action="keep" data-winner="${esc(idA)}" data-retire="${esc(idB)}">✅ 以 A 覆盖胜出</button>
          <button class="btn btn-ghost btn-xs" data-ov-action="keep" data-winner="${esc(idB)}" data-retire="${esc(idA)}">✅ 以 B 覆盖胜出</button>
          <button class="btn btn-primary btn-xs" data-ov-action="prefill" data-targets="${esc(bothIds)}">✍️ 用新记忆覆盖双方</button>
        </div>
      </div>
    `;
  }).join("");

  const quarantineCards = quarantined.map((q) => {
    const qid = q.id || "";
    const peerIds = (q.contradiction_refs || []).join(",");
    const allIds = [qid, ...(q.contradiction_refs || [])].filter(Boolean).join(",");
    return `
      <div class="item-box mem-quarantine-card" style="border-left:3px solid var(--red,#ef4444);margin-bottom:8px;">
        <div class="item-top">
          <span class="badge">${esc(q.memory_type || "memory")} · v${esc(q.version ?? 1)}</span>
          <span class="muted-text">隔离区 · trust=${esc(q.trust_level || "-")} · demote=${esc(q.demote_count ?? 0)}</span>
        </div>
        <div class="mono muted-text" style="font-size:11px;margin-bottom:3px;">${esc(qid)}${peerIds ? ` ⇄ ${esc(peerIds)}` : ""}</div>
        <div>${esc(q.content_preview || q.summary || "")}</div>
        <div style="display:flex;gap:6px;flex-wrap:wrap;margin-top:8px;">
          <button class="btn btn-ghost btn-xs" data-ov-action="keep" data-winner="${esc(qid)}" data-retire="${esc(peerIds)}">✅ 晋升此条覆盖冲突方</button>
          <button class="btn btn-primary btn-xs" data-ov-action="prefill" data-targets="${esc(allIds)}">✍️ 修订覆盖</button>
        </div>
      </div>
    `;
  }).join("");

  if (!pairCards && !quarantineCards) {
    return `<div class="empty">当前无活跃语义矛盾对与隔离区记忆 🎉</div>`;
  }
  const sections = [];
  if (pairCards) sections.push(`<div class="muted-text" style="margin:6px 0 4px;font-weight:600;">活跃矛盾对 (${conflicts.length})</div>${pairCards}`);
  if (quarantineCards) sections.push(`<div class="muted-text" style="margin:8px 0 4px;font-weight:600;">隔离区记忆 (${quarantined.length})</div>${quarantineCards}`);
  return sections.join("");
}

function prefillMemoryOverrideTargets(targetsCsv) {
  const el = document.getElementById("mem-ov-targets");
  if (el) {
    el.value = targetsCsv || "";
    el.focus();
  }
  document.getElementById("mem-ov-content")?.scrollIntoView({ behavior: "smooth", block: "nearest" });
}

async function overrideKeepWinner(winnerId, retireIdsCsv) {
  if (!winnerId) return;
  const retire_ids = splitCsvIds(retireIdsCsv).filter((id) => id !== winnerId);
  const payload = { mode: "keep_existing", winner_id: winnerId, retire_ids };
  const out = document.getElementById("mem-audit-result");
  try {
    const res = await apiPost("/api/v1/memories/override", payload);
    const retireArgs = retire_ids.map((id) => ` --retire ${id}`).join("");
    mirrorBlackScreen(
      `agent-body memory override --keep ${winnerId}${retireArgs}`,
      "body_state",
      { action: "memory_override", override_mode: "keep_existing", winner_id: winnerId, retire_ids }
    );
    const banner = `<div class="item-box" style="border-left:3px solid var(--green,#10b981);margin-bottom:8px;">
      <strong>覆盖完成 (${esc(res.action_taken)})</strong>：权威 ID <code>${esc(res.canonical_memory_id)}</code> (v${esc(res.canonical_version)}, trust=${esc(res.canonical_trust_level)}) · 淘汰 ${(res.retired_ids || []).length} 条 · 解封 ${(res.unblocked_ids || []).length} 条
    </div>`;
    const refreshed = await apiGet("/api/v1/memories/conflicts?limit=50");
    if (out) out.innerHTML = `${banner}${renderMemoryConflictCards(refreshed)}${rawJsonDrawer(res, "查看覆盖结果 JSON")}`;
    loadGovernance?.();
  } catch (e) {
    if (out) out.innerHTML = `<div class="empty">覆盖失败: ${esc(e.message)}</div>`;
  }
}

async function runMemoryConflicts() {
  const out = document.getElementById("mem-audit-result");
  try {
    const rep = await apiGet("/api/v1/memories/conflicts?limit=50");
    mirrorBlackScreen("agent-body memory conflicts", "body_state", { action: "memory_conflicts", limit: 50 });
    if (out) {
      out.innerHTML = `
        <div class="summary-kpi-row">
          <div class="summary-kpi"><span class="sk-label">活跃矛盾对</span><span class="sk-val c-orange">${rep.conflict_count ?? 0}</span></div>
          <div class="summary-kpi"><span class="sk-label">隔离区记忆</span><span class="sk-val">${rep.quarantined_count ?? 0}</span></div>
        </div>
        ${renderMemoryConflictCards(rep)}
        ${rawJsonDrawer(rep, "查看冲突/隔离明细 JSON")}
      `;
    }
  } catch (e) {
    if (out) out.innerHTML = `<div class="empty">${esc(e.message)}</div>`;
  }
}

async function runMemoryOverrideSubmit() {
  const supersedes_ids = splitCsvIds(document.getElementById("mem-ov-targets")?.value || "");
  const memory_type = document.getElementById("mem-ov-type")?.value || "decision";
  const trust_level = document.getElementById("mem-ov-trust")?.value || "high";
  const content = (document.getElementById("mem-ov-content")?.value || "").trim();
  const reason = (document.getElementById("mem-ov-reason")?.value || "").trim() || null;
  const evidence_refs = splitCsvIds(document.getElementById("mem-ov-evidence")?.value || "");
  if (!supersedes_ids.length) return alert("请填写至少一个被覆盖的 memory_id (逗号分隔)");
  if (!content) return alert("请填写新的权威正确记忆内容");

  const payload = {
    mode: "replace_with_new",
    supersedes_ids,
    memory_type,
    trust_level,
    content,
    reason,
    evidence_refs,
  };
  const out = document.getElementById("mem-audit-result");
  try {
    const res = await apiPost("/api/v1/memories/override", payload);
    const supArgs = supersedes_ids.map((id) => ` --supersede ${id}`).join("");
    const evArgs = evidence_refs.map((ev) => ` --evidence ${ev}`).join("");
    mirrorBlackScreen(
      `agent-body memory override${supArgs} --type ${memory_type} --content "${content}"${evArgs}`,
      "body_state",
      { action: "memory_override", override_mode: "replace_with_new", supersedes_ids, memory_type, trust_level, content, evidence_refs, reason }
    );
    if (document.getElementById("mem-ov-content")) document.getElementById("mem-ov-content").value = "";
    if (document.getElementById("mem-ov-targets")) document.getElementById("mem-ov-targets").value = "";
    if (document.getElementById("mem-ov-reason")) document.getElementById("mem-ov-reason").value = "";
    if (document.getElementById("mem-ov-evidence")) document.getElementById("mem-ov-evidence").value = "";
    const banner = `<div class="item-box" style="border-left:3px solid var(--green,#10b981);margin-bottom:8px;">
      <strong>新权威记忆已覆盖 (${esc(res.action_taken)})</strong>：<code>${esc(res.canonical_memory_id)}</code> (v${esc(res.canonical_version)}, trust=${esc(res.canonical_trust_level)}) · 淘汰 ${(res.retired_ids || []).length} 条 · 解封 ${(res.unblocked_ids || []).length} 条
    </div>`;
    const refreshed = await apiGet("/api/v1/memories/conflicts?limit=50");
    if (out) out.innerHTML = `${banner}${renderMemoryConflictCards(refreshed)}${rawJsonDrawer(res, "查看覆盖结果 JSON")}`;
    loadGovernance?.();
  } catch (e) {
    if (out) out.innerHTML = `<div class="empty">覆盖失败: ${esc(e.message)}</div>`;
  }
}

document.addEventListener("click", (evt) => {
  const btn = evt.target?.closest?.("[data-ov-action]");
  if (!btn) return;
  const action = btn.getAttribute("data-ov-action");
  if (action === "keep") {
    overrideKeepWinner(btn.getAttribute("data-winner") || "", btn.getAttribute("data-retire") || "");
  } else if (action === "prefill") {
    prefillMemoryOverrideTargets(btn.getAttribute("data-targets") || "");
  }
});
