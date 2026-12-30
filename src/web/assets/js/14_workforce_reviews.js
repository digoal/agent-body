/* ─── RFC 34: 目标导向与结果导向绩效考评、月度复盘与三方校准 (WebUI Studio) ─── */
let wfReviewsCache = [];
let wfReviewPeriodOverride = "";

document.addEventListener("DOMContentLoaded", () => {
  document.getElementById("btn-wf-okr-builder-save")?.addEventListener("click", saveWorkforceOkrFromBuilder);
});

function wfDefaultPeriod() {
  const now = new Date();
  const y = now.getFullYear();
  const m = String(now.getMonth() + 1).padStart(2, "0");
  return `${y}-${m}`;
}

function wfConfidenceLightBadge(light, conf) {
  if (conf === null || conf === undefined || Number.isNaN(Number(conf))) return "";
  const val = Number(conf).toFixed(2);
  if (light === "green") return `<span class="badge badge-ok" title="信心度高">🟢 ${val}</span>`;
  if (light === "yellow") return `<span class="badge badge-warn" title="存在风险需关注">🟡 ${val}</span>`;
  if (light === "red") return `<span class="badge badge-err" title="高危阻塞">🔴 ${val}</span>`;
  return `<span class="badge mono">${val}</span>`;
}

function renderWorkforceMonthlyRetro(report) {
  const mr = report?.monthly_retro;
  if (!mr) return "";
  const weeks = Array.isArray(mr.weekly_trend) ? mr.weekly_trend : [];
  const gaps = Array.isArray(mr.recurring_gaps) ? mr.recurring_gaps : [];
  const split = mr.brain_attribution || null;
  const actions = Array.isArray(mr.next_month_actions) ? mr.next_month_actions : [];
  const periodLabel = String(report?.window_end || "").slice(0, 10) || "本月";

  const trendHtml = weeks.length
    ? weeks.map((w) => {
        const sc = Number(w.overall_kpi || 0);
        const pct = Math.max(2, Math.min(100, sc));
        const lbl = String(w.window_end || w.report_id || "").slice(0, 10);
        return `<div style="display:flex;align-items:center;gap:6px;font-size:11px;margin:2px 0;">
          <span class="mono" style="width:92px;">${esc(lbl)}</span>
          <div style="flex:1;height:8px;background:#e2e8f0;border-radius:4px;overflow:hidden;">
            <div style="width:${pct.toFixed(1)}%;height:100%;background:${sc >= 75 ? "#0f766e" : (sc >= 55 ? "#d97706" : "#dc2626")};"></div>
          </div>
          <span class="mono" style="width:42px;text-align:right;">${sc.toFixed(1)}</span>
          <span class="muted-text mono" style="width:68px;">工单=${esc(w.closed_tickets ?? 0)}</span>
        </div>`;
      }).join("")
    : `<div class="muted-text" style="font-size:11px;">本月暂无周度快照趋势数据</div>`;

  const splitsHtml = split
    ? `<span class="badge mono">${esc(split.from_brain)} → ${esc(split.to_brain)} (${Number(split.before_score || 0).toFixed(1)} → ${Number(split.after_score || 0).toFixed(1)}, Δ${Number(split.score_delta || 0) >= 0 ? "+" : ""}${Number(split.score_delta || 0).toFixed(1)})</span>`
    : `<span class="muted-text" style="font-size:11px;">本月无换脑切换</span>`;

  const gapsHtml = gaps.length
    ? gaps.map((g) => `<span class="badge badge-warn" style="margin:2px 4px 2px 0;">${esc(g.kind)}: ${esc(g.target)} (×${esc(g.count)})</span>`).join("")
    : `<span class="badge badge-ok">无连续复发阻塞</span>`;

  const actionsHtml = actions.length
    ? `<ul style="margin:4px 0 0 16px;padding:0;font-size:11px;">${actions.map((a) => `<li>${esc(a)}</li>`).join("")}</ul>`
    : `<div class="muted-text" style="font-size:11px;">保持当前策略</div>`;

  return `<div class="card mb-8" id="wf-monthly-retro-card" style="padding:8px 10px;border-left:3px solid #2563eb;">
    <div class="item-top" style="flex-wrap:wrap;gap:6px;">
      <strong style="font-size:12px;">📅 月度跟踪复盘 (${esc(periodLabel)})</strong>
      <span class="badge badge-ok">${esc(mr.outcome_headline || "已生成月度复盘")}</span>
    </div>
    <div class="mt-8">${trendHtml}</div>
    <div class="mt-8" style="font-size:11px;"><strong>换脑归因切分：</strong>${splitsHtml}</div>
    <div class="mt-8" style="font-size:11px;"><strong>复发盲区：</strong>${gapsHtml}</div>
    <div class="mt-8" style="font-size:11px;"><strong>下月改进动作：</strong>${actionsHtml}</div>
  </div>`;
}

async function saveWorkforceOkrFromBuilder() {
  if (!wfSelectedDeid) return;
  const teamRef = (document.getElementById("wf-b-team-ref")?.value || "").trim() || undefined;
  const objTitle = (document.getElementById("wf-b-obj-title")?.value || "").trim();
  const outcomeStmt = (document.getElementById("wf-b-outcome-stmt")?.value || "").trim() || undefined;
  const krId = (document.getElementById("wf-b-kr-id")?.value || "KR1").trim() || "KR1";
  const krTitle = (document.getElementById("wf-b-kr-title")?.value || "").trim();
  const krKind = document.getElementById("wf-b-kr-kind")?.value || "human_milestone";
  const krTarget = Number(document.getElementById("wf-b-kr-target")?.value || 1);
  const cmTitle = (document.getElementById("wf-b-cm-title")?.value || "零生产红线越界").trim();
  const cmKey = (document.getElementById("wf-b-cm-key")?.value || "redline_breaches").trim();
  const cmThresh = Number(document.getElementById("wf-b-cm-thresh")?.value || 0);

  if (!objTitle || !krTitle) {
    wfToast("请填写 Objective 标题和 KR 标题", true);
    return;
  }

  const period = wfDefaultPeriod();
  const contract = {
    contract_id: `okr-${period}`,
    period,
    team_goal_ref: teamRef,
    status: "active",
    objectives: [
      {
        obj_id: "O1",
        title: objTitle,
        parent_obj_id: teamRef,
        outcome_statement: outcomeStmt,
        key_results: [
          {
            kr_id: krId,
            title: krTitle,
            kind: krKind,
            op: "gte",
            target: Number.isFinite(krTarget) ? krTarget : 1,
            weight: 1.0,
          },
        ],
      },
    ],
    counter_metrics: [
      {
        id: "CM1",
        title: cmTitle,
        metric_key: cmKey,
        op: "eq",
        threshold: Number.isFinite(cmThresh) ? cmThresh : 0,
        veto_reason: "触发生产反指标必须一票否决",
      },
    ],
  };

  const jsonText = JSON.stringify(contract, null, 2);
  const ed = document.getElementById("wf-okr-editor");
  if (ed) ed.value = jsonText;

  try {
    await apiPost(`/api/v1/body/employees/${encodeURIComponent(wfSelectedDeid)}/okr`, {
      content: jsonText,
      format: "json",
      actor: "web-operator",
    });
    wfToast("可视化 OKR 契约已生成并保存");
    await loadWorkforceKpi(wfSelectedDeid);
  } catch (err) {
    wfToast(`保存可视化 OKR 失败: ${err.message || err}`, true);
  }
}

async function loadWorkforceFleetCalibration() {
  const box = document.getElementById("workforce-fleet-calibration-strip");
  if (!box) return;
  try {
    const data = await apiGet("/api/v1/body/employees/calibration");
    const dist = data.grade_distribution || {};
    const grades = ["S", "A", "B", "C", "D"]
      .map((g) => `<span class="badge mono">${g}: ${esc(dist[g] ?? 0)}</span>`)
      .join(" ");
    const avgObj = Number(data.avg_objective_score || 0).toFixed(1);
    const avgPeer = data.avg_peer_score !== null && data.avg_peer_score !== undefined ? Number(data.avg_peer_score).toFixed(1) : "-";
    const avgComp = data.avg_composite_score !== null && data.avg_composite_score !== undefined ? Number(data.avg_composite_score).toFixed(1) : "-";
    const modeBadge = data.forced_ranking_disabled ? `<span class="badge badge-ok">无强制 271</span>` : "";
    const driftCls = Number(data.total_drift_alerts || 0) > 0 ? "badge-warn" : "badge-ok";
    box.innerHTML = `<div class="card" style="padding:7px 9px;display:flex;align-items:center;justify-content:space-between;flex-wrap:wrap;gap:6px;">
      <div style="display:flex;align-items:center;gap:6px;flex-wrap:wrap;">
        <strong style="font-size:12px;">🎯 360 绩效校准分布</strong>
        ${modeBadge}
        ${grades}
      </div>
      <div class="muted-text mono" style="font-size:11px;display:flex;align-items:center;gap:6px;flex-wrap:wrap;">
        <span>考评=${esc(data.total_reviews ?? 0)}</span>
        <span>已定级=${esc(data.finalized_count ?? 0)}</span>
        <span>客观均分=${avgObj}</span>
        <span>横评均分=${avgPeer}</span>
        <span>综合均分=${avgComp}</span>
        <span class="badge ${driftCls}">偏差告警=${esc(data.total_drift_alerts ?? 0)}</span>
      </div>
    </div>`;
  } catch (err) {
    box.innerHTML = `<div class="muted-text" style="font-size:11px;">校准分布加载失败: ${esc(err.message || err)}</div>`;
  }
}

async function loadWorkforceReviews(deid) {
  const panel = document.getElementById("wf-review-panel");
  if (!panel || !deid) return;
  const viewerSel = document.getElementById("wf-rev-viewer");
  const viewer = viewerSel ? viewerSel.value : "manager";
  const periodInput = document.getElementById("wf-rev-period");
  const activePeriod = wfReviewPeriodOverride || (periodInput ? periodInput.value.trim() : "") || wfDefaultPeriod();

  try {
    const qs = new URLSearchParams();
    if (viewer) qs.set("viewer", viewer);
    const data = await apiGet(`/api/v1/body/employees/${encodeURIComponent(deid)}/reviews?${qs.toString()}`);
    wfReviewsCache = Array.isArray(data.reviews) ? data.reviews : [];
    const current = wfReviewsCache.find((r) => r.period === activePeriod) || wfReviewsCache[0] || null;
    renderWorkforceReviewPanel(panel, activePeriod, viewer, current);
  } catch (err) {
    panel.innerHTML = `<div class="empty">加载 360 考评失败: ${esc(err.message || err)}</div>`;
  }
}

function renderWorkforceReviewPanel(panel, activePeriod, viewer, rec) {
  const periodOptions = wfReviewsCache
    .map((r) => `<option value="${esc(r.period)}" ${rec && r.period === rec.period ? "selected" : ""}>${esc(r.period)} (${esc(r.status)})</option>`)
    .join("");

  const toolbar = `<div class="card mb-8" style="padding:8px 10px;">
    <div style="display:flex;gap:6px;flex-wrap:wrap;align-items:center;">
      <input id="wf-rev-period" class="input input-xs" style="width:105px;" type="text" value="${esc(rec ? rec.period : activePeriod)}" placeholder="YYYY-MM" />
      <select id="wf-rev-cycle" class="input input-xs">
        <option value="monthly">月度考评 (monthly)</option>
        <option value="quarterly">季度考评 (quarterly)</option>
        <option value="probation_end">转正考评 (probation_end)</option>
      </select>
      <button id="btn-wf-rev-open" class="btn btn-primary btn-xs">开启考评周期</button>
      <select id="wf-rev-viewer" class="input input-xs" title="切换视角演示定级前盲评掩码">
        <option value="manager" ${viewer === "manager" ? "selected" : ""}>主管视角 (manager)</option>
        <option value="employee" ${viewer === "employee" ? "selected" : ""}>员工视角 (盲评)</option>
        <option value="peer" ${viewer === "peer" ? "selected" : ""}>同级视角 (盲评)</option>
      </select>
      <button id="btn-wf-rev-refresh" class="btn btn-ghost btn-xs">刷新考评</button>
      ${wfReviewsCache.length ? `<select id="wf-rev-history-pick" class="input input-xs">${periodOptions}</select>` : ""}
    </div>
  </div>`;

  if (!rec) {
    panel.innerHTML = toolbar + `<div class="empty">当前数字员工尚无 360 考评周期。点击上方「开启考评周期」冻结客观证据快照（KPI + OKR + Receipts SHA-256）。</div>`;
    bindWorkforceReviewEvents();
    return;
  }

  const fe = rec.frozen_evidence || {};
  const alerts = Array.isArray(rec.drift_alerts) ? rec.drift_alerts : [];
  const alertHtml = alerts.length
    ? alerts.map((a) => `<div class="list-item" style="padding:5px 8px;border-left:3px solid ${a.severity === "high" ? "#dc2626" : "#d97706"};margin-bottom:4px;">
        <span class="badge ${a.severity === "high" ? "badge-err" : "badge-warn"}">${esc(a.code)}</span>
        <span style="font-size:11px;margin-left:6px;">${esc(a.message)}</span>
      </div>`).join("")
    : "";

  const self = rec.self_review;
  const selfClaimsHtml = self && Array.isArray(self.claims) && self.claims.length
    ? self.claims.map((c) => `<div class="list-item" style="padding:4px 6px;font-size:11px;">
        <span class="badge ${c.verified ? "badge-ok" : "badge-warn"}">${c.verified ? "✅ 已核验" : "⚠️ unverified_claim"}</span>
        <span style="margin-left:4px;">${esc(c.summary)}</span>
        <div class="muted-text mono" style="font-size:10px;">refs=${esc((c.evidence_refs || []).join(", ") || "无")} · ${esc(c.verification_note || "")}</div>
      </div>`).join("")
    : "";

  const peers = Array.isArray(rec.peer_reviews) ? rec.peer_reviews : [];
  const peersHtml = peers.length
    ? peers.map((p) => `<div class="list-item" style="padding:4px 6px;font-size:11px;">
        <div class="item-top">
          <span class="mono">${esc(p.blind_masked ? "🔒 匿名同行" : p.reviewer_id)} (${esc(p.reviewer_role)})</span>
          <span class="badge">${p.blind_masked ? "盲评中" : Number(p.weighted_score_100 || 0).toFixed(1)}</span>
        </div>
        <div class="muted-text mono" style="font-size:10px;">case=${esc(p.evidence_case_ref)} · verified=${esc(p.interaction_verified)}</div>
        ${p.blind_masked ? "" : `<div style="font-size:11px;margin-top:2px;">优点: ${esc(p.strengths || "-")} · 改进: ${esc(p.improvements || "-")}</div>`}
      </div>`).join("")
    : `<div class="muted-text" style="font-size:11px;">暂无同行横评（主管定级将自动重分配权重 75% 客观 / 25% 主管）</div>`;

  const mgr = rec.manager_review;
  const mgrSummaryHtml = mgr
    ? `<div class="list-item mb-8" style="padding:6px 8px;border-left:3px solid #0f766e;">
        <div class="item-top" style="flex-wrap:wrap;gap:6px;">
          <span><strong>最终等级: ${esc(mgr.final_grade)}</strong> · 综合分: <span class="mono">${Number(mgr.composite_score || 0).toFixed(1)}</span></span>
          <span class="badge ${mgr.finalized ? "badge-ok" : "badge-warn"}">${mgr.finalized ? "已定级归档" : "草稿"}</span>
        </div>
        <div style="font-size:11px;margin-top:3px;">${esc(mgr.rationale || "")}</div>
        <div class="muted-text mono" style="font-size:10px;margin-top:3px;">
          建议租约: ${esc(mgr.governance_action_plan?.recommended_lease_tier || "-")} · 动作: ${esc(mgr.governance_action_plan?.action_kind || "-")}
          ${mgr.hitl_request_id ? ` · HITL=${esc(mgr.hitl_request_id)}` : ""}
        </div>
      </div>`
    : "";

  const header = `<div class="card mb-8" style="padding:8px 10px;">
    <div class="item-top" style="flex-wrap:wrap;gap:6px;">
      <div>
        <strong>考评周期 ${esc(rec.period)}</strong>
        <span class="badge mono" style="margin-left:4px;">${esc(rec.cycle_kind)}</span>
        <span class="badge ${rec.status === "finalized" ? "badge-ok" : "badge-warn"}" style="margin-left:4px;">${esc(rec.status)}</span>
        ${fe.veto_triggered ? `<span class="badge badge-err" style="margin-left:4px;">VETO 封顶</span>` : ""}
      </div>
      <div class="mono" style="font-size:11px;">
        客观结果基线: <strong>${Number(fe.objective_outcome_score || 0).toFixed(1)}</strong>
        · 横评均分: ${rec.peer_avg_score !== null && rec.peer_avg_score !== undefined ? Number(rec.peer_avg_score).toFixed(1) : "-"}
        · sha=${esc(String(fe.evidence_sha256 || "").slice(0, 10))}
      </div>
    </div>
    ${alertHtml ? `<div class="mt-8">${alertHtml}</div>` : ""}
  </div>`;

  const grid3 = `<div style="display:grid;grid-template-columns:repeat(auto-fit,minmax(250px,1fr));gap:8px;">
    <div class="card" style="padding:8px 10px;">
      <div style="font-size:12px;font-weight:600;margin-bottom:6px;">1️⃣ 客观证据快照 (已冻结)</div>
      <div class="mono" style="font-size:11px;line-height:1.7;">
        <div>OKR 加权分: <strong>${fe.okr_weighted_score !== null && fe.okr_weighted_score !== undefined ? Number(fe.okr_weighted_score).toFixed(2) : "未配置"}</strong> (${esc(fe.okr_verdict || "-")})</div>
        <div>KPI 综合分: <strong>${Number(fe.kpi_overall_score || 0).toFixed(1)}</strong></div>
        <div>交付=${Number(fe.delivery_score || 0).toFixed(1)} · 安全=${Number(fe.safety_score || 0).toFixed(1)} · 自治=${Number(fe.autonomy_score || 0).toFixed(1)}</div>
        <div>闭环工单=${esc(fe.closed_tickets ?? 0)} · 一次通过率=${(Number(fe.first_pass_rate || 0) * 100).toFixed(1)}% · 红线=${esc(fe.redline_breaches ?? 0)}</div>
        <div class="muted-text">有效回执: ${esc((fe.valid_receipt_ids || []).length)} 条 · 有效 KR: ${esc((fe.valid_kr_ids || []).join(", ") || "无")}</div>
      </div>
    </div>

    <div class="card" style="padding:8px 10px;">
      <div style="font-size:12px;font-weight:600;margin-bottom:6px;">2️⃣ 证据锚定自评</div>
      ${selfClaimsHtml ? `<div class="mb-8">${selfClaimsHtml}</div>` : ""}
      <div style="display:flex;flex-direction:column;gap:5px;">
        <div style="display:flex;gap:5px;">
          <select id="wf-self-grade" class="input input-xs">
            <option value="S">自评 S</option><option value="A">自评 A</option><option value="B" selected>自评 B</option><option value="C">自评 C</option><option value="D">自评 D</option>
          </select>
          <input id="wf-self-refs" class="input input-xs flex-1" type="text" placeholder="证据引用 (receipt_id / kr_id，逗号分隔)" />
        </div>
        <input id="wf-self-claim" class="input input-xs" type="text" placeholder="核心结果声明（无有效证据将被标记 unverified_claim）" />
        <input id="wf-self-rca" class="input input-xs" type="text" placeholder="未达标根因分析 (RCA)" />
        <button id="btn-wf-self-submit" class="btn btn-primary btn-xs">提交证据锚定自评</button>
      </div>
    </div>

    <div class="card" style="padding:8px 10px;">
      <div style="font-size:12px;font-weight:600;margin-bottom:6px;">3️⃣ 交互门控盲评横评</div>
      <div class="mb-8" style="max-height:110px;overflow:auto;">${peersHtml}</div>
      <div style="display:flex;flex-direction:column;gap:5px;">
        <div style="display:flex;gap:5px;">
          <input id="wf-peer-reviewer" class="input input-xs flex-1" type="text" placeholder="评议人 ID (严禁自评)" />
          <input id="wf-peer-case" class="input input-xs flex-1" type="text" placeholder="协作案例 case_ref" />
        </div>
        <div style="display:grid;grid-template-columns:repeat(4,1fr);gap:4px;">
          <input id="wf-peer-acc" class="input input-xs" type="number" min="1" max="5" step="0.5" value="4" title="结果准确性 (1-5)" />
          <input id="wf-peer-sla" class="input input-xs" type="number" min="1" max="5" step="0.5" value="4" title="SLA可靠性 (1-5)" />
          <input id="wf-peer-ho" class="input input-xs" type="number" min="1" max="5" step="0.5" value="4" title="交接清晰度 (1-5)" />
          <input id="wf-peer-safe" class="input input-xs" type="number" min="1" max="5" step="0.5" value="5" title="零副作用 (1-5)" />
        </div>
        <input id="wf-peer-strengths" class="input input-xs" type="text" placeholder="优点 / 突出贡献" />
        <button id="btn-wf-peer-submit" class="btn btn-primary btn-xs">提交同行盲评</button>
      </div>
    </div>
  </div>`;

  const managerCard = `<div class="card mt-8" style="padding:8px 10px;">
    <div style="font-size:12px;font-weight:600;margin-bottom:6px;">4️⃣ 主管评定与三方校准 (Fail-Closed 红线封顶 · 无强制 271)</div>
    ${mgrSummaryHtml}
    <div style="display:flex;gap:6px;flex-wrap:wrap;align-items:center;">
      <input id="wf-mgr-id" class="input input-xs" style="width:120px;" type="text" value="human-manager" placeholder="主管 ID" />
      <select id="wf-mgr-grade" class="input input-xs">
        <option value="S">S (卓越)</option><option value="A">A (超预期)</option><option value="B" selected>B (符合预期)</option><option value="C">C (待改进)</option><option value="D">D (不合格)</option>
      </select>
      <input id="wf-mgr-score" class="input input-xs" style="width:105px;" type="number" min="0" max="100" step="1" placeholder="主观分(可选)" />
      <input id="wf-mgr-rationale" class="input input-xs flex-1" style="min-width:160px;" type="text" placeholder="校准依据 / 结果评价" />
      <label style="font-size:11px;display:inline-flex;align-items:center;gap:3px;color:var(--muted);">
        <input id="wf-mgr-hitl" type="checkbox" /> 同步提交 HITL 审批提案
      </label>
      <button id="btn-wf-mgr-submit" class="btn btn-primary btn-xs">定级并完成校准</button>
    </div>
  </div>`;

  panel.innerHTML = toolbar + header + grid3 + managerCard;
  bindWorkforceReviewEvents();
}

function bindWorkforceReviewEvents() {
  document.getElementById("btn-wf-rev-open")?.addEventListener("click", openWorkforceReviewCycle);
  document.getElementById("btn-wf-rev-refresh")?.addEventListener("click", () => {
    wfReviewPeriodOverride = (document.getElementById("wf-rev-period")?.value || "").trim();
    if (wfSelectedDeid) loadWorkforceReviews(wfSelectedDeid);
  });
  document.getElementById("wf-rev-viewer")?.addEventListener("change", () => {
    if (wfSelectedDeid) loadWorkforceReviews(wfSelectedDeid);
  });
  document.getElementById("wf-rev-history-pick")?.addEventListener("change", (ev) => {
    wfReviewPeriodOverride = ev.target.value || "";
    if (wfSelectedDeid) loadWorkforceReviews(wfSelectedDeid);
  });
  document.getElementById("btn-wf-self-submit")?.addEventListener("click", submitWorkforceSelfReview);
  document.getElementById("btn-wf-peer-submit")?.addEventListener("click", submitWorkforcePeerReview);
  document.getElementById("btn-wf-mgr-submit")?.addEventListener("click", submitWorkforceManagerReview);
}

async function openWorkforceReviewCycle() {
  if (!wfSelectedDeid) return;
  const period = (document.getElementById("wf-rev-period")?.value || "").trim() || wfDefaultPeriod();
  const cycle_kind = document.getElementById("wf-rev-cycle")?.value || "monthly";
  try {
    await apiPost(`/api/v1/body/employees/${encodeURIComponent(wfSelectedDeid)}/reviews`, {
      period,
      cycle_kind,
      opened_by: "webui-manager",
    });
    wfReviewPeriodOverride = period;
    wfToast(`已开启 ${period} 考评周期并冻结客观证据`);
    await Promise.all([loadWorkforceReviews(wfSelectedDeid), loadWorkforceFleetCalibration()]);
  } catch (err) {
    wfToast(`开启考评周期失败: ${err.message || err}`, true);
  }
}

async function submitWorkforceSelfReview() {
  if (!wfSelectedDeid) return;
  const period = (document.getElementById("wf-rev-period")?.value || "").trim() || wfDefaultPeriod();
  const proposed_grade = document.getElementById("wf-self-grade")?.value || "B";
  const summary = (document.getElementById("wf-self-claim")?.value || "").trim();
  const refsRaw = (document.getElementById("wf-self-refs")?.value || "").trim();
  const missed_targets_rca = (document.getElementById("wf-self-rca")?.value || "").trim();
  const evidence_refs = refsRaw ? refsRaw.split(",").map((s) => s.trim()).filter(Boolean) : [];
  if (!summary) {
    wfToast("请填写核心结果声明", true);
    return;
  }
  try {
    const rec = await apiPost(`/api/v1/body/employees/${encodeURIComponent(wfSelectedDeid)}/reviews/self`, {
      period,
      submitted_by: wfSelectedDeid,
      proposed_grade,
      claims: [{ summary, evidence_refs }],
      missed_targets_rca,
      fde_support_requests: [],
    });
    const unv = rec.self_review?.unverified_claim_count ?? 0;
    wfToast(unv > 0 ? `自评已提交（含 ${unv} 条未核验声明）` : "自评已提交（全部声明已核验）");
    await Promise.all([loadWorkforceReviews(wfSelectedDeid), loadWorkforceFleetCalibration()]);
  } catch (err) {
    wfToast(`提交自评失败: ${err.message || err}`, true);
  }
}

async function submitWorkforcePeerReview() {
  if (!wfSelectedDeid) return;
  const period = (document.getElementById("wf-rev-period")?.value || "").trim() || wfDefaultPeriod();
  const reviewer_id = (document.getElementById("wf-peer-reviewer")?.value || "").trim();
  const evidence_case_ref = (document.getElementById("wf-peer-case")?.value || "").trim();
  const outcome_accuracy = Number(document.getElementById("wf-peer-acc")?.value || 4);
  const sla_reliability = Number(document.getElementById("wf-peer-sla")?.value || 4);
  const handoff_clarity = Number(document.getElementById("wf-peer-ho")?.value || 4);
  const zero_collateral_damage = Number(document.getElementById("wf-peer-safe")?.value || 5);
  const strengths = (document.getElementById("wf-peer-strengths")?.value || "").trim();
  if (!reviewer_id || !evidence_case_ref) {
    wfToast("请填写评议人 ID 和协作案例编号", true);
    return;
  }
  try {
    await apiPost(`/api/v1/body/employees/${encodeURIComponent(wfSelectedDeid)}/reviews/peer`, {
      period,
      reviewer_id,
      reviewer_role: "peer",
      evidence_case_ref,
      outcome_accuracy,
      sla_reliability,
      handoff_clarity,
      zero_collateral_damage,
      strengths,
      improvements: "",
    });
    wfToast(`已提交同行盲评 (${reviewer_id})`);
    await Promise.all([loadWorkforceReviews(wfSelectedDeid), loadWorkforceFleetCalibration()]);
  } catch (err) {
    wfToast(`提交横评失败: ${err.message || err}`, true);
  }
}

async function submitWorkforceManagerReview() {
  if (!wfSelectedDeid) return;
  const period = (document.getElementById("wf-rev-period")?.value || "").trim() || wfDefaultPeriod();
  const manager_id = (document.getElementById("wf-mgr-id")?.value || "").trim() || "human-manager";
  const final_grade = document.getElementById("wf-mgr-grade")?.value || "B";
  const scoreRaw = (document.getElementById("wf-mgr-score")?.value || "").trim();
  const manager_score_100 = scoreRaw ? Number(scoreRaw) : null;
  const rationale = (document.getElementById("wf-mgr-rationale")?.value || "").trim();
  const submit_hitl_proposal = Boolean(document.getElementById("wf-mgr-hitl")?.checked);
  try {
    const rec = await apiPost(`/api/v1/body/employees/${encodeURIComponent(wfSelectedDeid)}/reviews/manager`, {
      period,
      manager_id,
      manager_score_100,
      final_grade,
      rationale,
      finalize: true,
      submit_hitl_proposal,
    });
    wfToast(`主管评定完成：等级=${rec.manager_review?.final_grade || final_grade} · 综合分=${Number(rec.manager_review?.composite_score || 0).toFixed(1)}`);
    await Promise.all([
      loadWorkforceReviews(wfSelectedDeid),
      loadWorkforceFleetCalibration(),
      typeof loadWorkforceLiveDriftAndHitl === "function" ? loadWorkforceLiveDriftAndHitl() : Promise.resolve(),
    ]);
  } catch (err) {
    wfToast(`主管评定被拒绝: ${err.message || err}`, true);
  }
}
