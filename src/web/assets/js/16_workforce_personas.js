/* ─── RFC 40: CEO 经营驾驶舱 / HR 人才漏斗与 PIP / 数字员工证据化自省 ───────── */
let wfPersonaMode = "all";

document.addEventListener("DOMContentLoaded", () => {
  document.querySelectorAll(".wf-persona-btn").forEach((btn) => {
    btn.addEventListener("click", () => {
      const mode = btn.getAttribute("data-wf-persona") || "all";
      switchWorkforcePersona(mode);
    });
  });

  document.getElementById("btn-wf-ceo-refresh")?.addEventListener("click", loadWorkforceCeoPanel);
  document.getElementById("btn-wf-hr-refresh")?.addEventListener("click", loadWorkforceHrPanel);
  document.getElementById("btn-wf-self-fleet-refresh")?.addEventListener("click", loadWorkforceSelfFleetPanel);
  document.getElementById("btn-wf-self-retro-refresh")?.addEventListener("click", () => {
    if (wfSelectedDeid) loadWorkforceSelfRetroAndPip(wfSelectedDeid);
  });
  document.getElementById("btn-wf-retro-commit")?.addEventListener("click", submitWorkforceSelfRetro);
  document.getElementById("btn-wf-pip-start")?.addEventListener("click", submitWorkforcePipStart);
  document.getElementById("btn-wf-pip-close")?.addEventListener("click", submitWorkforcePipClose);
});

function switchWorkforcePersona(mode) {
  wfPersonaMode = mode || "all";
  document.querySelectorAll(".wf-persona-btn").forEach((btn) => {
    const active = (btn.getAttribute("data-wf-persona") || "all") === wfPersonaMode;
    btn.classList.toggle("btn-primary", active);
    btn.classList.toggle("btn-ghost", !active);
  });

  const setShow = (id, show) => {
    const el = document.getElementById(id);
    if (el) el.style.display = show ? "" : "none";
  };

  const showAll = wfPersonaMode === "all";
  setShow("workforce-ceo-panel", showAll || wfPersonaMode === "ceo");
  setShow("workforce-hr-panel", showAll || wfPersonaMode === "hr");
  setShow("workforce-self-fleet-panel", showAll || wfPersonaMode === "self");
  setShow("workforce-live-drift-panel", showAll || wfPersonaMode === "ceo");
  setShow("workforce-hitl-queue-panel", showAll || wfPersonaMode === "ceo" || wfPersonaMode === "hr");
  setShow("workforce-fleet-panel", showAll || wfPersonaMode === "ceo");

  if (wfPersonaMode === "ceo") loadWorkforceCeoPanel();
  if (wfPersonaMode === "hr") loadWorkforceHrPanel();
  if (wfPersonaMode === "self") loadWorkforceSelfFleetPanel();
}

async function loadWorkforcePersonas() {
  await Promise.allSettled([
    loadWorkforceCeoPanel(),
    loadWorkforceHrPanel(),
    loadWorkforceSelfFleetPanel(),
  ]);
}

async function loadWorkforceCeoPanel() {
  const kpiBox = document.getElementById("workforce-ceo-kpis");
  const goalBox = document.getElementById("workforce-ceo-goals");
  const brainBox = document.getElementById("workforce-ceo-brains");
  const recBox = document.getElementById("workforce-ceo-recs");
  if (!kpiBox) return;

  const win = document.getElementById("wf-ceo-window")?.value || "7d";
  const hr = document.getElementById("wf-ceo-hour-rate")?.value || "65";
  const mins = document.getElementById("wf-ceo-mins-ticket")?.value || "35";
  const tok = document.getElementById("wf-ceo-token-price")?.value || "6";

  try {
    const r = await apiGet(
      `/api/v1/body/employees/exec-summary?window=${encodeURIComponent(win)}&human_hour_rate_usd=${encodeURIComponent(hr)}&est_human_mins_per_ticket=${encodeURIComponent(mins)}&usd_per_1m_tokens=${encodeURIComponent(tok)}`
    );
    const re = r.risk_exposure || {};
    const fmt = (n, d = 2) => Number(n || 0).toFixed(d);
    const riskBadge = re.concentration_warning
      ? `<span class="badge badge-err">集中度告警 ${fmt(re.single_brain_concentration_pct, 0)}%</span>`
      : `<span class="badge badge-ok">分散 ${fmt(re.single_brain_concentration_pct, 0)}%</span>`;

    kpiBox.innerHTML = [
      `<div class="card" style="padding:8px;"><div class="muted-text" style="font-size:11px;">净 ROI（估算）</div><strong style="font-size:16px;">$${fmt(r.net_roi_usd)}</strong><div class="muted-text" style="font-size:10px;">倍数 ${fmt(r.roi_multiple)}x · 节省 ${fmt(r.est_human_hours_saved, 1)}h</div></div>`,
      `<div class="card" style="padding:8px;"><div class="muted-text" style="font-size:11px;">单票成本 / 关单</div><strong style="font-size:16px;">$${fmt(r.cost_per_ticket_usd)}</strong><div class="muted-text" style="font-size:10px;">关单 ${esc(r.total_closed_tickets)} · 算力 $${fmt(r.est_token_cost_usd)}</div></div>`,
      `<div class="card" style="padding:8px;"><div class="muted-text" style="font-size:11px;">在岗 / 总编制</div><strong style="font-size:16px;">${esc(r.active_employees)} / ${esc(r.total_employees)}</strong><div class="muted-text" style="font-size:10px;">高自治 ${esc(re.active_high_autonomy_count)} · 临期租约 ${esc(re.expiring_leases_24h)}</div></div>`,
      `<div class="card" style="padding:8px;"><div class="muted-text" style="font-size:11px;">风险敞口</div><div style="margin-top:3px;">${riskBadge}</div><div class="muted-text" style="font-size:10px;">PIP/否决 ${esc(re.vetoed_or_pip_count)} · 待审 ${esc(re.pending_hitl_count)} · 未核实自省 ${esc(re.unverified_self_retro_count)}</div></div>`,
    ].join("");

    const goals = Array.isArray(r.goal_rollups) ? r.goal_rollups : [];
    goalBox.innerHTML = goals.length
      ? goals.map((g) => `<div class="muted-text mono" style="font-size:11px;padding:3px 0;border-bottom:1px dashed var(--border);"><strong>${esc(g.team_goal_ref)}</strong> · ${esc(g.employee_count)} 人 · 达成 ${fmt(Number(g.avg_okr_progress || 0) * 100, 1)}% · 红灯 ${esc(g.red_kr_count)} · 否决 ${esc(g.vetoed_count)}</div>`).join("")
      : `<div class="empty">暂无关联 team_goal_ref 的战略目标汇总</div>`;

    const brains = Array.isArray(r.brain_economics) ? r.brain_economics : [];
    brainBox.innerHTML = brains.length
      ? brains.map((b) => `<div class="muted-text mono" style="font-size:11px;padding:3px 0;border-bottom:1px dashed var(--border);"><strong>${esc(b.brain_ref)}</strong> · ${esc(b.employee_count)} 人 · 关单 ${esc(b.closed_tickets)} · ROI $${fmt(b.net_roi_usd)} · 单票 $${fmt(b.cost_per_ticket_usd)}</div>`).join("")
      : `<div class="empty">暂无跨大脑经济账数据</div>`;

    const recs = Array.isArray(r.top_recommendations) ? r.top_recommendations : [];
    recBox.innerHTML = recs.length
      ? recs.map((x) => `<span class="badge" style="margin-right:4px;margin-bottom:4px;">${esc(x)}</span>`).join("")
      : `<span class="muted-text" style="font-size:11px;">当前无紧急经营告警。</span>`;
  } catch (err) {
    kpiBox.innerHTML = `<div class="empty">CEO 经营摘要加载失败: ${esc(err.message || err)}</div>`;
  }
}

async function loadWorkforceHrPanel() {
  const svgBox = document.getElementById("workforce-hr-funnel-svg");
  const tableBox = document.getElementById("workforce-hr-pipeline-list");
  const metaBox = document.getElementById("workforce-hr-meta");
  if (!svgBox) return;

  try {
    const r = await apiGet("/api/v1/body/employees/hr-funnel?window=14d");
    const stages = Array.isArray(r.stages) ? r.stages : [];
    const maxCount = Math.max(1, ...stages.map((s) => Number(s.count || 0)));
    const colors = ["#d97706", "#2563eb", "#16a34a", "#dc2626", "#64748b"];
    const bars = stages.map((s, idx) => {
      const y = 8 + idx * 24;
      const w = Math.max(8, Math.round((Number(s.count || 0) / maxCount) * 260));
      const color = colors[idx % colors.length];
      return `<text x="4" y="${y + 13}" font-size="11" fill="#334155">${esc(s.label)}</text>`
        + `<rect x="115" y="${y}" width="${w}" height="16" rx="4" fill="${color}" fill-opacity="0.85"></rect>`
        + `<text x="${122 + w}" y="${y + 13}" font-size="11" fill="#0f172a" font-weight="600">${esc(s.count)}</text>`;
    }).join("");
    svgBox.innerHTML = `<svg viewBox="0 0 430 ${Math.max(130, stages.length * 24 + 14)}" width="100%" style="max-width:460px;height:auto;display:block;">${bars}</svg>`;

    if (metaBox) {
      const reviewCovText = (Number(r.total_employees || 0) === 0 || r.review_coverage_applicable === false)
        ? "N/A (0/0)"
        : `${Number(r.review_coverage_pct || 0).toFixed(1)}%`;
      metaBox.innerHTML = `总编制 <strong>${esc(r.total_employees)}</strong> · 360 考评覆盖率 <strong>${esc(reviewCovText)}</strong> · 进行中 PIP <strong>${esc(r.active_pip_count)}</strong>（达标待批 ${esc(r.pip_ready_count)}）· 校准告警 <strong>${esc(r.calibration_alert_count)}</strong>`;
    }

    const items = Array.isArray(r.items) ? r.items : [];
    if (tableBox) {
      tableBox.innerHTML = items.length
        ? items.map((it) => {
            const blockers = (it.blockers || []).length ? `阻断: ${esc(it.blockers.join("；"))}` : "无阻断";
            const pipBadge = it.pip_ready_to_restore
              ? `<span class="badge badge-ok">PIP 达标待批</span>`
              : (it.active_pip_id ? `<span class="badge badge-err">PIP 进行中</span>` : "");
            return `<div class="list-item wf-jump-emp" data-deid="${esc(it.deid)}" data-jump-tab="self-retro" style="cursor:pointer;padding:6px 8px;">`
              + `<div class="item-top" style="gap:6px;flex-wrap:wrap;"><strong>${esc(it.display_name)}</strong><div>${pipBadge} <span class="badge mono">${esc(it.stage)}</span></div></div>`
              + `<div class="muted-text" style="font-size:11px;margin-top:2px;">停留 ${esc(it.days_in_stage)} 天 · ${blockers}</div>`
              + `</div>`;
          }).join("")
        : `<div class="empty">暂无人才漏斗明细</div>`;
      bindJumpEmployeeHandlers(tableBox);
    }
  } catch (err) {
    svgBox.innerHTML = `<div class="empty">HR 人才漏斗加载失败: ${esc(err.message || err)}</div>`;
  }
}

async function loadWorkforceSelfFleetPanel() {
  const kpiBox = document.getElementById("workforce-self-fleet-kpis");
  const listBox = document.getElementById("workforce-self-fleet-list");
  if (!kpiBox) return;

  try {
    const r = await apiGet("/api/v1/body/employees/self-retro-fleet?window=7d");
    const pct = (v) => `${(Number(v || 0) * 100).toFixed(1)}%`;
    kpiBox.innerHTML = [
      `<div class="card" style="padding:8px;"><div class="muted-text" style="font-size:11px;">自省覆盖率</div><strong style="font-size:16px;">${pct(r.retro_adoption_rate)}</strong><div class="muted-text" style="font-size:10px;">${esc(r.employees_with_retro)} / ${esc(r.total_employees)} 位员工</div></div>`,
      `<div class="card" style="padding:8px;"><div class="muted-text" style="font-size:11px;">承诺改善率</div><strong style="font-size:16px;">${pct(r.followup_improvement_rate)}</strong><div class="muted-text" style="font-size:10px;">改善 ${esc(r.total_improved)} · 持平 ${esc(r.total_flat)} · 退步 ${esc(r.total_regressed)}</div></div>`,
      `<div class="card" style="padding:8px;"><div class="muted-text" style="font-size:11px;">未核实声明告警</div><strong style="font-size:16px;color:${r.total_unverified_claims > 0 ? "#b91c1c" : "#15803d"};">${esc(r.total_unverified_claims)}</strong><div class="muted-text" style="font-size:10px;">防幻觉硬校验</div></div>`,
    ].join("");

    const rows = Array.isArray(r.employees) ? r.employees : [];
    if (listBox) {
      listBox.innerHTML = rows.length
        ? rows.map((e) => `<div class="list-item wf-jump-emp" data-deid="${esc(e.deid)}" data-jump-tab="self-retro" style="cursor:pointer;padding:6px 8px;">`
            + `<div class="item-top" style="gap:6px;"><strong>${esc(e.display_name)}</strong><span class="badge ${e.unverified_claims_total > 0 ? "badge-err" : "badge-ok"}">复盘 ${esc(e.retro_count)} 次 · 未核实 ${esc(e.unverified_claims_total)}</span></div>`
            + `<div class="muted-text mono" style="font-size:11px;">improved=${esc(e.improved_count)} flat=${esc(e.flat_count)} regressed=${esc(e.regressed_count)}</div>`
            + `</div>`).join("")
        : `<div class="empty">暂无数字员工自省汇总</div>`;
      bindJumpEmployeeHandlers(listBox);
    }
  } catch (err) {
    kpiBox.innerHTML = `<div class="empty">自省总览加载失败: ${esc(err.message || err)}</div>`;
  }
}

function bindJumpEmployeeHandlers(container) {
  container.querySelectorAll(".wf-jump-emp").forEach((el) => {
    el.addEventListener("click", async () => {
      const deid = el.getAttribute("data-deid") || "";
      const tab = el.getAttribute("data-jump-tab") || "self-retro";
      if (!deid) return;
      wfActiveTab = tab;
      await selectWorkforceEmployee(deid);
    });
  });
}

async function loadWorkforceSelfRetroAndPip(deid) {
  const pktBox = document.getElementById("wf-self-retro-packet-box");
  const histBox = document.getElementById("wf-self-retro-history-box");
  const pipBox = document.getElementById("wf-pip-status-box");
  if (!pktBox) return;

  try {
    const [retroData, pipData] = await Promise.all([
      apiGet(`/api/v1/body/employees/${encodeURIComponent(deid)}/self-retro?window=7d`),
      apiGet(`/api/v1/body/employees/${encodeURIComponent(deid)}/pip?window=14d`),
    ]);
    const p = retroData.packet || {};
    const clusters = Array.isArray(p.root_cause_clusters) ? p.root_cause_clusters : [];
    const evidences = Array.isArray(p.evidence_ledger) ? p.evidence_ledger : [];
    const followups = Array.isArray(p.commitment_followups) ? p.commitment_followups : [];

    pktBox.innerHTML = `<div class="muted-text mono" style="font-size:11px;margin-bottom:6px;">KPI=${Number(p.kpi_overall || 0).toFixed(1)} · OKR否决=${esc(p.okr_vetoed)} · 红灯KR=${esc(p.red_kr_count)} · 证据=${esc(evidences.length)} · 根因聚类=${esc(clusters.length)}</div>`
      + (clusters.length
        ? `<div style="margin-bottom:6px;">${clusters.map((c) => `<span class="badge badge-warn" style="margin-right:4px;">${esc(c.category)}: ${esc(c.count)}</span>`).join("")}</div>`
        : "")
      + (followups.length
        ? `<div style="margin-bottom:6px;"><strong>上期承诺履约：</strong>${followups.map((f) => `<div class="muted-text mono" style="font-size:11px;"><span class="badge ${f.status === "improved" ? "badge-ok" : (f.status === "regressed" ? "badge-err" : "")}">${esc(f.status)}</span> ${esc(f.baseline_count)}→${esc(f.current_count)} · ${esc(f.rule_text)}</div>`).join("")}</div>`
        : "")
      + (evidences.length
        ? evidences.slice(0, 6).map((ev) => `<div class="muted-text mono" style="font-size:10px;padding:2px 0;border-bottom:1px dashed var(--border);">[${esc(ev.category)}] ${esc(ev.evidence_id)} — ${esc(ev.summary)}</div>`).join("")
        : `<div class="empty">当前窗口无摩擦/拦截证据（运行平稳）</div>`);

    const hist = Array.isArray(retroData.history) ? retroData.history : [];
    if (histBox) {
      histBox.innerHTML = hist.length
        ? hist.map((rec) => `<div class="muted-text mono" style="font-size:11px;padding:3px 0;border-bottom:1px dashed var(--border);"><strong>${esc(String(rec.committed_at || "").slice(0, 19))}</strong> · 已核实=${esc((rec.verified_evidence_refs || []).length)} · 未核实声明=${esc(rec.unverified_claims_count)} · 承诺=${esc((rec.next_shift_commitments || []).length)}</div>`).join("")
        : `<div class="empty">暂无历史自省记录</div>`;
    }

    if (pipBox) {
      const act = pipData.active;
      if (act && act.plan) {
        const pipIdIn = document.getElementById("wf-pip-close-id");
        if (pipIdIn && !pipIdIn.value) pipIdIn.value = act.plan.pip_id;
        const blockers = (act.blockers || []).length ? `<div style="color:#b45309;font-size:11px;">阻断: ${esc(act.blockers.join("；"))}</div>` : `<div style="color:#15803d;font-size:11px;">已达标，建议发起 HITL 恢复 Active</div>`;
        pipBox.innerHTML = `<div class="mono" style="font-size:11px;"><strong>${esc(act.plan.pip_id)}</strong> · target_kpi>=${esc(act.plan.target_min_kpi)} · 当前KPI=${Number(act.current_kpi || 0).toFixed(1)} · 红线=${esc(act.current_redlines)} · 关单=${esc(act.current_closed_tickets)}</div>${blockers}`;
      } else {
        pipBox.innerHTML = `<div class="empty">当前无进行中的 PIP 计划（历史 ${(pipData.history || []).length} 条）</div>`;
      }
    }
  } catch (err) {
    pktBox.innerHTML = `<div class="empty">加载自省与 PIP 数据失败: ${esc(err.message || err)}</div>`;
  }
}

async function submitWorkforceSelfRetro() {
  if (!wfSelectedDeid) return;
  const well = (document.getElementById("wf-retro-well")?.value || "").trim();
  const wrong = (document.getElementById("wf-retro-wrong")?.value || "").trim();
  const evRef = (document.getElementById("wf-retro-evref")?.value || "").trim();
  const commitRaw = (document.getElementById("wf-retro-commit")?.value || "").trim();
  const commits = [];
  if (commitRaw) {
    const idx = commitRaw.indexOf(":");
    if (idx > 0) {
      commits.push({ target_category: commitRaw.slice(0, idx).trim(), rule_text: commitRaw.slice(idx + 1).trim() });
    } else {
      commits.push({ target_category: "general", rule_text: commitRaw });
    }
  }
  try {
    const rec = await apiPost(`/api/v1/body/employees/${encodeURIComponent(wfSelectedDeid)}/self-retro`, {
      window: "7d",
      what_went_well: well ? [well] : [],
      what_went_wrong: wrong ? [wrong] : [],
      evidence_refs: evRef ? [evRef] : [],
      root_causes: [],
      next_shift_commitments: commits,
    });
    wfToast(`已提交自省 ${rec.retro_id}（未核实声明=${rec.unverified_claims_count}）`);
    await Promise.all([loadWorkforceSelfRetroAndPip(wfSelectedDeid), loadWorkforceSelfFleetPanel()]);
  } catch (err) {
    wfToast(`提交自省失败: ${err.message || err}`, true);
  }
}

async function submitWorkforcePipStart() {
  if (!wfSelectedDeid) return;
  const owner = (document.getElementById("wf-pip-owner")?.value || "").trim() || "hr-lead";
  const reason = (document.getElementById("wf-pip-reason")?.value || "").trim() || "绩效辅导改进";
  const targetKpi = Number(document.getElementById("wf-pip-target-kpi")?.value || 75);
  try {
    const plan = await apiPost(`/api/v1/body/employees/${encodeURIComponent(wfSelectedDeid)}/pip`, {
      owner,
      reason,
      target_min_kpi: targetKpi,
      due_days: 14,
    });
    wfToast(`已发起 PIP 计划 ${plan.pip_id}`);
    await Promise.all([loadWorkforceSelfRetroAndPip(wfSelectedDeid), loadWorkforceHrPanel()]);
  } catch (err) {
    wfToast(`发起 PIP 失败: ${err.message || err}`, true);
  }
}

async function submitWorkforcePipClose() {
  if (!wfSelectedDeid) return;
  const pipId = (document.getElementById("wf-pip-close-id")?.value || "").trim();
  const outcome = document.getElementById("wf-pip-close-outcome")?.value || "passed";
  if (!pipId) {
    wfToast("请填写要结案的 PIP ID", true);
    return;
  }
  try {
    const plan = await apiPost(`/api/v1/body/employees/${encodeURIComponent(wfSelectedDeid)}/pip/close`, {
      pip_id: pipId,
      outcome,
      note: "webui-hr-close",
    });
    wfToast(`已结案 PIP ${plan.pip_id} -> ${plan.status}`);
    await Promise.all([loadWorkforceSelfRetroAndPip(wfSelectedDeid), loadWorkforceHrPanel()]);
  } catch (err) {
    wfToast(`结案 PIP 失败: ${err.message || err}`, true);
  }
}
