/* ─── RFC 31 M2: FDE 岗位交付台 (Onboarding Studio) ─────────────────────── */
document.addEventListener("DOMContentLoaded", () => {
  document.getElementById("btn-fde-roles-refresh")?.addEventListener("click", loadBodyRolesStudio);
  document.getElementById("btn-fde-xray-run")?.addEventListener("click", runFdeRecallXray);
  document.getElementById("btn-fde-graph-refresh")?.addEventListener("click", () => {
    const rid = document.getElementById("fde-xray-role")?.value || "";
    if (rid) loadFdeRoleGraph(rid);
  });
  document.getElementById("fde-xray-role")?.addEventListener("change", (ev) => {
    const rid = ev.target.value || "";
    if (rid) {
      loadFdeRoleGraph(rid);
      loadFdeRoleGaps(rid);
      if (typeof loadFdeRoleAssets === "function") loadFdeRoleAssets(rid);
    }
  });
  document.getElementById("btn-fde-gaps-refresh")?.addEventListener("click", () => {
    const rid = document.getElementById("fde-xray-role")?.value || "";
    if (rid) loadFdeRoleGaps(rid);
  });
  document.getElementById("btn-fde-report-md")?.addEventListener("click", loadFdeReportMarkdown);
  document.getElementById("btn-fde-report-html")?.addEventListener("click", openFdeReportHtml);
});

async function loadBodyRolesStudio() {
  const listBox = document.getElementById("fde-roles-list");
  const badge = document.getElementById("fde-roles-active-badge");
  const roleSelect = document.getElementById("fde-xray-role");
  if (!listBox) return;

  try {
    const proj = await apiGet("/api/v1/body/roles");
    const roles = proj.roles || [];
    const activeId = proj.active_role_id || "none";
    if (badge) {
      badge.innerText = `活跃岗位: ${activeId}`;
      badge.className = `badge ${proj.active_role_id ? "badge-ok" : ""}`;
    }

    if (roleSelect) {
      const prev = roleSelect.value;
      roleSelect.innerHTML = roles.length
        ? roles.map((r) => `<option value="${esc(r.role_id)}">${esc(r.display_name)} (${esc(r.role_id)})</option>`).join("")
        : `<option value="">-- 无岗位 --</option>`;
      if (prev && roles.some((r) => r.role_id === prev)) {
        roleSelect.value = prev;
      } else if (proj.active_role_id) {
        roleSelect.value = proj.active_role_id;
      }
    }

    if (!roles.length) {
      listBox.innerHTML = `<div class="empty">暂无已入库 FDE 岗位包（执行 <code>agent-body body role ingest &lt;dir&gt;</code> 后可见）</div>`;
      const graphBox = document.getElementById("fde-graph-box");
      if (graphBox) graphBox.innerHTML = `<div class="empty">暂无岗位属性图数据</div>`;
      return;
    }

    listBox.innerHTML = roles.map((r) => {
      const sha = r.pack_sha256 ? r.pack_sha256.slice(0, 12) : "-";
      const examLabel = r.last_exam
        ? (r.last_exam.passed ? "exam=PASS" : "exam=FAIL")
        : "exam=NONE";
      const examCls = r.last_exam
        ? (r.last_exam.passed ? "badge-ok" : "badge-err")
        : "";
      const canSwitch = Boolean(r.last_promoted_at) && !r.is_active && r.lifecycle !== "retired";
      const switchBtn = r.is_active
        ? `<span class="badge badge-ok">当前活跃</span>`
        : (canSwitch
          ? `<button class="btn btn-primary btn-xs btn-fde-switch" data-role-id="${esc(r.role_id)}">⚡ 热切换上岗</button>`
          : `<span class="badge">${esc(r.lifecycle)}</span>`);
      return `
        <div class="list-item">
          <div class="item-top" style="flex-wrap:wrap;gap:6px;">
            <div>
              <strong>${esc(r.display_name)}</strong>
              <span class="muted-text mono" style="font-size:11px;margin-left:6px;">${esc(r.role_id)} v${esc(r.version)}</span>
            </div>
            <div style="display:flex;gap:6px;align-items:center;">
              <span class="badge ${examCls}">${esc(examLabel)}</span>
              ${switchBtn}
            </div>
          </div>
          <div class="muted-text" style="font-size:12px;margin-top:4px;">${esc(r.summary || "暂无岗位摘要")}</div>
          <div class="muted-text mono" style="font-size:11px;margin-top:4px;">
            sha=${esc(sha)} · assets=${esc(r.asset_count)} · segs=${esc(r.segment_count)} · nodes=${esc(r.graph_node_count)} · edges=${esc(r.graph_edge_count)} · supersedes=${esc(r.superseded_count)}
          </div>
        </div>
      `;
    }).join("");

    listBox.querySelectorAll(".btn-fde-switch").forEach((btn) => {
      btn.addEventListener("click", () => {
        const rid = btn.getAttribute("data-role-id") || "";
        if (rid) triggerFdeRoleSwitch(rid);
      });
    });

    const selected = roleSelect ? roleSelect.value : "";
    if (selected) {
      loadFdeRoleGraph(selected);
      loadFdeRoleGaps(selected);
      if (typeof loadFdeRoleAssets === "function") loadFdeRoleAssets(selected);
    }
  } catch (err) {
    listBox.innerHTML = `<div class="empty">加载岗位交付台失败: ${esc(err.message || err)}</div>`;
  }
}

async function triggerFdeRoleSwitch(roleId) {
  try {
    await apiPost(`/api/v1/body/roles/${encodeURIComponent(roleId)}/switch`, {
      reason: "webui_hot_switch",
      switched_by: "web-operator",
    });
    if (typeof showToast === "function") showToast(`已热切换至岗位 ${roleId}`);
    await loadBodyRolesStudio();
  } catch (err) {
    if (typeof showToast === "function") showToast(`切换失败: ${err.message || err}`, true);
  }
}

async function runFdeRecallXray() {
  const roleId = document.getElementById("fde-xray-role")?.value || "";
  const query = (document.getElementById("fde-xray-query")?.value || "").trim();
  const includeSuperseded = Boolean(document.getElementById("fde-xray-superseded")?.checked);
  const out = document.getElementById("fde-xray-result");
  if (!out) return;
  if (!roleId) {
    out.innerHTML = `<div class="empty">请先选择一个已入库岗位</div>`;
    return;
  }
  if (!query) {
    out.innerHTML = `<div class="empty">请输入要透视检索的问题</div>`;
    return;
  }
  out.innerHTML = `<div class="empty">正在执行五路策略耦合召回...</div>`;
  try {
    const rep = await apiPost(`/api/v1/body/roles/${encodeURIComponent(roleId)}/recall-xray`, {
      query,
      limit: 5,
      include_superseded: includeSuperseded,
    });
    const hits = rep.hits || [];
    const excluded = rep.excluded_superseded_ids || [];
    const head = `<div class="muted-text mono" style="font-size:11px;margin-bottom:6px;">
      latency=${Number(rep.latency_ms || 0).toFixed(2)}ms · hits=${hits.length} · 过滤旧版=${esc(excluded.length ? excluded.join(", ") : "无")}
    </div>`;
    if (!hits.length) {
      out.innerHTML = head + `<div class="empty">0 命中（可尝试放宽关键词或勾选“包含旧版”）</div>`;
      return;
    }
    out.innerHTML = head + hits.map((h) => {
      const chs = (h.matched_channels || []).map((c) => `<span class="badge">${esc(c)}</span>`).join(" ");
      const pols = (h.attached_policies || []).map((p) => `<span class="badge badge-warn">${esc(p.policy_id)} (${esc(p.tier)})</span>`).join(" ");
      return `
        <div class="list-item">
          <div class="item-top" style="flex-wrap:wrap;gap:6px;">
            <strong>${esc(h.source_id)}</strong>
            <span class="badge">${esc(h.slot)} · auth=${esc(h.authority_rank)} · score=${Number(h.score || 0).toFixed(4)}</span>
          </div>
          <div style="margin-top:4px;font-size:12px;">${esc(h.snippet || "")}</div>
          <div style="margin-top:4px;display:flex;gap:4px;flex-wrap:wrap;">${chs} ${pols}</div>
        </div>
      `;
    }).join("");
  } catch (err) {
    out.innerHTML = `<div class="empty">召回透视失败: ${esc(err.message || err)}</div>`;
  }
}

async function loadFdeRoleGraph(roleId) {
  const box = document.getElementById("fde-graph-box");
  if (!box || !roleId) return;
  try {
    const graph = await apiGet(`/api/v1/body/roles/${encodeURIComponent(roleId)}/graph`);
    const edges = graph.supersedes_edges || [];
    if (!edges.length) {
      box.innerHTML = `<div class="empty">当前岗位无 <code>supersedes</code> 替代关系边（节点=${esc((graph.nodes || []).length)}，边=${esc((graph.edges || []).length)}）</div>`;
      return;
    }
    box.innerHTML = edges.map((e) => `
      <div class="list-item">
        <div class="item-top" style="flex-wrap:wrap;gap:6px;">
          <span class="mono" style="font-size:12px;"><strong>${esc(e.source_id)}</strong> → ${esc(e.target_id)}</span>
          <span class="badge ${e.status === "confirmed" ? "badge-ok" : (e.status === "rejected" ? "badge-err" : "badge-warn")}">${esc(e.status)}</span>
        </div>
        <div style="display:flex;gap:6px;margin-top:6px;">
          <button class="btn btn-ghost btn-xs btn-fde-curate" data-action="confirm_supersedes" data-src="${esc(e.source_id)}" data-dst="${esc(e.target_id)}">✅ 确认替代</button>
          <button class="btn btn-ghost btn-xs btn-fde-curate" data-action="reject_supersedes" data-src="${esc(e.source_id)}" data-dst="${esc(e.target_id)}">↩️ 驳回替代</button>
        </div>
      </div>
    `).join("");
    box.querySelectorAll(".btn-fde-curate").forEach((btn) => {
      btn.addEventListener("click", async () => {
        const action = btn.getAttribute("data-action") || "";
        const source_id = btn.getAttribute("data-src") || "";
        const target_id = btn.getAttribute("data-dst") || "";
        try {
          await apiPost(`/api/v1/body/roles/${encodeURIComponent(roleId)}/graph`, {
            action,
            source_id,
            target_id,
            note: "webui_curation",
          });
          await loadFdeRoleGraph(roleId);
          await loadBodyRolesStudio();
        } catch (err) {
          if (typeof showToast === "function") showToast(`纠偏失败: ${err.message || err}`, true);
        }
      });
    });
  } catch (err) {
    box.innerHTML = `<div class="empty">加载图谱失败: ${esc(err.message || err)}</div>`;
  }
}

async function loadFdeReportMarkdown() {
  const roleId = document.getElementById("fde-xray-role")?.value || "";
  const box = document.getElementById("fde-report-box");
  if (!box || !roleId) return;
  box.innerHTML = `<div class="empty">正在生成验收报告...</div>`;
  try {
    const rep = await apiGet(`/api/v1/body/roles/${encodeURIComponent(roleId)}/acceptance-report?format=markdown`);
    box.innerHTML = `<pre class="md-pre" style="max-height:260px;overflow:auto;">${esc(rep.content || "")}</pre>`;
  } catch (err) {
    box.innerHTML = `<div class="empty">生成报告失败: ${esc(err.message || err)}</div>`;
  }
}

function openFdeReportHtml() {
  const roleId = document.getElementById("fde-xray-role")?.value || "";
  if (!roleId) return;
  const url = `/api/v1/body/roles/${encodeURIComponent(roleId)}/acceptance-report?format=html`;
  window.open(url, "_blank", "noopener");
}

async function loadFdeRoleGaps(roleId) {
  const box = document.getElementById("fde-gaps-box");
  if (!box || !roleId) return;
  box.innerHTML = `<div class="empty">正在聚合盲区信号...</div>`;
  try {
    const rep = await apiGet(`/api/v1/body/roles/${encodeURIComponent(roleId)}/gaps?limit=5`);
    const summary = `<div class="muted-text mono" style="font-size:11px;margin-bottom:6px;">
      signals=${esc(rep.total_signals || 0)} · zero_hit=${esc(rep.zero_hit_count || 0)} · guard_blocked=${esc(rep.guard_blocked_count || 0)} · handoff=${esc(rep.handoff_escalated_count || 0)} · pending_supersedes=${esc((rep.pending_supersedes || []).length)}
    </div>`;
    const renderGapRow = (gapKind, badgeCls, b) => `
      <div class="list-item">
        <div class="item-top" style="flex-wrap:wrap;gap:6px;">
          <span class="mono">${esc(b.key)}</span>
          <div style="display:flex;gap:4px;align-items:center;">
            <span class="badge ${badgeCls}">${esc(gapKind)} ×${esc(b.count)}</span>
            <button class="btn btn-ghost btn-xs btn-fde-gap-promote" data-gap-kind="${esc(gapKind)}" data-gap-target="${esc(b.key)}" data-patch-kind="exam_case">转考题</button>
            <button class="btn btn-ghost btn-xs btn-fde-gap-promote" data-gap-kind="${esc(gapKind)}" data-gap-target="${esc(b.key)}" data-patch-kind="sop_draft">补 SOP 草案</button>
          </div>
        </div>
      </div>`;
    const zHits = (rep.top_zero_hit_queries || []).map((b) => renderGapRow("zero_hit", "badge-warn", b)).join("");
    const gBlocks = (rep.top_guard_blocks || []).map((b) => renderGapRow("guard_blocked", "badge-err", b)).join("");
    const hEsc = (rep.top_handoff_escalations || []).map((b) => renderGapRow("handoff_escalated", "", b)).join("");
    const recs = (rep.recommendations || []).map((r) =>
      `<div class="muted-text" style="font-size:12px;margin-top:4px;">💡 ${esc(r)}</div>`
    ).join("");
    if (!zHits && !gBlocks && !hEsc && !recs) {
      box.innerHTML = summary + `<div class="empty">暂无运行期盲区信号（0 命中 / 护栏拦截 / 人工接管会自动沉淀至此）</div>`;
      return;
    }
    box.innerHTML = summary + zHits + gBlocks + hEsc + recs;
    box.querySelectorAll(".btn-fde-gap-promote").forEach((btn) => {
      btn.addEventListener("click", () => {
        const gapKind = btn.getAttribute("data-gap-kind") || "";
        const targetKey = btn.getAttribute("data-gap-target") || "";
        const patchKind = btn.getAttribute("data-patch-kind") || "exam_case";
        if (typeof promoteFdeGap === "function" && targetKey) {
          promoteFdeGap(roleId, gapKind, targetKey, patchKind);
        }
      });
    });
  } catch (err) {
    box.innerHTML = `<div class="empty">加载盲区飞轮失败: ${esc(err.message || err)}</div>`;
  }
}
