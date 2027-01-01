/* ─── RFC 32 M3: 数字员工团队治理驾驶舱 (Fleet Rollup / Leaderboard / Brain A/B / Sweep) ─── */
document.addEventListener("DOMContentLoaded", () => {
  document.getElementById("btn-wf-fleet-refresh")?.addEventListener("click", loadWorkforceFleet);
  document.getElementById("btn-wf-live-refresh")?.addEventListener("click", loadWorkforceLiveDriftAndHitl);
  document.getElementById("btn-wf-sweep-dry")?.addEventListener("click", () => runWorkforceSweep(false));
  document.getElementById("btn-wf-sweep-apply")?.addEventListener("click", () => runWorkforceSweep(true));
  document.getElementById("btn-wf-fleet-md")?.addEventListener("click", previewWorkforceFleetMd);
  document.getElementById("btn-wf-fleet-html")?.addEventListener("click", openWorkforceFleetHtml);
});

function wfFleetToast(msg, isErr) {
  if (typeof showToast === "function") showToast(msg, Boolean(isErr));
}

function renderWorkforceLeaderboardSvg(rows) {
  const list = Array.isArray(rows) ? rows.slice(0, 10) : [];
  if (!list.length) {
    return `<svg viewBox="0 0 420 90" width="100%" role="img" aria-label="团队绩效排行榜空态"><rect x="0" y="0" width="420" height="90" rx="8" fill="#f8fafc" stroke="#e2e8f0"/><text x="210" y="50" font-size="12" fill="#64748b" text-anchor="middle">暂无团队员工排行数据</text></svg>`;
  }
  const rowH = 26;
  const topPad = 14;
  const botPad = 24;
  const h = topPad + list.length * rowH + botPad;
  const w = 420;
  const labelW = 132;
  const barMaxW = 205;

  const bars = list.map((r, i) => {
    const y = topPad + i * rowH;
    const score = Math.max(0, Math.min(100, Number(r.overall_score || 0)));
    const bw = Math.max(2, (score / 100) * barMaxW);
    const fill = r.veto_flagged ? "#dc2626" : (score >= 80 ? "#0f766e" : (score >= 55 ? "#d97706" : "#64748b"));
    const nameRaw = String(r.display_name || r.badge || r.deid);
    const nameShort = nameRaw.length > 12 ? `${nameRaw.slice(0, 11)}…` : nameRaw;
    const tag = r.veto_flagged ? " VETO" : "";
    return `
      <text x="8" y="${y + 15}" font-size="10.5" fill="#0f172a">#${esc(r.rank)} ${esc(nameShort)}</text>
      <rect x="${labelW}" y="${y + 5}" width="${barMaxW}" height="12" rx="4" fill="#e2e8f0"/>
      <rect x="${labelW}" y="${y + 5}" width="${bw.toFixed(1)}" height="12" rx="4" fill="${fill}"/>
      <text x="${labelW + barMaxW + 8}" y="${y + 15}" font-size="10.5" font-weight="600" fill="${fill}">${score.toFixed(1)}${esc(tag)}</text>
    `;
  }).join("");

  return `<svg viewBox="0 0 ${w} ${h}" width="100%" role="img" aria-label="安全优先绩效排行榜">
    <rect x="0" y="0" width="${w}" height="${h}" rx="8" fill="#ffffff" stroke="#e2e8f0"/>
    ${bars}
    <text x="8" y="${h - 7}" font-size="9.5" fill="#64748b">排序规则：反指标/红线安全优先（VETO 强制沉底） · 零外部依赖内联 SVG</text>
  </svg>`;
}

async function loadWorkforceFleet() {
  const kpiBar = document.getElementById("workforce-fleet-kpis");
  const svgBox = document.getElementById("workforce-leaderboard-svg");
  const listBox = document.getElementById("workforce-leaderboard-list");
  const brainBox = document.getElementById("workforce-brain-compare");
  const roleBox = document.getElementById("workforce-role-rollup");
  if (!kpiBar && !svgBox) return;

  try {
    const lcFilter = document.getElementById("workforce-lifecycle-filter")?.value || "";
    const qs = lcFilter ? `?lifecycle=${encodeURIComponent(lcFilter)}` : "";
    const data = await apiGet(`/api/v1/body/employees/fleet${qs}`);
    if (typeof loadWorkforceFleetCalibration === "function") {
      loadWorkforceFleetCalibration();
    }
    const t = data.totals || {};
    const rows = Array.isArray(data.leaderboard) ? data.leaderboard : [];
    const brains = Array.isArray(data.by_brain) ? data.by_brain : [];
    const roles = Array.isArray(data.by_role_family) ? data.by_role_family : [];

    if (kpiBar) {
      kpiBar.innerHTML = [
        { k: "纳管员工", v: t.employee_count ?? 0, sub: `active=${t.active_count ?? 0} · pip=${t.pip_restricted_count ?? 0}` },
        { k: "平均总分", v: Number(t.avg_overall_score || 0).toFixed(1), sub: `sha=${String(data.body_sha256 || "").slice(0, 8)}` },
        { k: "闭环工单", v: t.total_closed_tickets ?? 0, sub: `省Token=${t.total_est_tokens_saved ?? 0}` },
        { k: "红线 / 否决", v: `${t.total_redline_breaches ?? 0} / ${t.veto_count ?? 0}`, sub: (t.veto_count ?? 0) > 0 ? "需人工 HITL 复核" : "全员护栏正常" },
      ].map((c) => `
        <div class="card" style="padding:7px 9px;">
          <div class="muted-text" style="font-size:11px;">${esc(c.k)}</div>
          <div style="font-size:17px;font-weight:700;">${esc(c.v)}</div>
          <div class="muted-text mono" style="font-size:10px;">${esc(c.sub)}</div>
        </div>
      `).join("");
    }

    if (svgBox) svgBox.innerHTML = renderWorkforceLeaderboardSvg(rows);

    if (listBox) {
      listBox.innerHTML = rows.length
        ? rows.map((r) => `
            <div class="list-item wf-lb-row" data-deid="${esc(r.deid)}" style="cursor:pointer;padding:6px 8px;">
              <div class="item-top" style="gap:6px;flex-wrap:wrap;">
                <span><strong>#${esc(r.rank)} ${esc(r.display_name)}</strong> <span class="badge mono">${esc(r.badge)}</span></span>
                <span class="badge ${r.veto_flagged ? "badge-err" : "badge-ok"}">${Number(r.overall_score || 0).toFixed(1)}${r.veto_flagged ? " · VETO" : ""}</span>
              </div>
              <div class="muted-text mono" style="font-size:10px;margin-top:2px;">
                brain=${esc(r.brain_ref)} · role=${esc(r.role_family)} · tickets=${esc(r.closed_tickets)} · redlines=${esc(r.redline_breaches)}
              </div>
            </div>
          `).join("")
        : `<div class="empty">暂无排行员工</div>`;
      listBox.querySelectorAll(".wf-lb-row").forEach((el) => {
        el.addEventListener("click", () => {
          const deid = el.getAttribute("data-deid") || "";
          if (deid && typeof selectWorkforceEmployee === "function") selectWorkforceEmployee(deid);
        });
      });
    }

    if (brainBox) {
      brainBox.innerHTML = brains.length
        ? `<table style="width:100%;border-collapse:collapse;font-size:11px;">
            <thead><tr style="text-align:left;border-bottom:1px solid var(--border);"><th>大脑</th><th>人数</th><th>均分</th><th>工单</th><th>红线</th><th>否决</th></tr></thead>
            <tbody>${brains.map((b) => `
              <tr style="border-bottom:1px solid var(--border);">
                <td class="mono">${esc(b.brain_ref)}</td>
                <td>${esc(b.employee_count)}</td>
                <td>${Number(b.avg_overall_score || 0).toFixed(1)}</td>
                <td>${esc(b.total_closed_tickets)}</td>
                <td>${esc(b.total_redline_breaches)}</td>
                <td>${esc(b.veto_count)}</td>
              </tr>`).join("")}</tbody>
          </table>`
        : `<div class="empty">暂无跨大脑对比数据</div>`;
    }

    if (roleBox) {
      roleBox.innerHTML = roles.length
        ? `<table style="width:100%;border-collapse:collapse;font-size:11px;">
            <thead><tr style="text-align:left;border-bottom:1px solid var(--border);"><th>岗位族</th><th>人数</th><th>均分</th><th>工单</th><th>红线</th><th>省Token</th></tr></thead>
            <tbody>${roles.map((rf) => `
              <tr style="border-bottom:1px solid var(--border);">
                <td class="mono">${esc(rf.role_family)}</td>
                <td>${esc(rf.employee_count)}</td>
                <td>${Number(rf.avg_overall_score || 0).toFixed(1)}</td>
                <td>${esc(rf.total_closed_tickets)}</td>
                <td>${esc(rf.total_redline_breaches)}</td>
                <td>${esc(rf.total_est_tokens_saved)}</td>
              </tr>`).join("")}</tbody>
          </table>`
        : `<div class="empty">暂无岗位族汇总数据</div>`;
    }
  } catch (err) {
    if (svgBox) svgBox.innerHTML = `<div class="empty">加载团队汇总失败: ${esc(err.message || err)}</div>`;
  }
}

async function runWorkforceSweep(apply) {
  const box = document.getElementById("workforce-sweep-box");
  const cadence = document.getElementById("wf-report-cadence")?.value || "daily";
  try {
    const res = await apiPost("/api/v1/body/employees/fleet/sweep", {
      cadence,
      max_per_sweep: 10,
      apply: Boolean(apply),
    });
    if (box) {
      const label = res.dry_run ? "DRY-RUN 预览" : "APPLIED 已落盘";
      box.innerHTML = `<div class="list-item" style="padding:6px 8px;margin-top:6px;">
        <div class="item-top"><span class="badge ${res.dry_run ? "badge-warn" : "badge-ok"}">${esc(label)} · ${esc(res.cadence)}</span>
          <span class="mono" style="font-size:11px;">scanned=${esc(res.scanned)} due=${esc(res.due)} generated=${esc(res.generated)} fresh=${esc(res.skipped_fresh)} deferred=${esc(res.deferred_batch_cap)}</span>
        </div>
      </div>`;
    }
    wfFleetToast(apply ? `已生成 ${res.generated} 份到期快照` : `预览完成：${res.due} 份待生成`);
  } catch (err) {
    wfFleetToast(`清扫失败: ${err.message || err}`, true);
  }
}

async function previewWorkforceFleetMd() {
  const box = document.getElementById("workforce-sweep-box");
  if (!box) return;
  try {
    const rep = await apiGet("/api/v1/body/employees/fleet/export?format=markdown");
    box.innerHTML = `<pre class="md-pre" style="max-height:220px;overflow:auto;margin-top:6px;">${esc(rep.content || "")}</pre>`;
  } catch (err) {
    box.innerHTML = `<div class="empty">导出团队 Markdown 失败: ${esc(err.message || err)}</div>`;
  }
}

function openWorkforceFleetHtml() {
  window.open("/api/v1/body/employees/fleet/export?format=html", "_blank", "noopener");
}

async function loadWorkforceLiveDriftAndHitl() {
  const execBox = document.getElementById("workforce-exec-cards");
  const driftBox = document.getElementById("workforce-drift-alerts");
  const sessBox = document.getElementById("workforce-live-sessions");
  const queueBox = document.getElementById("workforce-hitl-queue-list");
  if (!execBox && !driftBox && !queueBox) return;

  try {
    const [fleet, sessionsData, approvalsData] = await Promise.all([
      apiGet("/api/v1/body/employees/fleet").catch(() => ({ totals: {}, leaderboard: [] })),
      apiGet("/api/v1/sessions/active?ttl_secs=300&limit=50").catch(() => ({ active_sessions: [] })),
      apiGet("/api/v1/body/approvals/pending").catch(() => ({ requests: [] })),
    ]);

    const t = fleet.totals || {};
    const rows = Array.isArray(fleet.leaderboard) ? fleet.leaderboard : [];
    const sessions = Array.isArray(sessionsData.active_sessions)
      ? sessionsData.active_sessions
      : (Array.isArray(sessionsData.data?.active_sessions)
        ? sessionsData.data.active_sessions
        : (Array.isArray(sessionsData.sessions) ? sessionsData.sessions : []));
    const pending = Array.isArray(approvalsData.requests)
      ? approvalsData.requests
      : (Array.isArray(approvalsData.pending)
        ? approvalsData.pending
        : (Array.isArray(approvalsData.approvals)
          ? approvalsData.approvals
          : (Array.isArray(approvalsData) ? approvalsData : [])));

    const driftRows = rows.filter((r) => r.veto_flagged || Number(r.redline_breaches || 0) > 0 || Number(r.overall_score || 0) < 55);
    const activeCount = t.active_count ?? 0;

    if (execBox) {
      execBox.innerHTML = [
        { k: "在岗活跃员工", v: activeCount, sub: `总纳管 ${t.employee_count ?? rows.length}`, cls: activeCount > 0 ? "badge-ok" : "" },
        { k: "活跃会话", v: sessions.length, sub: "TTL 300s 实时心跳", cls: sessions.length > 0 ? "badge-ok" : "" },
        { k: "偏离目标 / 红线", v: driftRows.length, sub: `VETO=${t.veto_count ?? 0} · 红线=${t.total_redline_breaches ?? 0}`, cls: driftRows.length > 0 ? "badge-err" : "badge-ok" },
        { k: "待审 HITL 提案", v: pending.length, sub: pending.length > 0 ? "需非申请人签字裁决" : "队列清空", cls: pending.length > 0 ? "badge-warn" : "badge-ok" },
      ].map((c) => `
        <div class="card" style="padding:7px 9px;">
          <div class="item-top"><span class="muted-text" style="font-size:11px;">${esc(c.k)}</span><span class="badge ${esc(c.cls)}" style="font-size:10px;">${esc(c.v)}</span></div>
          <div style="font-size:18px;font-weight:700;margin-top:2px;">${esc(c.v)}</div>
          <div class="muted-text mono" style="font-size:10px;">${esc(c.sub)}</div>
        </div>
      `).join("");
    }

    if (driftBox) {
      driftBox.innerHTML = driftRows.length
        ? driftRows.map((r) => `
            <div class="list-item wf-drift-row" data-deid="${esc(r.deid)}" style="cursor:pointer;padding:6px 8px;">
              <div class="item-top">
                <strong>${esc(r.display_name || r.deid)}</strong>
                <span class="badge ${r.veto_flagged ? "badge-err" : "badge-warn"}">${r.veto_flagged ? "反指标 VETO" : `低分 ${Number(r.overall_score || 0).toFixed(1)}`}</span>
              </div>
              <div class="muted-text mono" style="font-size:10px;">redlines=${esc(r.redline_breaches || 0)} · brain=${esc(r.brain_ref || "-")} · 点击跳 OKR 复核</div>
            </div>
          `).join("")
        : `<div class="empty">✅ 当前无员工偏离目标或触发反指标红线</div>`;
      driftBox.querySelectorAll(".wf-drift-row").forEach((el) => {
        el.addEventListener("click", async () => {
          const deid = el.getAttribute("data-deid") || "";
          if (!deid) return;
          if (typeof selectWorkforceEmployee === "function") {
            await selectWorkforceEmployee(deid);
            if (typeof switchWorkforceTab === "function") switchWorkforceTab("okr");
          }
        });
      });
    }

    if (sessBox) {
      sessBox.innerHTML = sessions.length
        ? sessions.slice(0, 12).map((s) => `
            <div class="list-item" style="padding:5px 8px;">
              <div class="item-top">
                <span class="mono" style="font-size:11px;">${esc(s.session_id || s.agent_id || "-")}</span>
                <span class="badge badge-ok">${esc(s.client || "agent")}</span>
              </div>
              <div class="muted-text mono" style="font-size:10px;">cwd=${esc(String(s.cwd || "-").slice(-40))} · calls=${esc(s.tool_call_count ?? s.calls ?? 0)}</div>
            </div>
          `).join("")
        : `<div class="empty">当前 300s 内无活跃会话</div>`;
    }

    if (queueBox) {
      queueBox.innerHTML = pending.length
        ? pending.map((p) => {
            const shaPrefix = p.payload_sha256 ? String(p.payload_sha256).slice(0, 12) : "none";
            const expText = p.expires_at ? String(p.expires_at).slice(0, 19).replace("T", " ") : "-";
            const riskLabel = "L2_SUPERVISED · 不可逆/需人工复核";
            return `
            <div class="list-item wf-hitl-card" style="padding:8px 10px;">
              <div class="item-top" style="flex-wrap:wrap;gap:6px;">
                <span style="display:flex;gap:6px;align-items:center;flex-wrap:wrap;">
                  <span class="badge badge-warn">${esc(riskLabel)}</span>
                  <strong class="mono">${esc(p.action || "-")}</strong> · target=<span class="mono">${esc(p.target || "-")}</span>
                </span>
                <div style="display:flex;gap:4px;">
                  <button class="btn btn-primary btn-xs wf-hitl-decide-btn" data-req-id="${esc(p.request_id)}" data-decision="approve">同意</button>
                  <button class="btn btn-ghost btn-xs wf-hitl-decide-btn" data-req-id="${esc(p.request_id)}" data-decision="reject">驳回</button>
                </div>
              </div>
              <div class="muted-text mono" style="font-size:10px;margin-top:4px;">
                id=${esc(p.request_id || "-")} · by=${esc(p.requested_by || "-")} · reason=${esc(p.reason || "-")}
              </div>
              <div class="muted-text mono" style="font-size:10px;margin-top:2px;">
                expires_at=${esc(expText)} · payload_sha256=${esc(shaPrefix)}
              </div>
            </div>`;
          }).join("")
        : `<div class="empty">当前无待审 HITL 提案</div>`;
      queueBox.querySelectorAll(".wf-hitl-decide-btn").forEach((btn) => {
        btn.addEventListener("click", () => {
          const reqId = btn.getAttribute("data-req-id") || "";
          const decision = btn.getAttribute("data-decision") || "reject";
          if (decision === "approve") {
            if (btn.getAttribute("data-armed") !== "1") {
              btn.setAttribute("data-armed", "1");
              const origText = btn.textContent;
              btn.textContent = "确认同意?";
              setTimeout(() => {
                if (btn.getAttribute("data-armed") === "1") {
                  btn.removeAttribute("data-armed");
                  btn.textContent = origText;
                }
              }, 5000);
              return;
            }
            btn.removeAttribute("data-armed");
          }
          decideWorkforceHitl(reqId, decision);
        });
      });
    }

    // 同步 FDE 岗位下拉选项到轮岗输入框 datalist
    const dl = document.getElementById("wf-role-options");
    if (dl) {
      const rolesResp = await apiGet("/api/v1/body/roles").catch(() => ({ roles: [] }));
      const roles = Array.isArray(rolesResp.roles) ? rolesResp.roles : [];
      dl.innerHTML = roles.map((r) => `<option value="${esc(r.role_id)}">${esc(r.display_name || r.role_id)}</option>`).join("");
    }
  } catch (err) {
    if (driftBox) driftBox.innerHTML = `<div class="empty">加载实时态失败: ${esc(err.message || err)}</div>`;
  }
}

async function decideWorkforceHitl(requestId, decision) {
  const decidedBy = (document.getElementById("wf-hitl-decider")?.value || "human-reviewer").trim() || "human-reviewer";
  const note = (document.getElementById("wf-hitl-note")?.value || "").trim();
  try {
    await apiPost("/api/v1/body/approvals/decide", {
      request_id: requestId,
      decision,
      decided_by: decidedBy,
      note: note || undefined,
    });
    wfFleetToast(`审批已裁决：${decision} (${decidedBy})`);
    await loadWorkforceLiveDriftAndHitl();
    if (typeof loadOverview === "function") await loadOverview();
  } catch (err) {
    wfFleetToast(`审批裁决失败: ${err.message || err}`, true);
  }
}

/* ─── RFC 33 M2: 可撤销自治租约与递归委托 KPI 上卷面板 ───────────────────── */
async function loadWorkforceLeases(deid) {
  const badge = document.getElementById("wf-lease-effective-badge");
  const summaryBox = document.getElementById("wf-lease-summary-box");
  const listBox = document.getElementById("wf-lease-list-box");
  if (!deid) return;
  try {
    const d = await apiGet(`/api/v1/body/employees/${encodeURIComponent(deid)}/leases`);
    if (badge) {
      const eff = String(d.effective_tier || "L0_OBSERVE");
      badge.className = `badge mono ${eff === "L1_AUTONOMIC" ? "badge-ok" : (eff === "L2_SUPERVISED" ? "badge-warn" : "")}`;
      badge.innerText = eff;
    }
    if (summaryBox) {
      summaryBox.innerHTML = `<span class="mono">配置=${esc(d.configured_tier || "-")} · 生效=${esc(d.effective_tier || "L0_OBSERVE")} · ${esc(d.reason || "")}</span>`;
    }
    if (listBox) {
      const leases = Array.isArray(d.leases) ? d.leases : [];
      listBox.innerHTML = leases.length
        ? leases.map((v) => {
          const l = v.lease || {};
          const cls = v.status === "active" ? "badge-ok" : (v.status === "pack_drift" ? "badge-err" : "badge-warn");
          return `<div class="muted-text mono" style="font-size:11px;padding:3px 0;border-bottom:1px dashed var(--border);">
            <span class="badge ${cls}">${esc(v.status)}</span>
            <strong>${esc(l.lease_id || "-")}</strong> · tier=${esc(l.tier || "-")} · eff=${esc(v.effective_tier || "-")} · rem=${esc(v.remaining_secs ?? 0)}s
            ${v.drift_reason ? ` · ${esc(v.drift_reason)}` : ""}
          </div>`;
        }).join("")
        : `<div class="empty">暂无自治租约（默认 Fail-Closed 至 L0_OBSERVE）</div>`;
    }
  } catch (err) {
    if (summaryBox) summaryBox.innerHTML = `加载自治租约失败: ${esc(err.message || err)}`;
  }
}

async function grantWorkforceLease() {
  if (!wfSelectedDeid) return;
  const tier = document.getElementById("wf-lease-tier")?.value || "L2_SUPERVISED";
  const ttlRaw = parseInt(document.getElementById("wf-lease-ttl")?.value || "86400", 10);
  const ttl_secs = Number.isFinite(ttlRaw) ? ttlRaw : 86400;
  const scope_note = (document.getElementById("wf-lease-note")?.value || "").trim() || undefined;
  try {
    const view = await apiPost(`/api/v1/body/employees/${encodeURIComponent(wfSelectedDeid)}/leases`, {
      tier,
      ttl_secs,
      scope_note,
      granted_by: "webui-operator",
    });
    wfFleetToast(`已签发自治租约 ${view.lease?.lease_id || ""} (${view.effective_tier || tier})`);
    await Promise.all([
      loadWorkforceLeases(wfSelectedDeid),
      loadWorkforceReportsAndRisks(wfSelectedDeid),
    ]);
  } catch (err) {
    wfFleetToast(`签发自治租约失败: ${err.message || err}`, true);
  }
}

async function revokeWorkforceLease() {
  if (!wfSelectedDeid) return;
  try {
    const view = await apiPost(`/api/v1/body/employees/${encodeURIComponent(wfSelectedDeid)}/leases/revoke`, {
      reason: "webui manual revoke",
      actor: "webui-operator",
    });
    wfFleetToast(`已撤销自治租约 ${view.lease?.lease_id || ""} -> ${view.effective_tier || "L0_OBSERVE"}`);
    await Promise.all([
      loadWorkforceLeases(wfSelectedDeid),
      loadWorkforceReportsAndRisks(wfSelectedDeid),
    ]);
  } catch (err) {
    wfFleetToast(`撤销自治租约失败: ${err.message || err}`, true);
  }
}

async function loadWorkforceDelegationRollup(deid) {
  const badge = document.getElementById("wf-delegation-badge");
  const summaryBox = document.getElementById("wf-delegation-summary-box");
  const listBox = document.getElementById("wf-delegation-list-box");
  if (!deid) return;
  try {
    const r = await apiGet(`/api/v1/body/employees/${encodeURIComponent(deid)}/delegation-rollup?max_depth=8`);
    if (badge) {
      badge.className = `badge mono ${(r.propagated_risks || []).length ? "badge-warn" : ""}`;
      badge.innerText = `${r.total_contracts ?? 0} 契约 · 风险=${(r.propagated_risks || []).length}`;
    }
    if (summaryBox) {
      summaryBox.innerHTML = `<span class="mono">深度=${esc(r.depth_reached ?? 0)}/${esc(r.max_depth ?? 8)} · 环检测=${esc(r.cycle_detected)} · 后代=${esc(r.total_descendants ?? 0)} · 工单=${esc(r.total_closed_tickets ?? 0)} · 红线=${esc(r.total_redline_breaches ?? 0)} · 回滚=${esc(r.total_rollback_count ?? 0)}</span>`;
    }
    if (listBox) {
      const desc = Array.isArray(r.descendants) ? r.descendants : [];
      const risks = Array.isArray(r.propagated_risks) ? r.propagated_risks : [];
      const riskHtml = risks.length
        ? `<div class="muted-text mono" style="font-size:11px;color:var(--warn-text,#b45309);margin-bottom:4px;">上卷风险：${risks.map((x) => esc(x)).join("；")}</div>`
        : "";
      listBox.innerHTML = riskHtml + (desc.length
        ? desc.map((d) => `<div class="muted-text mono" style="font-size:11px;padding:3px 0;border-bottom:1px dashed var(--border);">
            <span class="badge">${esc(d.status)}</span>
            d=${esc(d.depth)} <strong>${esc(d.child_deid || d.child_agent)}</strong> · kpi=${esc(d.kpi_score ?? "-")} · tickets=${esc(d.closed_tickets)} · redlines=${esc(d.redline_breaches)} · tier=${esc(d.effective_tier || "-")}
          </div>`).join("")
        : `<div class="empty">当前无下级委托契约</div>`);
    }
  } catch (err) {
    if (summaryBox) summaryBox.innerHTML = `加载委托上卷失败: ${esc(err.message || err)}`;
  }
}
