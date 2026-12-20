// 记忆品质治理与摘要明细下钻面板 (1:1:1 同源映射 MCP body_state(memory_detail|memory_quality|memory_boost|memory_downweight|memory_govern) & CLI `agent-body memory ...`)

function tierBadgeClass(tier) {
  if (tier === "golden") return "badge-green";
  if (tier === "healthy") return "";
  if (tier === "cooling") return "badge-orange";
  return "badge-red";
}

async function runMemoryQuality(tier = "") {
  const out = document.getElementById("mem-audit-result");
  const qs = tier ? `?tier=${encodeURIComponent(tier)}&limit=50` : "?limit=50";
  try {
    const rep = await apiGet(`/api/v1/memories/quality${qs}`);
    const cli = tier ? `agent-body memory quality --tier ${tier}` : "agent-body memory quality";
    mirrorBlackScreen(cli, "body_state", { action: "memory_quality", tier: tier || undefined, limit: 50 });
    const tc = rep.tier_counts || {};
    const cards = (rep.items || []).map((item) => {
      const prot = item.protected ? `<span class="badge badge-green">🛡 保护</span>` : "";
      const warn = item.recommended_action && item.recommended_action !== "keep"
        ? `<span class="badge badge-orange">${esc(item.recommended_action)}</span>`
        : "";
      return `
        <div class="item-box" style="margin-bottom:6px;">
          <div class="item-top">
            <span class="badge ${tierBadgeClass(item.tier)}">${esc(item.tier)} · ${Number(item.score || 0).toFixed(3)}</span>
            <span>${prot} ${warn}</span>
          </div>
          <div class="mono muted-text" style="font-size:11px;margin:2px 0;">
            ${esc(item.memory_id)} · w=${Number(item.weight || 0).toFixed(2)} · trust=${esc(item.trust_level)} · hits=${esc(item.access_count ?? 0)} · +${esc(item.boost_count ?? 0)}/-${esc(item.penalize_count ?? 0)}
          </div>
          <div style="margin-bottom:4px;">${esc(item.summary_preview || "")}</div>
          <div style="display:flex;gap:6px;flex-wrap:wrap;">
            <button class="btn btn-ghost btn-xs" data-mgov-action="detail" data-mid="${esc(item.memory_id)}">🔍 明细/下钻</button>
            <button class="btn btn-ghost btn-xs" data-mgov-action="boost" data-mid="${esc(item.memory_id)}">⬆️ 加权</button>
            <button class="btn btn-ghost btn-xs" data-mgov-action="downweight" data-mid="${esc(item.memory_id)}">⬇️ 降权</button>
          </div>
        </div>
      `;
    }).join("");
    if (out) {
      out.innerHTML = `
        <div class="summary-kpi-row">
          <div class="summary-kpi"><span class="sk-label">活跃/均分</span><span class="sk-val">${esc(rep.total_active ?? 0)} / ${Number(rep.avg_score || 0).toFixed(2)}</span></div>
          <div class="summary-kpi"><span class="sk-label">黄金</span><span class="sk-val c-green">${esc(tc.golden ?? 0)}</span></div>
          <div class="summary-kpi"><span class="sk-label">健康/降温</span><span class="sk-val">${esc(tc.healthy ?? 0)} / ${esc(tc.cooling ?? 0)}</span></div>
          <div class="summary-kpi"><span class="sk-label">低质</span><span class="sk-val c-orange">${esc(tc.low ?? 0)}</span></div>
          <div class="summary-kpi"><span class="sk-label">摘要/保护</span><span class="sk-val">${esc(rep.compacted_summary_count ?? 0)} / ${esc(rep.protected_count ?? 0)}</span></div>
        </div>
        ${cards || '<div class="empty">当前暂无匹配记忆</div>'}
        ${rawJsonDrawer(rep, "查看品质报告 JSON")}
      `;
    }
  } catch (e) {
    if (out) out.innerHTML = `<div class="empty">品质评估失败: ${esc(e.message)}</div>`;
  }
}

async function runMemoryDetail(memoryId, query = "") {
  const id = (memoryId || document.getElementById("mem-detail-id")?.value || "").trim();
  if (!id) return alert("请输入 memory_id");
  const q = (query || document.getElementById("mem-detail-q")?.value || "").trim();
  const qs = `?id=${encodeURIComponent(id)}${q ? `&q=${encodeURIComponent(q)}` : ""}&revisions=true&limit=50`;
  const out = document.getElementById("mem-audit-result");
  try {
    const rep = await apiGet(`/api/v1/memories/detail${qs}`);
    mirrorBlackScreen(
      `agent-body memory detail ${id}${q ? ` --query "${q}"` : ""} --revisions`,
      "body_state",
      { action: "memory_detail", memory_id: id, query: q || undefined, include_revisions: true }
    );
    const m = rep.memory || {};
    const qInfo = rep.quality || {};
    const detailsHtml = (rep.source_details || []).map((d) => `
      <div class="item-box" style="margin-top:4px;border-left:2px solid var(--border);">
        <div class="mono muted-text" style="font-size:11px;">${esc(d.id)} · ${esc(d.status)} · w=${Number(d.weight || 0).toFixed(2)}${d.is_snapshot ? " · [快照]" : ""}</div>
        <div>${esc(d.content || "")}</div>
      </div>
    `).join("");
    const parentsHtml = (rep.parent_summaries || []).map((p) =>
      `<button class="btn btn-ghost btn-xs" data-mgov-action="detail" data-mid="${esc(p.id)}">↑ ${esc(p.id)}</button>`
    ).join(" ");
    if (out) {
      out.innerHTML = `
        <div class="item-box" style="border-left:3px solid var(--primary,#3b82f6);margin-bottom:8px;">
          <div class="item-top">
            <span class="badge">${esc(m.memory_type)} · ${esc(m.status)} · v${esc(m.version ?? 1)}</span>
            <span class="badge ${tierBadgeClass(qInfo.tier)}">${esc(qInfo.tier)} · ${Number(qInfo.score || 0).toFixed(3)}</span>
          </div>
          <div class="mono muted-text" style="font-size:11px;margin:2px 0;">${esc(m.id)} · w=${Number(m.weight || 0).toFixed(3)} · trust=${esc(m.trust_level)}</div>
          ${m.summary ? `<div class="muted-text" style="margin-bottom:4px;"><strong>摘要:</strong> ${esc(m.summary)}</div>` : ""}
          <div style="white-space:pre-wrap;">${esc(m.content || "")}</div>
          ${parentsHtml ? `<div style="margin-top:6px;"><strong>父摘要:</strong> ${parentsHtml}</div>` : ""}
        </div>
        ${rep.total_source_details ? `<div class="muted-text" style="margin-bottom:4px;"><strong>关联原始明细:</strong> 共 ${esc(rep.total_source_details)} 条 (命中 ${esc(rep.matched_source_details ?? 0)} 条)</div>${detailsHtml}` : ""}
        ${rawJsonDrawer(rep, "查看完整详情与血缘 JSON")}
      `;
    }
  } catch (e) {
    if (out) out.innerHTML = `<div class="empty">查询明细失败: ${esc(e.message)}</div>`;
  }
}

async function runMemoryBoost(memoryId) {
  const id = (memoryId || "").trim();
  if (!id) return;
  try {
    const res = await apiPost("/api/v1/memories/boost", { memory_id: id, delta: 0.15, reason: "webui_boost" });
    mirrorBlackScreen(`agent-body memory boost ${id} --delta 0.15 --reason webui_boost`, "body_state", { action: "memory_boost", memory_id: id, delta: 0.15 });
    runMemoryQuality();
    return res;
  } catch (e) {
    alert(`加权失败: ${e.message}`);
  }
}

async function runMemoryDownweight(memoryId) {
  const id = (memoryId || "").trim();
  if (!id) return;
  try {
    const res = await apiPost("/api/v1/memories/downweight", { memory_id: id, factor: 0.65, reason: "webui_downweight" });
    mirrorBlackScreen(`agent-body memory downweight ${id} --factor 0.65 --reason webui_downweight`, "body_state", { action: "memory_downweight", memory_id: id, factor: 0.65 });
    if (res?.eviction_warning) alert(res.eviction_warning);
    runMemoryQuality();
    return res;
  } catch (e) {
    alert(`软降权失败: ${e.message}`);
  }
}

async function runMemoryGovern(apply = false) {
  const out = document.getElementById("mem-audit-result");
  if (apply && !confirm("确认执行记忆品质治理（衰减冷置权重、冷归档与低质淘汰）？")) return;
  try {
    const rep = await apiPost("/api/v1/memories/govern", { apply });
    mirrorBlackScreen(
      `agent-body memory govern${apply ? " --apply" : ""}`,
      "body_state",
      { action: "memory_govern", apply }
    );
    const label = rep.apply ? "已执行落盘" : "Dry-Run 预览";
    if (out) {
      out.innerHTML = `
        <div class="summary-kpi-row">
          <div class="summary-kpi"><span class="sk-label">模式</span><span class="sk-val">${esc(label)}</span></div>
          <div class="summary-kpi"><span class="sk-label">扫描/保护</span><span class="sk-val">${esc(rep.total_scanned ?? 0)} / ${esc(rep.protected_count ?? 0)}</span></div>
          <div class="summary-kpi"><span class="sk-label">衰减</span><span class="sk-val">${esc(rep.decayed_count ?? 0)}</span></div>
          <div class="summary-kpi"><span class="sk-label">冷归档</span><span class="sk-val c-orange">${esc(rep.archived_count ?? 0)}</span></div>
          <div class="summary-kpi"><span class="sk-label">淘汰</span><span class="sk-val c-orange">${esc(rep.evicted_count ?? 0)}</span></div>
        </div>
        ${rawJsonDrawer(rep, "查看治理报告 JSON")}
      `;
    }
  } catch (e) {
    if (out) out.innerHTML = `<div class="empty">品质治理失败: ${esc(e.message)}</div>`;
  }
}

document.addEventListener("click", (evt) => {
  const target = evt.target;
  if (target?.closest?.("#btn-mem-quality")) {
    runMemoryQuality();
    return;
  }
  if (target?.closest?.("#btn-mem-govern-dry")) {
    runMemoryGovern(false);
    return;
  }
  if (target?.closest?.("#btn-mem-govern-apply")) {
    runMemoryGovern(true);
    return;
  }
  if (target?.closest?.("#btn-mem-detail")) {
    runMemoryDetail();
    return;
  }
  const btn = target?.closest?.("[data-mgov-action]");
  if (!btn) return;
  const action = btn.getAttribute("data-mgov-action");
  const mid = btn.getAttribute("data-mid") || "";
  if (action === "detail") runMemoryDetail(mid);
  else if (action === "boost") runMemoryBoost(mid);
  else if (action === "downweight") runMemoryDownweight(mid);
});
