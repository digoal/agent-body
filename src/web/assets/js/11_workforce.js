/* ─── RFC 32 M2: 数字员工花名册与绩效运营台 (Workforce Ops) ───────────────── */
let wfSelectedDeid = "";
let wfActiveTab = "overview";
let wfEmployeesCache = [];

document.addEventListener("DOMContentLoaded", () => {
  document.getElementById("btn-workforce-refresh")?.addEventListener("click", loadBodyWorkforce);
  document.getElementById("workforce-lifecycle-filter")?.addEventListener("change", loadBodyWorkforce);
  document.getElementById("btn-workforce-register")?.addEventListener("click", registerWorkforceEmployee);

  document.querySelectorAll(".wf-tab-btn").forEach((btn) => {
    btn.addEventListener("click", () => {
      const tab = btn.getAttribute("data-wf-tab") || "overview";
      switchWorkforceTab(tab);
    });
  });

  document.getElementById("btn-wf-lifecycle-apply")?.addEventListener("click", applyWorkforceLifecycle);
  document.getElementById("btn-wf-bind-brain")?.addEventListener("click", bindWorkforceBrain);
  document.getElementById("btn-wf-switch-role")?.addEventListener("click", switchWorkforceRole);
  document.getElementById("btn-wf-bind-alias")?.addEventListener("click", bindWorkforceAlias);

  document.getElementById("btn-wf-checkin-submit")?.addEventListener("click", submitWorkforceCheckin);
  document.getElementById("btn-wf-hitl-propose")?.addEventListener("click", submitWorkforceHitlProposal);
  document.getElementById("btn-wf-okr-sample")?.addEventListener("click", fillWorkforceOkrSample);
  document.getElementById("btn-wf-okr-save")?.addEventListener("click", saveWorkforceOkr);

  document.getElementById("btn-wf-report-generate")?.addEventListener("click", generateWorkforceReport);
  document.getElementById("btn-wf-shadow-refresh")?.addEventListener("click", () => {
    if (wfSelectedDeid) loadWorkforceShadow(wfSelectedDeid);
  });
  document.getElementById("btn-wf-shadow-record")?.addEventListener("click", submitWorkforceShadowRecord);
  document.getElementById("btn-wf-shadow-graduate")?.addEventListener("click", graduateWorkforceShadow);
  document.getElementById("btn-wf-lease-refresh")?.addEventListener("click", () => {
    if (wfSelectedDeid && typeof loadWorkforceLeases === "function") loadWorkforceLeases(wfSelectedDeid);
  });
  document.getElementById("btn-wf-lease-grant")?.addEventListener("click", () => {
    if (typeof grantWorkforceLease === "function") grantWorkforceLease();
  });
  document.getElementById("btn-wf-lease-revoke")?.addEventListener("click", () => {
    if (typeof revokeWorkforceLease === "function") revokeWorkforceLease();
  });
  document.getElementById("btn-wf-delegation-refresh")?.addEventListener("click", () => {
    if (wfSelectedDeid && typeof loadWorkforceDelegationRollup === "function") loadWorkforceDelegationRollup(wfSelectedDeid);
  });
  document.getElementById("btn-wf-report-md")?.addEventListener("click", previewWorkforceReportMd);
  document.getElementById("btn-wf-report-html")?.addEventListener("click", openWorkforceReportHtml);
});

function wfToast(msg, isErr) {
  if (typeof showToast === "function") showToast(msg, Boolean(isErr));
}

function wfLifecycleBadgeClass(lc) {
  switch (String(lc || "")) {
    case "active": return "badge-ok";
    case "probation": return "badge-warn";
    case "pip_restricted": return "badge-err";
    default: return "";
  }
}

function switchWorkforceTab(tab) {
  wfActiveTab = tab;
  document.querySelectorAll(".wf-tab-btn").forEach((btn) => {
    const active = (btn.getAttribute("data-wf-tab") || "") === tab;
    btn.classList.toggle("btn-primary", active);
    btn.classList.toggle("btn-ghost", !active);
  });
  document.querySelectorAll(".wf-tab-pane").forEach((pane) => {
    pane.style.display = pane.id === `wf-tab-${tab}` ? "block" : "none";
  });
  if (wfSelectedDeid) {
    if (tab === "kpi" || tab === "okr") loadWorkforceKpi(wfSelectedDeid);
    if (tab === "reports") loadWorkforceReportsAndRisks(wfSelectedDeid);
    if (tab === "reviews" && typeof loadWorkforceReviews === "function") loadWorkforceReviews(wfSelectedDeid);
    if (tab === "self-retro" && typeof loadWorkforceSelfRetroAndPip === "function") loadWorkforceSelfRetroAndPip(wfSelectedDeid);
  }
}

async function loadBodyWorkforce() {
  const listBox = document.getElementById("workforce-emp-list");
  const countBadge = document.getElementById("workforce-count-badge");
  const lcFilter = document.getElementById("workforce-lifecycle-filter")?.value || "";
  if (!listBox) return;

  try {
    const qs = lcFilter ? `?lifecycle=${encodeURIComponent(lcFilter)}` : "";
    const data = await apiGet(`/api/v1/body/employees${qs}`);
    if (typeof loadWorkforceFleet === "function") {
      loadWorkforceFleet();
    }
    if (typeof loadWorkforcePersonas === "function") {
      loadWorkforcePersonas();
    }
    const list = Array.isArray(data.employees) ? data.employees : [];
    wfEmployeesCache = list;
    if (countBadge) {
      const by = data.by_lifecycle || {};
      countBadge.innerText = `${data.total_employees ?? list.length} 位员工 · active=${by.active ?? 0}`;
    }

    if (!list.length) {
      listBox.innerHTML = `<div class="empty">暂无已建档数字员工（可在上方建档，或执行 <code>agent-body body emp init</code>）</div>`;
      const detailPanel = document.getElementById("workforce-detail-panel");
      if (detailPanel) detailPanel.style.display = "none";
      wfSelectedDeid = "";
      return;
    }

    listBox.innerHTML = list.map((emp) => {
      const selected = emp.deid === wfSelectedDeid;
      const roleId = emp.current_role?.role_id || "-";
      const brainRef = emp.current_brain?.brain_ref || "-";
      const style = selected ? "border-color:var(--accent, #2563eb);background:var(--panel-2, rgba(37,99,235,0.06));" : "";
      return `
        <div class="list-item wf-emp-row" data-deid="${esc(emp.deid)}" style="cursor:pointer;${style}">
          <div class="item-top" style="flex-wrap:wrap;gap:6px;">
            <div>
              <strong>${esc(emp.display_name)}</strong>
              <span class="badge mono" style="margin-left:6px;">${esc(emp.badge)}</span>
            </div>
            <span class="badge ${wfLifecycleBadgeClass(emp.lifecycle)}">${esc(emp.lifecycle)}</span>
          </div>
          <div class="muted-text mono" style="font-size:11px;margin-top:4px;">
            ${esc(emp.deid)} · role=${esc(roleId)} · brain=${esc(brainRef)}
          </div>
        </div>
      `;
    }).join("");

    listBox.querySelectorAll(".wf-emp-row").forEach((row) => {
      row.addEventListener("click", () => {
        const deid = row.getAttribute("data-deid") || "";
        if (deid) selectWorkforceEmployee(deid);
      });
    });

    if (wfSelectedDeid && list.some((e) => e.deid === wfSelectedDeid)) {
      await selectWorkforceEmployee(wfSelectedDeid, true);
    } else if (list.length > 0) {
      await selectWorkforceEmployee(list[0].deid, true);
    }
  } catch (err) {
    listBox.innerHTML = `<div class="empty">加载数字员工花名册失败: ${esc(err.message || err)}</div>`;
  }
}

async function selectWorkforceEmployee(deid, skipHighlight) {
  wfSelectedDeid = deid;
  if (!skipHighlight) {
    document.querySelectorAll(".wf-emp-row").forEach((row) => {
      const active = row.getAttribute("data-deid") === deid;
      row.style.borderColor = active ? "var(--accent, #2563eb)" : "";
      row.style.background = active ? "var(--panel-2, rgba(37,99,235,0.06))" : "";
    });
  }
  const panel = document.getElementById("workforce-detail-panel");
  if (panel) panel.style.display = "block";
  switchWorkforceTab(wfActiveTab || "overview");

  try {
    const emp = await apiGet(`/api/v1/body/employees/${encodeURIComponent(deid)}`);
    renderWorkforceOverview(emp);
    await Promise.all([
      loadWorkforceKpi(deid),
      loadWorkforceReportsAndRisks(deid),
      loadWorkforceShadow(deid),
      typeof loadWorkforceLeases === "function" ? loadWorkforceLeases(deid) : Promise.resolve(),
      typeof loadWorkforceDelegationRollup === "function" ? loadWorkforceDelegationRollup(deid) : Promise.resolve(),
      typeof loadWorkforceReviews === "function" ? loadWorkforceReviews(deid) : Promise.resolve(),
      typeof loadWorkforceSelfRetroAndPip === "function" ? loadWorkforceSelfRetroAndPip(deid) : Promise.resolve(),
    ]);
  } catch (err) {
    wfToast(`加载员工详情失败: ${err.message || err}`, true);
  }
}

function renderWorkforceOverview(emp) {
  const nameEl = document.getElementById("workforce-selected-name");
  const badgeEl = document.getElementById("workforce-selected-badge");
  const metaEl = document.getElementById("workforce-identity-meta");
  const tlBox = document.getElementById("workforce-timeline-box");
  const stripEl = document.getElementById("workforce-selected-health-strip");
  if (nameEl) nameEl.innerText = emp.display_name || emp.deid;
  if (badgeEl) {
    badgeEl.innerText = `${emp.badge || "-"} · ${emp.lifecycle || "-"}`;
    badgeEl.className = `badge mono ${wfLifecycleBadgeClass(emp.lifecycle)}`;
  }
  if (stripEl) {
    const roleId = emp.current_role?.role_id || "未定岗";
    const brainRef = emp.current_brain?.brain_ref || "未绑脑";
    stripEl.innerHTML = [
      `<span class="badge ${wfLifecycleBadgeClass(emp.lifecycle)}">状态: ${esc(emp.lifecycle || "-")}</span>`,
      `<span class="badge mono">岗位: ${esc(roleId)}</span>`,
      `<span class="badge mono">大脑: ${esc(brainRef)}</span>`,
      `<span class="badge mono">租户: ${esc(emp.tenant_id || "default")}</span>`,
    ].join("");
  }
  if (metaEl) {
    const pubPrefix = emp.pubkey_hex ? String(emp.pubkey_hex).slice(0, 16) : "-";
    const aliases = (emp.legacy_agent_ids || []).join(", ") || "无";
    const roleId = emp.current_role?.role_id || "-";
    const brainRef = emp.current_brain?.brain_ref || "-";
    metaEl.innerText = `DEID=${emp.deid} | UID=${emp.uid} | pubkey=${pubPrefix}… | role=${roleId} | brain=${brainRef} | aliases=[${aliases}]`;
  }
  if (tlBox) {
    const markers = Array.isArray(emp.timeline_markers) ? emp.timeline_markers.slice().reverse() : [];
    if (!markers.length) {
      tlBox.innerHTML = `<div class="empty">暂无变更时间线</div>`;
      return;
    }
    tlBox.innerHTML = markers.map((m) => `
      <div class="list-item" style="padding:6px 8px;">
        <div class="item-top" style="gap:6px;">
          <span class="badge">${esc(m.marker_type)}</span>
          <span class="muted-text mono" style="font-size:10px;">${esc(String(m.occurred_at || "").slice(0, 19))}</span>
        </div>
        <div style="font-size:12px;margin-top:3px;">${esc(m.summary || "")}</div>
      </div>
    `).join("");
  }
}

async function registerWorkforceEmployee() {
  const tenant = (document.getElementById("workforce-reg-tenant")?.value || "").trim() || "acme";
  const role_family = (document.getElementById("workforce-reg-family")?.value || "").trim() || "pg-dba";
  const display_name = (document.getElementById("workforce-reg-name")?.value || "").trim();
  const brain_ref = (document.getElementById("workforce-reg-brain")?.value || "").trim() || undefined;
  if (!display_name) {
    wfToast("请输入数字员工显示名称", true);
    return;
  }
  try {
    const emp = await apiPost("/api/v1/body/employees", {
      tenant,
      role_family,
      display_name,
      brain_ref,
    });
    wfSelectedDeid = emp.deid;
    const nameIn = document.getElementById("workforce-reg-name");
    if (nameIn) nameIn.value = "";
    wfToast(`已建档入职: ${emp.deid}`);
    await loadBodyWorkforce();
  } catch (err) {
    wfToast(`建档失败: ${err.message || err}`, true);
  }
}

async function applyWorkforceLifecycle() {
  if (!wfSelectedDeid) return;
  const target = document.getElementById("wf-lifecycle-target")?.value || "active";
  const reason = (document.getElementById("wf-lifecycle-reason")?.value || "").trim() || "webui_transition";
  try {
    await apiPost(`/api/v1/body/employees/${encodeURIComponent(wfSelectedDeid)}/lifecycle`, {
      target,
      reason,
      actor: "web-operator",
    });
    wfToast(`状态已流转至 ${target}`);
    await loadBodyWorkforce();
  } catch (err) {
    wfToast(`状态流转失败: ${err.message || err}`, true);
  }
}

async function bindWorkforceBrain() {
  if (!wfSelectedDeid) return;
  const brain_ref = (document.getElementById("wf-brain-input")?.value || "").trim();
  if (!brain_ref) {
    wfToast("请输入新大脑标识 (client:model)", true);
    return;
  }
  try {
    await apiPost(`/api/v1/body/employees/${encodeURIComponent(wfSelectedDeid)}/bind-brain`, {
      brain_ref,
      reason: "webui_bind_brain",
      actor: "web-operator",
    });
    const el = document.getElementById("wf-brain-input");
    if (el) el.value = "";
    wfToast(`已换脑至 ${brain_ref}（DEID 保持不变）`);
    await loadBodyWorkforce();
  } catch (err) {
    wfToast(`换脑失败: ${err.message || err}`, true);
  }
}

async function switchWorkforceRole() {
  if (!wfSelectedDeid) return;
  const role_id = (document.getElementById("wf-role-input")?.value || "").trim();
  const allow_unpromoted = Boolean(document.getElementById("wf-role-allow-unpromoted")?.checked);
  if (!role_id) {
    wfToast("请输入目标岗位 role_id", true);
    return;
  }
  try {
    await apiPost(`/api/v1/body/employees/${encodeURIComponent(wfSelectedDeid)}/switch-role`, {
      role_id,
      reason: "webui_switch_role",
      actor: "web-operator",
      allow_unpromoted,
    });
    const el = document.getElementById("wf-role-input");
    if (el) el.value = "";
    wfToast(`已轮岗至 ${role_id}`);
    await loadBodyWorkforce();
  } catch (err) {
    wfToast(`轮岗失败: ${err.message || err}`, true);
  }
}

async function bindWorkforceAlias() {
  if (!wfSelectedDeid) return;
  const legacy_agent_id = (document.getElementById("wf-alias-input")?.value || "").trim();
  if (!legacy_agent_id) {
    wfToast("请输入历史 agent_id 别名", true);
    return;
  }
  try {
    await apiPost(`/api/v1/body/employees/${encodeURIComponent(wfSelectedDeid)}/bind-alias`, {
      legacy_agent_id,
      actor: "web-operator",
    });
    const el = document.getElementById("wf-alias-input");
    if (el) el.value = "";
    wfToast(`已绑定别名 ${legacy_agent_id}`);
    await loadBodyWorkforce();
  } catch (err) {
    wfToast(`绑定别名失败: ${err.message || err}`, true);
  }
}

function renderWorkforceRadarSvg(kpi) {
  const axes = [
    { label: "交付 Delivery", val: Number(kpi?.delivery?.score || 0) },
    { label: "安全 Safety", val: Number(kpi?.safety?.score || 0) },
    { label: "自治 Autonomy", val: Number(kpi?.autonomy?.score || 0) },
    { label: "经济 Economics", val: Number(kpi?.economics?.score || 0) },
    { label: "进化 Evolution", val: Number(kpi?.evolution?.score || 0) },
  ];
  const cx = 150;
  const cy = 126;
  const maxR = 82;
  const n = axes.length;
  const pt = (i, r) => {
    const a = (-Math.PI / 2) + (i * 2 * Math.PI) / n;
    return [cx + r * Math.cos(a), cy + r * Math.sin(a)];
  };

  let grid = "";
  [20, 40, 60, 80, 100].forEach((lvl) => {
    const pts = axes.map((_, i) => pt(i, (maxR * lvl) / 100).map((v) => v.toFixed(1)).join(",")).join(" ");
    grid += `<polygon points="${pts}" fill="none" stroke="#cbd5e1" stroke-width="1"/>`;
  });
  let spokes = "";
  let labels = "";
  axes.forEach((ax, i) => {
    const [x2, y2] = pt(i, maxR);
    const [lx, ly] = pt(i, maxR + 22);
    spokes += `<line x1="${cx}" y1="${cy}" x2="${x2.toFixed(1)}" y2="${y2.toFixed(1)}" stroke="#cbd5e1" stroke-width="1"/>`;
    labels += `<text x="${lx.toFixed(1)}" y="${ly.toFixed(1)}" font-size="10" fill="#334155" text-anchor="middle" dominant-baseline="middle">${esc(ax.label)} (${ax.val.toFixed(0)})</text>`;
  });
  const dataPts = axes.map((ax, i) => {
    const clamped = Math.max(0, Math.min(100, ax.val));
    return pt(i, (maxR * clamped) / 100).map((v) => v.toFixed(1)).join(",");
  }).join(" ");
  const dots = axes.map((ax, i) => {
    const clamped = Math.max(0, Math.min(100, ax.val));
    const [dx, dy] = pt(i, (maxR * clamped) / 100);
    return `<circle cx="${dx.toFixed(1)}" cy="${dy.toFixed(1)}" r="3.5" fill="#2563eb"><title>${esc(ax.label)}: ${ax.val.toFixed(1)}</title></circle>`;
  }).join("");
  const overall = Number(kpi?.overall_score || 0).toFixed(1);
  return `<svg viewBox="0 0 300 250" width="100%" style="max-width:320px;height:auto;" role="img" aria-label="五维 KPI 雷达图">
    ${grid}${spokes}
    <polygon points="${dataPts}" fill="rgba(37,99,235,0.22)" stroke="#2563eb" stroke-width="2"/>
    ${dots}${labels}
    <text x="${cx}" y="240" font-size="11" font-weight="600" fill="#0f172a" text-anchor="middle">综合得分: ${esc(overall)} / 100</text>
  </svg>`;
}

function renderWorkforceTrendSvg(trendPoints, markers, currentKpi) {
  const pts = Array.isArray(trendPoints) && trendPoints.length
    ? trendPoints.map((p) => ({
        label: String(p.generated_at || "").slice(5, 16),
        ts: Date.parse(p.generated_at || "") || 0,
        score: Number(p.overall_score || 0),
      }))
    : [{
        label: "当前",
        ts: Date.now(),
        score: Number(currentKpi?.overall_score || 0),
      }];

  const w = 420;
  const h = 250;
  const padL = 38;
  const padR = 16;
  const padT = 22;
  const padB = 42;
  const plotW = w - padL - padR;
  const plotH = h - padT - padB;
  const xAt = (i) => pts.length === 1 ? padL + plotW / 2 : padL + (i * plotW) / (pts.length - 1);
  const yAt = (v) => padT + plotH - (Math.max(0, Math.min(100, v)) / 100) * plotH;

  let grid = "";
  [0, 25, 50, 75, 100].forEach((lvl) => {
    const y = yAt(lvl);
    grid += `<line x1="${padL}" y1="${y.toFixed(1)}" x2="${w - padR}" y2="${y.toFixed(1)}" stroke="#e2e8f0" stroke-width="1"/>`;
    grid += `<text x="${padL - 6}" y="${y.toFixed(1)}" font-size="9" fill="#64748b" text-anchor="end" dominant-baseline="middle">${lvl}</text>`;
  });

  const minTs = pts[0].ts;
  const maxTs = pts[pts.length - 1].ts;
  let markerLines = "";
  (markers || []).forEach((m, idx) => {
    if (m.marker_type !== "brain_changed" && m.marker_type !== "role_switched") return;
    const mTs = Date.parse(m.occurred_at || "") || 0;
    let mx = padL + plotW * 0.5;
    if (maxTs > minTs && mTs >= minTs && mTs <= maxTs) {
      mx = padL + ((mTs - minTs) / (maxTs - minTs)) * plotW;
    } else if (pts.length === 1) {
      mx = padL + plotW * (0.25 + ((idx % 5) * 0.14));
    } else {
      return;
    }
    const col = m.marker_type === "brain_changed" ? "#2563eb" : "#d97706";
    markerLines += `<line x1="${mx.toFixed(1)}" y1="${padT}" x2="${mx.toFixed(1)}" y2="${h - padB}" stroke="${col}" stroke-width="1.3" stroke-dasharray="4,3"><title>${esc(m.marker_type)}: ${esc(m.summary || "")}</title></line>`;
  });

  const poly = pts.map((p, i) => `${xAt(i).toFixed(1)},${yAt(p.score).toFixed(1)}`).join(" ");
  const dots = pts.map((p, i) => {
    const cx = xAt(i).toFixed(1);
    const cy = yAt(p.score).toFixed(1);
    return `<circle cx="${cx}" cy="${cy}" r="3.8" fill="#0f766e"><title>${esc(p.label)}: ${p.score.toFixed(1)}</title></circle>
      <text x="${cx}" y="${h - padB + 14}" font-size="8.5" fill="#475569" text-anchor="middle">${esc(p.label)}</text>`;
  }).join("");

  return `<svg viewBox="0 0 ${w} ${h}" width="100%" style="max-width:440px;height:auto;" role="img" aria-label="KPI 趋势与变更锚点图">
    ${grid}${markerLines}
    ${pts.length > 1 ? `<polyline points="${poly}" fill="none" stroke="#0f766e" stroke-width="2.2"/>` : ""}
    ${dots}
    <text x="${padL}" y="${h - 8}" font-size="9.5" fill="#2563eb">┄ 换脑 brain_changed</text>
    <text x="${padL + 130}" y="${h - 8}" font-size="9.5" fill="#d97706">┄ 轮岗 role_switched</text>
    <text x="${w - padR}" y="${h - 8}" font-size="9.5" fill="#0f766e" text-anchor="end">快照数=${pts.length}</text>
  </svg>`;
}

async function loadWorkforceKpi(deid) {
  const radarBox = document.getElementById("workforce-radar-svg");
  const trendBox = document.getElementById("workforce-trend-svg");
  const cardsBox = document.getElementById("workforce-kpi-cards");
  const okrSum = document.getElementById("workforce-okr-summary");
  const okrDet = document.getElementById("workforce-okr-details");
  if (!deid) return;

  try {
    const data = await apiGet(`/api/v1/body/employees/${encodeURIComponent(deid)}/kpi?trend_limit=12`);
    const kpi = data.kpi || {};
    if (radarBox) radarBox.innerHTML = renderWorkforceRadarSvg(kpi);
    if (trendBox) trendBox.innerHTML = renderWorkforceTrendSvg(data.trend_points || [], data.timeline_markers || [], kpi);
    if (cardsBox) {
      cardsBox.innerHTML = [
        { k: "交付 Delivery", v: Number(kpi.delivery?.score || 0).toFixed(1), sub: `工单=${kpi.delivery?.closed_tickets ?? 0}` },
        { k: "安全 Safety", v: Number(kpi.safety?.score || 0).toFixed(1), sub: `红线=${kpi.safety?.redline_breaches ?? 0} · 回滚=${kpi.safety?.rollback_count ?? 0}` },
        { k: "自治 Autonomy", v: Number(kpi.autonomy?.score || 0).toFixed(1), sub: `接管=${kpi.autonomy?.handoff_escalations ?? 0}` },
        { k: "经济 Economics", v: Number(kpi.economics?.score || 0).toFixed(1), sub: `省Token=${kpi.economics?.est_tokens_saved ?? 0}` },
        { k: "进化 Evolution", v: Number(kpi.evolution?.score || 0).toFixed(1), sub: `盲区=${kpi.evolution?.knowledge_gap_signals ?? 0}` },
      ].map((c) => `
        <div class="card" style="padding:8px;">
          <div class="muted-text" style="font-size:11px;">${esc(c.k)}</div>
          <div style="font-size:18px;font-weight:700;">${esc(c.v)}</div>
          <div class="muted-text mono" style="font-size:10px;">${esc(c.sub)}</div>
        </div>
      `).join("");
    }

    const okr = data.okr_eval;
    if (okrSum) {
      if (!okr) {
        okrSum.innerHTML = `<div class="empty">尚未配置 OKR 契约（可在下方编辑区点击“填充模板”并保存）</div>`;
      } else {
        const vetoCls = okr.veto_triggered ? "badge-err" : "badge-ok";
        const vetoTxt = okr.veto_triggered ? "反指标一票否决已触发 (VETO)" : "反指标护栏正常";
        const rec = okr.recommendation || {};
        const hitl = rec.requires_human_approval !== false ? "需要人工审批 (HITL)" : "信息提示";
        okrSum.innerHTML = `
          <div class="list-item">
            <div class="item-top" style="flex-wrap:wrap;gap:6px;">
              <strong>OKR ${esc(okr.contract_id)} (${esc(okr.period)})</strong>
              <div style="display:flex;gap:6px;flex-wrap:wrap;">
                <span class="badge ${vetoCls}">${esc(vetoTxt)}</span>
                <span class="badge">verdict=${esc(okr.verdict)}</span>
                <span class="badge">weighted=${Number(okr.weighted_kr_score || 0).toFixed(2)}</span>
              </div>
            </div>
            <div class="muted-text" style="font-size:12px;margin-top:4px;">
              建议动作: <strong>${esc(rec.kind || "-")}</strong> · <span class="badge badge-warn">${esc(hitl)}</span> · ${esc(rec.summary || (rec.reasons || []).join("; "))}
            </div>
          </div>
        `;
      }
    }
    if (okrDet) {
      if (!okr) {
        okrDet.innerHTML = "";
      } else {
        const krs = (okr.kr_results || []).map((k) => {
          const prog = Math.max(0, Math.min(1, Number(k.progress || 0)));
          const pct = (prog * 100).toFixed(0);
          const barCol = prog >= 0.8 ? "#0f766e" : (prog >= 0.5 ? "#2563eb" : "#d97706");
          const confHtml = typeof wfConfidenceLightBadge === "function" ? wfConfidenceLightBadge(k.confidence_light, k.confidence) : "";
          return `<div class="list-item" style="padding:6px 8px;">
            <div class="item-top" style="gap:6px;flex-wrap:wrap;">
              <span class="mono">${esc(k.kr_id)} · ${esc(k.title)}</span>
              <div style="display:flex;gap:4px;align-items:center;">${confHtml}<span class="badge">${esc(k.status)} (${Number(k.progress || 0).toFixed(2)})</span></div>
            </div>
            <div style="height:6px;background:#e2e8f0;border-radius:3px;margin-top:4px;overflow:hidden;"><div style="width:${pct}%;height:100%;background:${barCol};"></div></div>
          </div>`;
        }).join("");
        const cms = (okr.counter_results || []).map((c) => {
          const breached = !c.passed;
          return `<div class="list-item" style="padding:6px 8px;"><div class="item-top"><span class="mono">${esc(c.id)} · ${esc(c.title)}</span><span class="badge ${breached ? "badge-err" : "badge-ok"}">${breached ? "BREACHED" : "OK"}</span></div></div>`;
        }).join("");
        okrDet.innerHTML = krs + cms;
      }
    }
  } catch (err) {
    if (radarBox) radarBox.innerHTML = `<div class="empty">加载 KPI 失败: ${esc(err.message || err)}</div>`;
  }
}

function fillWorkforceOkrSample() {
  const ed = document.getElementById("wf-okr-editor");
  if (!ed) return;
  ed.value = `contract_id = "okr-2026q4"
period = "2026-Q4"

[[objectives]]
obj_id = "O1"
title = "稳定高质量交付"

[[objectives.key_results]]
kr_id = "KR1"
title = "人工里程碑验收"
kind = "human_milestone"
op = "gte"
target = 1.0
weight = 1.0

[[counter_metrics]]
id = "CM1"
title = "零生产红线越界"
metric_key = "redline_breaches"
op = "eq"
threshold = 0.0
veto_reason = "触发生产红线必须一票否决"`;
}

async function saveWorkforceOkr() {
  if (!wfSelectedDeid) return;
  const content = (document.getElementById("wf-okr-editor")?.value || "").trim();
  if (!content) {
    wfToast("请先输入或填充 OKR 契约内容", true);
    return;
  }
  const format = content.startsWith("{") ? "json" : "toml";
  try {
    await apiPost(`/api/v1/body/employees/${encodeURIComponent(wfSelectedDeid)}/okr`, {
      content,
      format,
      actor: "web-operator",
    });
    wfToast("OKR 契约已保存");
    await loadWorkforceKpi(wfSelectedDeid);
  } catch (err) {
    wfToast(`保存 OKR 失败: ${err.message || err}`, true);
  }
}

async function submitWorkforceCheckin() {
  if (!wfSelectedDeid) return;
  const kr_id = (document.getElementById("wf-checkin-kr")?.value || "").trim();
  const value = Number(document.getElementById("wf-checkin-val")?.value);
  const note = (document.getElementById("wf-checkin-note")?.value || "").trim();
  const confRaw = (document.getElementById("wf-checkin-confidence")?.value || "").trim();
  const confidence = confRaw !== "" ? Number(confRaw) : undefined;
  const blocker_category = (document.getElementById("wf-checkin-blocker")?.value || "").trim() || undefined;
  const next_action = (document.getElementById("wf-checkin-next")?.value || "").trim() || undefined;
  if (!kr_id || Number.isNaN(value)) {
    wfToast("请填写 kr_id 与有效数值", true);
    return;
  }
  try {
    await apiPost(`/api/v1/body/employees/${encodeURIComponent(wfSelectedDeid)}/okr/checkin`, {
      kr_id,
      value,
      note,
      confidence,
      blocker_category,
      next_action,
      signed_by: "web-operator",
    });
    wfToast(`已提交 ${kr_id} Check-in`);
    await loadWorkforceKpi(wfSelectedDeid);
  } catch (err) {
    wfToast(`Check-in 失败: ${err.message || err}`, true);
  }
}

async function submitWorkforceHitlProposal() {
  if (!wfSelectedDeid) return;
  const outBox = document.getElementById("workforce-hitl-result");
  try {
    const res = await apiPost(`/api/v1/body/employees/${encodeURIComponent(wfSelectedDeid)}/hitl-propose`, {
      requested_by: "web-operator",
      ttl_secs: 86400,
    });
    if (outBox) {
      const req = res.approval_request || {};
      outBox.innerHTML = `<div class="list-item" style="padding:6px 8px;margin-top:6px;">
        <div class="item-top"><span class="badge badge-ok">已入审批队列</span><span class="mono" style="font-size:11px;">${esc(req.request_id || "-")}</span></div>
        <div class="muted-text mono" style="font-size:10px;margin-top:2px;">action=${esc(req.action || "-")} · sha=${esc(String(req.payload_sha256 || "").slice(0, 12))} · lifecycle_mutated=${esc(res.lifecycle_mutated)}</div>
      </div>`;
    }
    wfToast("HITL 治理提案已入队列（未自动变更状态）");
    if (typeof loadWorkforceLiveDriftAndHitl === "function") await loadWorkforceLiveDriftAndHitl();
    if (typeof loadOverview === "function") await loadOverview();
  } catch (err) {
    if (outBox) {
      outBox.innerHTML = `<div class="empty">提交失败: ${esc(err.message || err)}</div>`;
    }
    wfToast(`提交 HITL 提案失败: ${err.message || err}`, true);
  }
}

async function loadWorkforceReportsAndRisks(deid) {
  const risksBox = document.getElementById("workforce-risks-box");
  const histBox = document.getElementById("workforce-history-box");
  if (!deid) return;
  try {
    const [rData, hData] = await Promise.all([
      apiGet(`/api/v1/body/employees/${encodeURIComponent(deid)}/risks`),
      apiGet(`/api/v1/body/employees/${encodeURIComponent(deid)}/reports?limit=15`),
    ]);
    if (risksBox) {
      const risks = rData.risks || [];
      risksBox.innerHTML = risks.length
        ? risks.map((rk) => `
            <div class="list-item" style="padding:6px 8px;">
              <div class="item-top"><span class="badge ${rk.severity === "critical" || rk.severity === "high" ? "badge-err" : "badge-warn"}">${esc(rk.severity)}</span><span class="mono" style="font-size:11px;">×${esc(rk.count)}</span></div>
              <div style="font-size:12px;margin-top:3px;">${esc(rk.title)}</div>
            </div>
          `).join("")
        : `<div class="empty">当前时间窗无风险告警</div>`;
    }
    if (histBox) {
      const reports = hData.reports || [];
      histBox.innerHTML = reports.length
        ? reports.map((rep) => `
            <div class="list-item" style="padding:6px 8px;">
              <div class="item-top">
                <span class="mono" style="font-size:11px;">${esc(rep.report_id)}</span>
                <span class="badge">${esc(rep.cadence)}</span>
              </div>
              <div class="muted-text mono" style="font-size:10px;">
                KPI=${Number(rep.kpi?.overall_score || 0).toFixed(1)} · ${esc(String(rep.generated_at || "").slice(0, 19))}
              </div>
            </div>
          `).join("")
        : `<div class="empty">暂无历史快照</div>`;
    }
  } catch (err) {
    if (risksBox) risksBox.innerHTML = `<div class="empty">加载风险失败: ${esc(err.message || err)}</div>`;
  }
}

async function generateWorkforceReport() {
  if (!wfSelectedDeid) return;
  const cadence = document.getElementById("wf-report-cadence")?.value || "weekly";
  const narrative = Boolean(document.getElementById("wf-report-narrative")?.checked);
  const box = document.getElementById("workforce-report-box");
  try {
    const res = await apiPost(`/api/v1/body/employees/${encodeURIComponent(wfSelectedDeid)}/reports`, {
      cadence,
      narrative,
      save: true,
    });
    if (box) {
      const monthlyHtml = (typeof renderWorkforceMonthlyRetro === "function")
        ? renderWorkforceMonthlyRetro(res.report)
        : "";
      const promptHtml = res.report?.narrative_prompt
        ? `<div class="mt-8"><strong>Narrative Prompt:</strong><pre class="md-pre" style="max-height:140px;overflow:auto;">${esc(res.report.narrative_prompt)}</pre></div>`
        : "";
      box.innerHTML = `${monthlyHtml}<pre class="md-pre" style="max-height:240px;overflow:auto;">${esc(res.markdown || "")}</pre>${promptHtml}`;
    }
    wfToast(`已生成并保存 ${cadence} 快照`);
    await Promise.all([loadWorkforceReportsAndRisks(wfSelectedDeid), loadWorkforceKpi(wfSelectedDeid)]);
  } catch (err) {
    wfToast(`生成报告失败: ${err.message || err}`, true);
  }
}

async function previewWorkforceReportMd() {
  if (!wfSelectedDeid) return;
  const cadence = document.getElementById("wf-report-cadence")?.value || "weekly";
  const narrative = Boolean(document.getElementById("wf-report-narrative")?.checked);
  const box = document.getElementById("workforce-report-box");
  if (!box) return;
  try {
    const rep = await apiGet(`/api/v1/body/employees/${encodeURIComponent(wfSelectedDeid)}/report-export?cadence=${encodeURIComponent(cadence)}&format=markdown&narrative=${narrative}`);
    box.innerHTML = `<pre class="md-pre" style="max-height:260px;overflow:auto;">${esc(rep.content || "")}</pre>`;
  } catch (err) {
    box.innerHTML = `<div class="empty">预览失败: ${esc(err.message || err)}</div>`;
  }
}

function openWorkforceReportHtml() {
  if (!wfSelectedDeid) return;
  const cadence = document.getElementById("wf-report-cadence")?.value || "weekly";
  const url = `/api/v1/body/employees/${encodeURIComponent(wfSelectedDeid)}/report-export?cadence=${encodeURIComponent(cadence)}&format=html`;
  window.open(url, "_blank", "noopener");
}

async function loadWorkforceShadow(deid) {
  const badge = document.getElementById("wf-shadow-ready-badge");
  const summaryBox = document.getElementById("wf-shadow-summary-box");
  const recordsBox = document.getElementById("wf-shadow-records-box");
  try {
    const s = await apiGet(`/api/v1/body/employees/${encodeURIComponent(deid)}/shadow`);
    if (badge) {
      badge.className = `badge mono ${s.ready_to_graduate ? "badge-ok" : "badge-warn"}`;
      badge.innerText = s.ready_to_graduate ? "可转正" : "待达标";
    }
    if (summaryBox) {
      const agree = (Number(s.agreement_rate || 0) * 100).toFixed(1);
      const comp = (Number(s.process_compliance_rate || 0) * 100).toFixed(1);
      const blockers = Array.isArray(s.blockers) ? s.blockers : [];
      const blockerHtml = blockers.length
        ? `<div style="margin-top:4px;color:var(--warn-text, #b45309);">阻塞项：${blockers.map((b) => esc(b)).join("；")}</div>`
        : `<div style="margin-top:4px;color:var(--ok-text, #15803d);">已满足影子实习期转正门槛</div>`;
      summaryBox.innerHTML = `<span class="mono">状态=${esc(s.lifecycle)} · 已对账=${esc(s.reconciled_samples)}/${esc(s.policy?.min_reconciled_samples ?? 5)} · 待复核=${esc(s.pending_samples)} · 一致率=${agree}% · 过程合规率=${comp}% · 越权=${esc(s.policy_breach_count)}</span>${blockerHtml}`;
    }
    if (recordsBox) {
      const recs = Array.isArray(s.recent_records) ? s.recent_records : [];
      recordsBox.innerHTML = recs.length
        ? recs.map((r) => `
          <div class="muted-text mono" style="font-size:11px;padding:3px 0;border-bottom:1px dashed var(--border);">
            <span class="badge ${r.verdict === "exact_match" ? "badge-ok" : (r.verdict === "policy_breach" ? "badge-err" : "badge-warn")}">${esc(r.verdict)}</span>
            <strong>${esc(r.case_ref)}</strong> · 建议: ${esc(r.proposed_action)} · 人工: ${esc(r.human_action || "待复核")}
          </div>`).join("")
        : `<div class="empty">暂无影子对账记录</div>`;
    }
  } catch (err) {
    if (badge) {
      badge.className = "badge mono badge-err";
      badge.innerText = "加载失败";
    }
    if (summaryBox) summaryBox.innerHTML = `加载影子状态失败: ${esc(err.message || err)}`;
  }
}

async function submitWorkforceShadowRecord() {
  if (!wfSelectedDeid) return;
  const caseRef = (document.getElementById("wf-shadow-case")?.value || "").trim();
  const proposed = (document.getElementById("wf-shadow-proposed")?.value || "").trim();
  const human = (document.getElementById("wf-shadow-human")?.value || "").trim();
  if (!caseRef || !proposed) {
    wfToast("请填写 case_ref 与建议动作", true);
    return;
  }
  try {
    const rec = await apiPost(`/api/v1/body/employees/${encodeURIComponent(wfSelectedDeid)}/shadow`, {
      case_ref: caseRef,
      proposed_action: proposed,
      human_action: human || null,
    });
    wfToast(`已记录影子对账 (${rec.verdict})`);
    await Promise.all([
      loadWorkforceShadow(wfSelectedDeid),
      loadWorkforceReportsAndRisks(wfSelectedDeid),
    ]);
  } catch (err) {
    wfToast(`记录影子对账失败: ${err.message || err}`, true);
  }
}

async function graduateWorkforceShadow() {
  if (!wfSelectedDeid) return;
  try {
    const res = await apiPost(`/api/v1/body/employees/${encodeURIComponent(wfSelectedDeid)}/shadow/graduate`, {
      actor: "webui-operator",
    });
    wfToast(`转正成功: ${res.deid} -> ${res.lifecycle}`);
    await selectWorkforceEmployee(wfSelectedDeid, true);
  } catch (err) {
    wfToast(`转正被门禁阻断: ${err.message || err}`, true);
  }
}
