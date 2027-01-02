/* ─── Phase 44: Agent 本体中枢工作台 ──────────────────────────────────── */
document.addEventListener("DOMContentLoaded", () => {
  document.getElementById("btn-body-refresh")?.addEventListener("click", loadBodyWorkbench);
  document.getElementById("btn-body-heal")?.addEventListener("click", triggerBodyHeal);
  document.getElementById("btn-body-handoff")?.addEventListener("click", triggerBodyHandoff);
  document.getElementById("btn-body-resume")?.addEventListener("click", triggerBodyResume);
  document.getElementById("btn-body-perf-snap")?.addEventListener("click", () => triggerBodyPerfSnapshot(false));
  document.getElementById("btn-body-perf-base")?.addEventListener("click", () => triggerBodyPerfSnapshot(true));
  document.getElementById("btn-body-perf-report")?.addEventListener("click", () => generateSelectedBodyPerfReport());
  document.getElementById("btn-body-perf-tune")?.addEventListener("click", triggerBodyPerfTune);
  document.getElementById("btn-body-perf-metrics")?.addEventListener("click", loadBodyPrometheusMetrics);
  document.getElementById("body-perf-report-select")?.addEventListener("change", (ev) => {
    const rid = ev.target.value;
    if (rid) loadSavedBodyPerfReport(rid);
  });
  document.getElementById("btn-body-perf-copy-md")?.addEventListener("click", copyBodyPerfMarkdown);
  document.getElementById("btn-body-perf-del-report")?.addEventListener("click", deleteSelectedBodyPerfReport);
  document.getElementById("btn-body-runtime-save")?.addEventListener("click", saveBodyRuntimeMode);
  document.getElementById("btn-body-ab-compare")?.addEventListener("click", runBodyAbCompare);
  document.getElementById("btn-body-ab-refresh")?.addEventListener("click", loadBodyRuntimeAndAb);
  document.getElementById("btn-body-evo-refresh")?.addEventListener("click", loadBodyEvolution);
  document.getElementById("btn-body-evo-snapshot")?.addEventListener("click", triggerBodyEvolutionSnapshot);
  document.getElementById("btn-body-evo-collect-save")?.addEventListener("click", saveBodyEvolutionCollect);
  document.getElementById("btn-body-evo-export")?.addEventListener("click", triggerBodyEvolutionExport);
  document.getElementById("body-evo-window")?.addEventListener("change", loadBodyEvolution);
  document.getElementById("btn-body-branches-refresh")?.addEventListener("click", loadBodyBranches);
  document.getElementById("btn-body-gov-evidence-refresh")?.addEventListener("click", loadBodyGovernanceEvidence);
  document.getElementById("btn-jump-workforce")?.addEventListener("click", () => {
    if (typeof switchView === "function") switchView("workforce");
  });
  document.getElementById("btn-jump-fde")?.addEventListener("click", () => {
    if (typeof switchView === "function") switchView("fde");
  });
});

async function loadBodyWorkbench() {
  mirrorBlackScreen("agent-body body manifest && agent-body body vitals", "body_state", { action: "manifest" });
  try {
    const [manifest, vitals, envData, cpData, peersData] = await Promise.all([
      apiGet("/api/v1/body/manifest"),
      apiGet("/api/v1/body/vitals"),
      apiGet("/api/v1/body/envelope"),
      apiGet("/api/v1/body/checkpoints?limit=15"),
      apiGet("/api/v1/body/peers"),
    ]);
    const idBadge = document.getElementById("body-id-badge");
    if (idBadge) idBadge.innerText = `${manifest.body_id || "body"} (${manifest.hostname || ""})`;
    const scEl = document.getElementById("body-kpi-score");
    if (scEl) scEl.innerText = `${Number(vitals.overall_score || 0).toFixed(1)} / 100`;
    const stEl = document.getElementById("body-kpi-status");
    if (stEl) stEl.innerText = String(vitals.status || "unknown").toUpperCase();
    const cpEl = document.getElementById("body-kpi-caps");
    if (cpEl) cpEl.innerText = String(manifest.active_checkpoints ?? 0);
    const prEl = document.getElementById("body-kpi-peers");
    if (prEl) prEl.innerText = String((peersData.configured_peers || []).length);

    const orgBox = document.getElementById("body-organs-box");
    if (orgBox) {
      orgBox.innerHTML = (manifest.organs || []).map((o) => `
        <div class="list-item">
          <div class="item-top">
            <strong>${esc(o.label)}</strong>
            <span class="badge ${o.status === "ready" ? "badge-ok" : "badge-warn"}">${esc(o.status)}</span>
          </div>
          <div class="muted-text mono" style="font-size:11px;">${esc(JSON.stringify(o.metrics || {}))}</div>
        </div>
      `).join("") || `<div class="empty">无器官信息</div>`;
    }

    const vitBox = document.getElementById("body-vitals-box");
    if (vitBox) {
      vitBox.innerHTML = (vitals.dimensions || []).map((d) => `
        <div class="list-item">
          <div class="item-top">
            <strong>${esc(d.label)} (${d.weight_pct}%)</strong>
            <span class="badge ${d.score >= 85 ? "badge-ok" : (d.score >= 65 ? "badge-warn" : "badge-err")}">${Number(d.score).toFixed(1)}</span>
          </div>
          <div class="muted-text" style="font-size:12px;">${esc(d.detail)}</div>
        </div>
      `).join("") + ((vitals.recommended_l1_actions || []).length
        ? `<div class="mt-8 badge badge-warn">💡 ${esc(vitals.recommended_l1_actions.join("；"))}</div>`
        : `<div class="mt-8 badge badge-ok">✅ 五维稳态均健康，无需反射干预</div>`);
    }

    const cpsBox = document.getElementById("body-checkpoints-box");
    if (cpsBox) {
      const cps = cpData.checkpoints || [];
      cpsBox.innerHTML = cps.length ? cps.map((c) => `
        <div class="list-item">
          <div class="item-top">
            <strong>${esc(c.from_brain)} → ${esc(c.resumed_by_brain || "待接力")}</strong>
            <span class="badge ${c.status === "active" ? "badge-ok" : ""}">${esc(c.status)}</span>
          </div>
          <div>${esc(c.goal_summary)}</div>
          <div class="muted-text mono" style="font-size:11px;">${esc(c.checkpoint_id)} · ${esc(c.created_at)}</div>
        </div>
      `).join("") : `<div class="empty">暂无跨大脑接力胶囊</div>`;
    }

    const envBox = document.getElementById("body-envelope-box");
    if (envBox) {
      const mat = envData.matrix || [];
      envBox.innerHTML = mat.map((r) => `
        <div class="list-item">
          <div class="item-top"><strong>${esc(r.level)}</strong><span class="badge">${esc(r.label)}</span></div>
          <div class="muted-text" style="font-size:12px;">${esc(r.authorization)} · ${esc((r.actions || []).slice(0, 4).join(", "))}</div>
        </div>
      `).join("");
    }
    loadBodyPerfReport(true);
    loadBodyRuntimeAndAb();
    loadBodyEvolution();
    loadBodyBranches();
    loadBodyGovernanceEvidence();
    if (typeof loadConsciousnessStudio === "function") loadConsciousnessStudio();
  } catch (e) {
    const orgBox = document.getElementById("body-organs-box");
    if (orgBox) orgBox.innerHTML = `<div class="empty">加载本体中枢失败: ${esc(e.message)}</div>`;
  }
}

async function triggerBodyHeal() {
  mirrorBlackScreen("agent-body body heal", "body_state", { action: "heal" });
  try {
    const rep = await apiPost("/api/v1/body/heal", {});
    showToast(`🩺 L1 自愈完成: ${Number(rep.before_score || 0).toFixed(1)} → ${Number(rep.after_score || 0).toFixed(1)}`);
    loadBodyWorkbench();
  } catch (e) {
    showToast(`L1 自愈失败: ${e.message}`);
  }
}

async function triggerBodyHandoff() {
  const fromBrain = document.getElementById("body-cp-brain")?.value?.trim() || "web-brain";
  const goal = document.getElementById("body-cp-goal")?.value?.trim() || "";
  if (!goal) {
    showToast("请先输入核心目标摘要");
    return;
  }
  mirrorBlackScreen(`agent-body body handoff --from-brain "${fromBrain}" --goal "${goal}"`, "body_state", { action: "handoff_save", from_brain: fromBrain, goal_summary: goal });
  try {
    await apiPost("/api/v1/body/handoff", { from_brain: fromBrain, goal_summary: goal });
    document.getElementById("body-cp-goal").value = "";
    showToast("🧬 已保存跨大脑接力胶囊");
    loadBodyWorkbench();
  } catch (e) {
    showToast(`保存胶囊失败: ${e.message}`);
  }
}

async function triggerBodyResume() {
  mirrorBlackScreen("agent-body body resume --by-brain next-brain", "body_state", { action: "handoff_resume", from_brain: "next-brain" });
  try {
    const res = await apiPost("/api/v1/body/resume", { by_brain: "next-brain" });
    showToast(res.resumed ? "🔁 已完成换脑接力恢复！" : "ℹ️ 当前无活跃待接力胶囊");
    loadBodyWorkbench();
  } catch (e) {
    showToast(`接力失败: ${e.message}`);
  }
}

async function triggerBodyPerfSnapshot(setBaseline) {
  const btnId = setBaseline ? "btn-body-perf-base" : "btn-body-perf-snap";
  const btn = document.getElementById(btnId);
  const oldText = btn ? btn.innerText : "";
  const labelInput = document.getElementById("body-perf-snap-label");
  const customLabel = (labelInput?.value || "").trim() || (setBaseline ? "web-golden" : "web-snap");
  if (btn) { btn.disabled = true; btn.innerText = "⏳ 正在采样..."; }
  const cmd = setBaseline
    ? `agent-body body perf-snapshot --label "${customLabel}" --set-baseline`
    : `agent-body body perf-snapshot --label "${customLabel}"`;
  mirrorBlackScreen(cmd, "body_state", { action: "perf_snapshot", label: customLabel, set_baseline: setBaseline });
  try {
    const snap = await apiPost("/api/v1/body/perf/snapshot", { label: customLabel, set_baseline: setBaseline });
    const msg = setBaseline
      ? `⭐ 已抓取并设为黄金基准: ${snap.snapshot_id} [标签: ${snap.label}] (VmRSS=${snap.kernel_telemetry?.rss_kb ?? 0} KB, FDs=${snap.kernel_telemetry?.open_fds ?? 0})`
      : `📸 已抓取性能快照: ${snap.snapshot_id} [标签: ${snap.label}] (VmRSS=${snap.kernel_telemetry?.rss_kb ?? 0} KB, FDs=${snap.kernel_telemetry?.open_fds ?? 0})`;
    setPerfActionBanner(msg, false);
    showToast(msg, false);
    // 刷新快照下拉列表，并将新抓的快照自动设为结束快照 B（若设为基线则设为起始快照 A）
    await loadBodyPerfReport(true, setBaseline ? snap.snapshot_id : null, !setBaseline ? snap.snapshot_id : null);
  } catch (e) {
    setPerfActionBanner(`❌ 抓取快照失败: ${e.message}`, true);
    showToast(`抓取快照失败: ${e.message}`, true);
  } finally {
    if (btn) { btn.disabled = false; btn.innerText = oldText; }
  }
}

function populateBodyPerfSelectors(data, preferSnapA, preferSnapB, selectedReportId) {
  const snaps = data.snapshots_meta || [];
  const baseMeta = data.baseline_meta || null;
  const reports = data.reports_meta || [];
  const rep = data.report || {};

  const selA = document.getElementById("body-perf-snap-a");
  const selB = document.getElementById("body-perf-snap-b");
  if (selA && selB) {
    const prevA = preferSnapA || selA.value;
    const prevB = preferSnapB || selB.value;

    const fmtSnap = (m) => {
      const tag = m.is_baseline ? "⭐[黄金基线] " : "";
      const timeShort = String(m.captured_at || "").replace("T", " ").slice(0, 19);
      return `${tag}${m.snapshot_id} (${m.label || "snap"} · ${timeShort} · RSS ${m.rss_kb ?? 0}KB)`;
    };

    let htmlA = "";
    if (baseMeta) {
      htmlA += `<option value="baseline">⭐ 黄金基准 (${esc(baseMeta.snapshot_id)} · ${esc(baseMeta.label)} · RSS ${baseMeta.rss_kb}KB)</option>`;
    }
    snaps.forEach((m) => {
      htmlA += `<option value="${esc(m.snapshot_id)}">${esc(fmtSnap(m))}</option>`;
    });
    selA.innerHTML = htmlA || `<option value="baseline">⭐ 黄金基准 (Golden Baseline)</option>`;

    let htmlB = `<option value="live">⚡ 实时当前态 (Live Current — 即时采样)</option>`;
    snaps.forEach((m) => {
      htmlB += `<option value="${esc(m.snapshot_id)}">${esc(fmtSnap(m))}</option>`;
    });
    selB.innerHTML = htmlB;

    // 恢复或智能预选两个不同的快照
    if (prevA && Array.from(selA.options).some((o) => o.value === prevA)) {
      selA.value = prevA;
    } else if (snaps.length >= 2) {
      selA.value = snaps[1].snapshot_id;
    }
    if (prevB && Array.from(selB.options).some((o) => o.value === prevB)) {
      selB.value = prevB;
    } else if (snaps.length >= 1) {
      selB.value = snaps[0].snapshot_id;
    }
  }

  const repSel = document.getElementById("body-perf-report-select");
  if (repSel) {
    const activeRid = selectedReportId || rep.report_id || "";
    if (reports.length === 0) {
      repSel.innerHTML = `<option value="">-- 暂无已保存历史报告 --</option>`;
    } else {
      repSel.innerHTML = reports.map((r) => {
        const st = r.regression_detected ? "⚠️退化" : "✅稳态";
        const ts = String(r.generated_at || "").replace("T", " ").slice(0, 19);
        return `<option value="${esc(r.report_id)}">[${esc(r.report_id)}] ${esc(r.base_snapshot_id)}(${esc(r.base_label || "-")}) → ${esc(r.target_snapshot_id)}(${esc(r.target_label || "-")}) | RSS ${Number(r.rss_drift_pct || 0).toFixed(1)}% | ${st} | ${esc(ts)}</option>`;
      }).join("");
      if (activeRid && Array.from(repSel.options).some((o) => o.value === activeRid)) {
        repSel.value = activeRid;
      }
    }
  }
}

function renderBodyPerfReport(rep, snapshotsCount) {
  const box = document.getElementById("body-perf-report-box");
  if (!box) return;
  window.__currentPerfReportMarkdown = rep.markdown_summary || "";
  const tm = rep.delta_time_model || {};
  const bk = rep.base_kernel || {};
  const tk = rep.target_kernel || {};
  const waits = rep.top_wait_events || [];
  const ops = rep.top_slow_operations || [];
  const findings = rep.findings || rep.addm_findings || [];
  const fmtDelta = (d, unit = "") => `${d >= 0 ? "+" : ""}${d}${unit}`;

  box.innerHTML = `
    <div class="list-item" style="border-left:3px solid ${rep.regression_detected ? "var(--orange)" : "var(--green)"};">
      <div class="item-top">
        <div>
          <strong style="font-size:14px;">📊 性能体检报告: <code>${esc(rep.report_id || "perf")}</code></strong>
          <span class="muted-text" style="font-size:12px;margin-left:8px;">生成时间: ${esc(rep.generated_at || "-")} · 快照库: ${snapshotsCount} 份</span>
        </div>
        <span class="badge ${rep.regression_detected ? "badge-warn" : "badge-ok"}">${rep.regression_detected ? "⚠️ 检测到性能/资源水位退化" : "✅ 0 退化健康稳态"}</span>
      </div>

      <!-- 1. 起始快照 A vs 结束快照 B 核心指标对比表 -->
      <div class="mt-8" style="overflow-x:auto;">
        <table class="data-table" style="width:100%;font-size:12px;">
          <thead>
            <tr>
              <th>对比维度</th>
              <th>起始快照 A: <code>${esc(rep.base_snapshot_id || "-")}</code> (${esc(rep.base_label || "base")})</th>
              <th>结束快照 B: <code>${esc(rep.target_snapshot_id || "-")}</code> (${esc(rep.target_label || "target")})</th>
              <th>差分变化 (Δ B - A)</th>
            </tr>
          </thead>
          <tbody>
            <tr>
              <td><strong>采样时间</strong></td>
              <td class="mono">${esc(rep.base_captured_at || "-")}</td>
              <td class="mono">${esc(rep.target_captured_at || "-")}</td>
              <td class="mono">${esc(rep.mode || "-")}</td>
            </tr>
            <tr>
              <td><strong>进程驻留内存 (VmRSS)</strong></td>
              <td class="mono">${bk.rss_kb ?? "-"} KB</td>
              <td class="mono"><strong>${tk.rss_kb ?? 0} KB</strong> (${((tk.rss_kb || 0) / 1024).toFixed(1)} MB)</td>
              <td class="mono" style="color:${(rep.rss_delta_kb || 0) > 10240 ? "var(--orange)" : "var(--green)"};"><strong>${fmtDelta(rep.rss_delta_kb || 0, " KB")} (${Number(rep.rss_drift_pct || 0).toFixed(1)}%)</strong></td>
            </tr>
            <tr>
              <td><strong>历史峰值内存 (VmHWM) / 句柄数 (FDs)</strong></td>
              <td class="mono">HWM ${bk.hwm_kb ?? "-"} KB · ${bk.open_fds ?? "-"} FDs</td>
              <td class="mono">HWM ${tk.hwm_kb ?? 0} KB · <strong>${tk.open_fds ?? 0} FDs</strong></td>
              <td class="mono">FD ${fmtDelta(rep.fd_delta || 0)}</td>
            </tr>
            <tr>
              <td><strong>内核上下文切换 (主动 I/O 锁等待 / 被动 CPU 抢占)</strong></td>
              <td class="mono">主动 ${bk.voluntary_ctxt_switches ?? "-"} / 被动 ${bk.nonvoluntary_ctxt_switches ?? "-"}</td>
              <td class="mono">主动 ${tk.voluntary_ctxt_switches ?? 0} / 被动 ${tk.nonvoluntary_ctxt_switches ?? 0}</td>
              <td class="mono">主动 ${fmtDelta(rep.voluntary_cs_delta || 0)} / 被动 ${fmtDelta(rep.nonvoluntary_cs_delta || 0)}</td>
            </tr>
            <tr>
              <td><strong>SQLite WAL 日志尺寸 / 磁盘写流量</strong></td>
              <td class="mono">WAL ${Math.round((bk.sqlite_wal_bytes || 0) / 1024)} KB</td>
              <td class="mono">WAL ${Math.round((tk.sqlite_wal_bytes || 0) / 1024)} KB</td>
              <td class="mono">写字节 ${fmtDelta(rep.io_write_bytes_delta || 0, " B")}</td>
            </tr>
          </tbody>
        </table>
      </div>

      <!-- 2. Body Time 五维分解条 -->
      <div class="mt-8" style="padding:8px 10px;background:var(--panel);border-radius:6px;border:1px solid var(--border);">
        <div class="item-top" style="font-size:12px;">
          <strong>⏱️ Body Time 时间模型分解 (总活跃耗时: <code>${tm.total_body_time_us ?? 0} μs</code>)</strong>
          <span class="mono">CPU <strong>${Number(tm.cpu_pct || 0).toFixed(1)}%</strong> (${tm.cpu_time_us ?? 0}μs) | Lock <strong>${Number(tm.lock_pct || 0).toFixed(1)}%</strong> (${tm.lock_wait_us ?? 0}μs) | IO <strong>${Number(tm.io_pct || 0).toFixed(1)}%</strong> (${tm.io_wait_us ?? 0}μs) | Net <strong>${Number(tm.net_pct || 0).toFixed(1)}%</strong> (${tm.net_wait_us ?? 0}μs) | IPC <strong>${Number(tm.ipc_pct || 0).toFixed(1)}%</strong></span>
        </div>
      </div>
    </div>

    <!-- 3. Top 等待事件与瓶颈自诊处方双栏 -->
    <div class="panel-grid-2 mt-8">
      <div class="card" style="padding:10px;">
        <div class="item-top"><strong>⏳ Top 等待与执行事件 (Wait Events · 8 档对数分位桶)</strong></div>
        <div class="mt-8">
          ${waits.slice(0, 6).map((w) => `
            <div class="list-item">
              <div class="item-top"><strong class="mono">${esc(w.event_name)}</strong><span class="badge">${Number(w.pct_of_body_time || 0).toFixed(1)}% · P95=${w.est_p95_us ?? 0}μs</span></div>
              <div class="muted-text" style="font-size:11px;">${esc(w.description)} · calls=<strong>${w.calls ?? 0}</strong> · total=<strong>${w.total_us ?? 0}μs</strong> · avg=${w.avg_us ?? 0}μs · max=${w.max_us ?? 0}μs</div>
            </div>
          `).join("")}
        </div>
      </div>
      <div class="card" style="padding:10px;">
        <div class="item-top"><strong>🩺 瓶颈自诊与调优处方 &amp; Top 操作耗时</strong></div>
        <div class="mt-8">
          ${findings.map((f) => `
            <div class="list-item">
              <div class="item-top"><strong>[${esc(f.rule_id)}] ${esc(f.summary)}</strong><span class="badge ${f.severity === "CRITICAL" ? "badge-err" : (f.severity === "WARN" ? "badge-warn" : "badge-ok")}">${esc(f.severity)}</span></div>
              <div class="muted-text" style="font-size:12px;">证据: ${esc(f.evidence)}</div>
              <div style="font-size:12px;margin-top:3px;color:var(--green);">👉 <strong>处方: ${esc(f.recommendation)}</strong></div>
            </div>
          `).join("")}
          ${ops.length ? `<div class="mt-8 muted-text" style="font-size:11px;font-weight:600;">Top 操作耗时 (24h audit_events):</div>` + ops.slice(0, 4).map((op) => `
            <div class="list-item" style="padding:5px 8px;">
              <div class="item-top"><span class="mono" style="font-size:11px;">${esc(op.operation)} (${esc(op.category)})</span><span class="mono" style="font-size:11px;">calls=${op.calls} · P95=${op.p95_us}μs · total=${op.total_us}μs</span></div>
            </div>
          `).join("") : ""}
        </div>
      </div>
    </div>

    <!-- 4. 完整性能体检与差分报告全文展示区 -->
    <div class="card mt-8" style="padding:10px;">
      <div class="item-top">
        <strong>📄 完整性能体检与差分报告全文 (Markdown 原文 · 可直接复制归档)</strong>
        <span class="badge mono">${esc(rep.report_id || "")}</span>
      </div>
      <pre id="body-perf-md-pre" class="md-pre mt-8" style="max-height:320px;overflow-y:auto;padding:10px;background:var(--panel-2);border:1px solid var(--border);border-radius:6px;">${esc(rep.markdown_summary || "")}</pre>
    </div>
  `;
}

async function loadBodyPerfReport(viewOnly, preferSnapA, preferSnapB) {
  const box = document.getElementById("body-perf-report-box");
  try {
    const url = viewOnly ? "/api/v1/body/perf/report?view_only=true" : "/api/v1/body/perf/report?vs_baseline=true";
    const data = await apiGet(url);
    populateBodyPerfSelectors(data, preferSnapA, preferSnapB, data.report?.report_id);
    renderBodyPerfReport(data.report || {}, (data.snapshots_meta || []).length);
  } catch (e) {
    setPerfActionBanner(`❌ 加载性能体检报告失败: ${e.message}`, true);
    if (box) box.innerHTML = `<div class="empty">加载性能体检报告失败: ${esc(e.message)}</div>`;
  }
}

async function generateSelectedBodyPerfReport() {
  const btn = document.getElementById("btn-body-perf-report");
  const oldText = btn ? btn.innerText : "";
  const snapA = document.getElementById("body-perf-snap-a")?.value || "baseline";
  const snapB = document.getElementById("body-perf-snap-b")?.value || "live";
  if (btn) { btn.disabled = true; btn.innerText = "⏳ 正在差分分析..."; }
  mirrorBlackScreen(
    `agent-body body perf-report --snap-a "${snapA}" --snap-b "${snapB}"`,
    "body_state",
    { action: "perf_report", snap_a: snapA, snap_b: snapB, vs_baseline: snapA === "baseline" }
  );
  try {
    const data = await apiPost("/api/v1/body/perf/report", {
      snap_a: snapA,
      snap_b: snapB,
      vs_baseline: snapA === "baseline",
    });
    const rep = data.report || {};
    populateBodyPerfSelectors(data, snapA, snapB, rep.report_id);
    renderBodyPerfReport(rep, (data.snapshots_meta || []).length);
    const msg = `📈 已生成并保存性能体检报告 ${rep.report_id} [起点 ${rep.base_snapshot_id} (${rep.base_label}) → 终点 ${rep.target_snapshot_id} (${rep.target_label})]`;
    setPerfActionBanner(msg, false);
    showToast(msg, false);
  } catch (e) {
    setPerfActionBanner(`❌ 生成性能体检报告失败: ${e.message}`, true);
    showToast(`生成性能体检报告失败: ${e.message}`, true);
  } finally {
    if (btn) { btn.disabled = false; btn.innerText = oldText; }
  }
}

async function loadSavedBodyPerfReport(reportId) {
  mirrorBlackScreen(
    `agent-body body perf-report --report-id "${reportId}"`,
    "body_state",
    { action: "perf_report", report_id: reportId }
  );
  try {
    const data = await apiGet(`/api/v1/body/perf/report?report_id=${encodeURIComponent(reportId)}`);
    const rep = data.report || {};
    populateBodyPerfSelectors(data, rep.base_snapshot_id, rep.target_snapshot_id, rep.report_id);
    renderBodyPerfReport(rep, (data.snapshots_meta || []).length);
    const msg = `📜 已切换展示历史性能体检报告 ${rep.report_id} (${rep.base_snapshot_id} → ${rep.target_snapshot_id})`;
    setPerfActionBanner(msg, false);
    showToast(msg, false);
  } catch (e) {
    setPerfActionBanner(`❌ 加载历史报告失败: ${e.message}`, true);
    showToast(`加载历史报告失败: ${e.message}`, true);
  }
}

async function deleteSelectedBodyPerfReport() {
  const repSel = document.getElementById("body-perf-report-select");
  const reportId = repSel?.value || "";
  if (!reportId) {
    showToast("请先选择要删除的历史性能体检报告", true);
    return;
  }
  mirrorBlackScreen(
    `agent-body body perf-delete --kind report --id "${reportId}"`,
    "body_state",
    { action: "perf_delete", target_kind: "report", target_id: reportId }
  );
  try {
    const res = await apiPost("/api/v1/body/perf/delete", {
      kind: "report",
      id: reportId,
    });
    const deletedOk = res.result?.deleted;
    const msg = deletedOk
      ? `🗑️ 已删除性能体检历史报告 ${reportId}`
      : `⚠️ 未找到或已删除性能体检报告 ${reportId}`;
    setPerfActionBanner(msg, !deletedOk);
    showToast(msg, !deletedOk);
    await loadBodyPerfReport(true);
  } catch (e) {
    setPerfActionBanner(`❌ 删除性能体检报告失败: ${e.message}`, true);
    showToast(`删除性能体检报告失败: ${e.message}`, true);
  }
}

async function copyBodyPerfMarkdown() {
  const md = window.__currentPerfReportMarkdown || document.getElementById("body-perf-md-pre")?.innerText || "";
  if (!md) {
    showToast("当前暂无可复制的性能体检报告内容", true);
    return;
  }
  try {
    const ok = await copyTextToClipboard(md);
    if (!ok) {
      showToast("复制失败，请手动选中内容复制", true);
      return;
    }
    setPerfActionBanner(`📋 已复制完整性能体检 Markdown 报告 (${md.length} 字符) 到剪贴板`, false);
    showToast(`📋 已复制性能体检 Markdown 报告 (${md.length} 字符)`, false);
  } catch (e) {
    showToast(`复制失败: ${e.message}`, true);
  }
}

async function loadBodyPrometheusMetrics() {
  const box = document.getElementById("body-perf-metrics-box");
  if (!box) return;
  if (box.style.display === "block" && box.dataset.loaded === "1") {
    box.style.display = "none";
    return;
  }
  box.style.display = "block";
  box.innerHTML = `<div class="muted-text">⏳ 正在拉取 /metrics (OpenMetrics 0.0.4)...</div>`;
  try {
    const resp = await fetch("/metrics", { headers: buildAuthHeaders() });
    const text = await resp.text();
    const traceId = resp.headers.get("X-Trace-Id") || "-";
    const traceparent = resp.headers.get("traceparent") || "-";
    box.dataset.loaded = "1";
    box.innerHTML = `<div class="item-top" style="flex-wrap:wrap;gap:6px;">
        <strong>📊 Prometheus OpenMetrics 0.0.4 实时暴露</strong>
        <span class="badge mono" style="font-size:11px;">X-Trace-Id: ${esc(traceId)}</span>
      </div>
      <div class="muted-text mono mt-4" style="font-size:11px;">traceparent: ${esc(traceparent)}</div>
      <pre class="md-pre mt-8" style="max-height:240px;overflow:auto;padding:8px;font-size:11px;background:var(--panel);border:1px solid var(--border);border-radius:6px;">${esc(text)}</pre>`;
  } catch (e) {
    box.innerHTML = `<div class="empty">拉取 /metrics 失败: ${esc(e.message)}</div>`;
  }
}

async function triggerBodyPerfTune() {
  const btn = document.getElementById("btn-body-perf-tune");
  const oldText = btn ? btn.innerText : "";
  if (btn) { btn.disabled = true; btn.innerText = "⏳ 调优中..."; }
  mirrorBlackScreen("agent-body body perf-tune", "body_state", { action: "perf_tune" });
  try {
    const rep = await apiPost("/api/v1/body/perf/tune", {});
    const msg = `⚡ L1 性能自调优完成 (${rep.elapsed_us ?? 0} μs): VmRSS ${rep.before_rss_kb ?? 0} → ${rep.after_rss_kb ?? 0} KB (释放 ${rep.rss_freed_kb ?? 0} KB) · 检查资产 ${rep.reconciled_assets_checked ?? 0}`;
    setPerfActionBanner(msg, false);
    showToast(msg, false);
    await loadBodyPerfReport(true);
  } catch (e) {
    setPerfActionBanner(`❌ L1 性能自调优失败: ${e.message}`, true);
    showToast(`L1 性能自调优失败: ${e.message}`, true);
  } finally {
    if (btn) { btn.disabled = false; btn.innerText = oldText; }
  }
}

/* ─── 产品自进化可观测性 · 终局罗盘 v2 体检台 ───────────────────────── */
function evoStatusBadgeHtml(status) {
  const s = String(status || "").toLowerCase();
  if (s === "pass" || s === "healthy" || s === "ok") return `<span class="badge badge-ok">${esc(s.toUpperCase())}</span>`;
  if (s === "partial" || s === "evolving") return `<span class="badge badge-warn">${esc(s.toUpperCase())}</span>`;
  if (s === "miss" || s === "degraded" || s === "needs_attention" || s === "tripped") return `<span class="badge badge-err">${esc(s.toUpperCase())}</span>`;
  return `<span class="badge">NO_DATA</span>`;
}

function evoPillarMeta(pillar) {
  const p = String(pillar || "");
  if (p === "quadrant_b" || p === "B") return { tag: "B", color: "var(--blue)", bg: "var(--blue-soft)", border: "var(--blue-border)" };
  if (p === "quadrant_c" || p === "C") return { tag: "C", color: "var(--green)", bg: "var(--green-soft)", border: "var(--green-border)" };
  if (p === "quadrant_a" || p === "A") return { tag: "A", color: "var(--orange)", bg: "var(--orange-soft)", border: "var(--orange-border)" };
  if (p === "base_floor" || p === "FLOOR") return { tag: "FLOOR", color: "var(--muted)", bg: "var(--panel-2)", border: "var(--border-hi)" };
  return { tag: "-", color: "var(--muted)", bg: "var(--panel-2)", border: "var(--border)" };
}

function evoPillarBadgeHtml(pillar) {
  const m = evoPillarMeta(pillar);
  return `<span class="badge mono" style="color:${m.color};background:${m.bg};border-color:${m.border};font-size:10px;padding:1px 6px;">${esc(m.tag)}</span>`;
}

function evoActionBadgeHtml(action) {
  const a = String(action || "").toUpperCase();
  if (a === "FIX_DEBT") return `<span class="badge badge-err mono" style="font-size:10px;">FIX_DEBT</span>`;
  if (a === "ACTIVATE") return `<span class="badge badge-warn mono" style="font-size:10px;">ACTIVATE</span>`;
  if (a === "INVEST") return `<span class="badge mono" style="color:var(--blue);background:var(--blue-soft);border-color:var(--blue-border);font-size:10px;">INVEST</span>`;
  if (a === "SUNSET") return `<span class="badge mono" style="color:var(--purple);background:var(--purple-soft);border-color:var(--border-hi);font-size:10px;">SUNSET</span>`;
  if (a === "KEEP") return `<span class="badge badge-ok mono" style="font-size:10px;">KEEP</span>`;
  return `<span class="badge mono" style="font-size:10px;">${esc(a || "-")}</span>`;
}

function evoCategoryLabel(cat) {
  switch (String(cat || "")) {
    case "unmet_claim": return "未达预期";
    case "optimization": return "可优化";
    case "missing_capability": return "疑似能力缺失";
    case "dark_feature": return "低频/休眠能力";
    default: return String(cat || "未知");
  }
}

function evoCompactPillarSummary(pillarMap) {
  if (!pillarMap || typeof pillarMap !== "object") return "-";
  const keys = ["quadrant_b", "quadrant_c", "quadrant_a", "base_floor"];
  if (!keys.some((k) => pillarMap[k] !== undefined && pillarMap[k] !== null)) return "-";
  return keys.map((k) => (pillarMap[k] !== undefined && pillarMap[k] !== null ? Number(pillarMap[k]).toFixed(0) : "-")).join("/");
}

function renderBodyEvolutionReport(rep) {
  const sumBox = document.getElementById("body-evo-summary-box");
  const claimsBox = document.getElementById("body-evo-claims-box");
  const sigBox = document.getElementById("body-evo-signals-box");
  const histBox = document.getElementById("body-evo-history-box");

  const counts = rep.claim_counts || {};
  const scoringModel = String(rep.scoring_model || "v1_claims");
  const score = Number(rep.overall_readiness_score || 0);
  const verdict = String(rep.overall_verdict || "-");
  const verdictLow = verdict.toLowerCase();
  const guardrails = Array.isArray(rep.guardrails) ? rep.guardrails : [];
  const grTripped = Number(rep.guardrails_tripped ?? guardrails.filter((g) => g && g.tripped).length);
  const verdictCls = (verdictLow === "degraded" || verdictLow === "needs_attention" || grTripped > 0)
    ? "badge-err"
    : (verdictLow.includes("ready") || verdictLow.includes("pass") || verdictLow === "healthy" || score >= 80
      ? "badge-ok"
      : (score >= 55 ? "badge-warn" : "badge-err"));
  const grBadgeHtml = grTripped > 0
    ? `<span class="badge badge-err">⚠️ ${grTripped} 项护栏触发 · 结论已降级</span>`
    : `<span class="badge badge-ok">护栏正常</span>`;
  const trend = rep.trend || null;
  const trendHtml = trend
    ? `<span class="badge ${Number(trend.readiness_score_delta || 0) >= 0 ? "badge-ok" : "badge-warn"}">Δ ${Number(trend.readiness_score_delta || 0) >= 0 ? "+" : ""}${Number(trend.readiness_score_delta || 0).toFixed(1)} (vs ${esc(String(trend.previous_snapshot_at || "").slice(0, 19))})</span>`
    : `<span class="muted-text" style="font-size:12px;">暂无历史快照基线</span>`;
  const modelChangedHtml = (trend && trend.model_changed)
    ? `<div class="mt-8" style="padding:6px 10px;background:var(--orange-soft);border:1px solid var(--orange-border);border-radius:6px;font-size:12px;color:var(--orange);">⚠️ ${esc(trend.comparison_note || "评分模型已变更，分数不可直接按同口径作回归判定")}</div>`
    : "";

  const pillars = Array.isArray(rep.pillar_scores) ? rep.pillar_scores : [];
  const pillarsHtml = pillars.length ? `
    <div class="mt-8" style="display:grid;grid-template-columns:repeat(auto-fit,minmax(210px,1fr));gap:8px;">
      ${pillars.map((p) => {
        const meta = evoPillarMeta(p.pillar_id);
        const pScore = Math.max(0, Math.min(100, Number(p.score || 0)));
        const wt = Math.round(Number(p.weight || 0) * 100);
        return `<div style="padding:8px 10px;background:var(--panel-2);border:1px solid var(--border);border-radius:8px;">
          <div class="item-top" style="gap:6px;align-items:center;">
            <span style="font-size:12px;font-weight:600;">${evoPillarBadgeHtml(p.pillar_id)} ${esc(p.title || p.pillar_id)}</span>
            <span class="muted-text mono" style="font-size:10px;">${wt}%</span>
          </div>
          <div style="display:flex;align-items:center;gap:8px;margin-top:6px;">
            <div style="flex:1;height:6px;background:var(--panel);border:1px solid var(--border);border-radius:999px;overflow:hidden;">
              <div style="height:100%;width:${pScore.toFixed(1)}%;background:${meta.color};border-radius:999px;"></div>
            </div>
            <span class="mono" style="font-size:12px;font-weight:600;min-width:36px;text-align:right;">${pScore.toFixed(1)}</span>
          </div>
          <div class="muted-text" style="font-size:10px;margin-top:4px;">${esc(p.summary || "")}</div>
        </div>`;
      }).join("")}
    </div>` : "";

  const guardrailsHtml = guardrails.length ? `
    <div class="mt-8" style="display:flex;gap:8px;flex-wrap:wrap;align-items:center;padding:6px 10px;background:var(--panel-2);border:1px solid var(--border);border-radius:8px;">
      <strong style="font-size:11px;">🛡️ Layer 0 反指标护栏:</strong>
      ${guardrails.map((g) => {
        const cls = g.tripped ? "badge-err" : (String(g.status || "").toLowerCase() === "ok" ? "badge-ok" : "");
        const shortId = String(g.id || "").split("_")[0] || g.id;
        return `<span class="badge ${cls}" title="${esc(`${g.title || ""} | ${g.value_summary || ""} | 阈值 ${g.threshold || ""} | ${g.detail || ""}`)}" style="font-size:11px;">${esc(shortId)} · ${esc(g.tripped ? "TRIPPED" : String(g.status || "observing").toUpperCase())} (${esc(g.value_summary || "-")})</span>`;
      }).join("")}
    </div>` : "";

  if (sumBox) {
    sumBox.innerHTML = `
      <div class="summary-kpi-row">
        <div class="summary-kpi"><span class="sk-label">综合就绪分</span><span class="sk-val">${score.toFixed(1)} / 100 <span class="badge mono" style="font-size:10px;margin-left:4px;">${esc(scoringModel)}</span></span></div>
        <div class="summary-kpi"><span class="sk-label">总评状态</span><span class="sk-val" style="display:flex;gap:6px;flex-wrap:wrap;align-items:center;"><span class="badge ${verdictCls}">${esc(verdict)}</span>${grBadgeHtml}</span></div>
        <div class="summary-kpi"><span class="sk-label">断言分布</span><span class="sk-val" style="font-size:13px;">PASS ${counts.pass ?? 0} · PARTIAL ${counts.partial ?? 0} · MISS ${counts.miss ?? 0} · NO_DATA ${counts.insufficient_data ?? 0}</span></div>
        <div class="summary-kpi"><span class="sk-label">趋势差分</span><span class="sk-val" style="font-size:12px;">${trendHtml}</span></div>
      </div>${modelChangedHtml}${pillarsHtml}${guardrailsHtml}`;
  }

  if (claimsBox) {
    const claims = Array.isArray(rep.claims) ? rep.claims : [];
    claimsBox.innerHTML = claims.length ? `
      <div style="overflow-x:auto;">
        <table class="data-table" style="width:100%;font-size:12px;">
          <thead>
            <tr>
              <th>象限 / 断言承诺 (Promise)</th>
              <th>目标阈值 (Target)</th>
              <th>实测摘要 (Observed)</th>
              <th style="text-align:right;">样本</th>
              <th>结论</th>
              <th>差距与行动建议</th>
            </tr>
          </thead>
          <tbody>
            ${claims.map((c) => `
              <tr>
                <td><div style="display:flex;gap:5px;align-items:center;flex-wrap:wrap;">${c.pillar ? evoPillarBadgeHtml(c.pillar) : ""}<strong class="mono" style="font-size:11px;">${esc(c.id)}</strong></div><div>${esc(c.name || "")}</div><div class="muted-text" style="font-size:11px;">${esc(c.advertised_claim || "")}</div></td>
                <td class="mono" style="font-size:11px;">${esc(c.target_threshold || "-")}</td>
                <td>${esc(c.observed_summary || "-")}</td>
                <td style="text-align:right;" class="mono">${c.sample_size ?? 0}</td>
                <td>${evoStatusBadgeHtml(c.status)}<div class="muted-text mono" style="font-size:10px;margin-top:2px;">${Number(c.score_pct || 0).toFixed(1)}</div></td>
                <td><div>${esc(c.gap_summary || "-")}</div><div class="muted-text" style="font-size:11px;">${esc(c.recommended_action || "")}</div></td>
              </tr>
            `).join("")}
          </tbody>
        </table>
      </div>` : `<div class="empty">暂无断言数据</div>`;
  }

  if (sigBox) {
    const decisionQueue = Array.isArray(rep.decision_queue) ? rep.decision_queue : [];
    const signals = Array.isArray(rep.signals) ? rep.signals : [];
    const clusters = Array.isArray(rep.missing_capability_clusters) ? rep.missing_capability_clusters : [];
    const adoptionItems = Array.isArray(rep.adoption?.items) ? rep.adoption.items : [];

    let dqHtml = "";
    if (decisionQueue.length) {
      const dqCounts = { FIX_DEBT: 0, ACTIVATE: 0, INVEST: 0, SUNSET: 0 };
      decisionQueue.forEach((d) => { if (dqCounts[d.action] !== undefined) dqCounts[d.action] += 1; });
      const shownDq = decisionQueue.slice(0, 16);
      dqHtml = `<div class="mt-4">
        <div style="display:flex;gap:8px;flex-wrap:wrap;align-items:center;">
          <strong style="font-size:12px;">🧭 4 类战略演进决策队列 (${decisionQueue.length})</strong>
          ${evoActionBadgeHtml("FIX_DEBT")} <span class="mono" style="font-size:11px;">${dqCounts.FIX_DEBT}</span>
          ${evoActionBadgeHtml("ACTIVATE")} <span class="mono" style="font-size:11px;">${dqCounts.ACTIVATE}</span>
          ${evoActionBadgeHtml("INVEST")} <span class="mono" style="font-size:11px;">${dqCounts.INVEST}</span>
          ${evoActionBadgeHtml("SUNSET")} <span class="mono" style="font-size:11px;">${dqCounts.SUNSET}</span>
        </div>
        <div class="mt-4">${shownDq.map((d) => {
          const pCls = d.priority === "P0" ? "badge-err" : (d.priority === "P1" ? "badge-warn" : "");
          return `<div class="list-item">
            <div class="item-top" style="flex-wrap:wrap;gap:6px;">
              <div style="display:flex;gap:5px;flex-wrap:wrap;align-items:center;">${evoActionBadgeHtml(d.action)}<span class="badge ${pCls}">${esc(d.priority || "-")}</span>${evoPillarBadgeHtml(d.pillar)}<strong>${esc(d.title || "")}</strong></div>
              <span class="muted-text mono" style="font-size:11px;">${esc(d.target_id || "")}</span>
            </div>
            <div class="muted-text" style="font-size:12px;">${esc(d.rationale || "")}</div>
            <div style="font-size:11px;margin-top:2px;">建议: ${esc(d.suggested_action || "")}</div>
          </div>`;
        }).join("")}</div>
        ${decisionQueue.length > shownDq.length ? `<div class="muted-text" style="font-size:11px;margin-top:4px;">其余 ${decisionQueue.length - shownDq.length} 项决策已折叠（完整清单见 CLI/JSON 输出）。</div>` : ""}
      </div>`;
    }

    const sigHtml = signals.length ? signals.map((s) => {
      const pCls = s.priority === "P0" ? "badge-err" : (s.priority === "P1" ? "badge-warn" : "");
      return `<div class="list-item">
        <div class="item-top" style="flex-wrap:wrap;gap:6px;">
          <div><span class="badge ${pCls}" style="margin-right:6px;">${esc(s.priority)}</span><span class="badge" style="margin-right:6px;">${esc(evoCategoryLabel(s.category))}</span><strong>${esc(s.title)}</strong></div>
          <span class="muted-text mono" style="font-size:11px;">${esc(s.signal_id)}</span>
        </div>
        <div class="muted-text" style="font-size:12px;">${esc(s.evidence || "")}</div>
        <div style="font-size:11px;margin-top:2px;">建议: ${esc(s.suggested_fix || "")}</div>
      </div>`;
    }).join("") : `<div class="badge badge-ok">✅ 当前窗口暂无开放进化信号</div>`;

    const clHtml = clusters.length ? `
      <div class="mt-8">
        <strong style="font-size:12px;">🧩 高频缺失能力聚类 (${clusters.length})</strong>
        <table class="data-table mt-4" style="width:100%;font-size:12px;">
          <thead><tr><th>动作</th><th>签名</th><th style="text-align:right;">次数</th><th>样本摘要</th><th>建议能力</th></tr></thead>
          <tbody>${clusters.map((cl) => `
            <tr>
              <td class="mono">${esc(cl.action)}</td>
              <td class="mono">${esc(cl.signature)}</td>
              <td style="text-align:right;" class="mono">${cl.count ?? 0}</td>
              <td class="muted-text">${esc(cl.sample_snippet || "")}</td>
              <td>${esc(cl.suggested_capability || "")}</td>
            </tr>`).join("")}
          </tbody>
        </table>
      </div>` : "";

    let adoptHtml = "";
    if (adoptionItems.length) {
      const actionable = adoptionItems.filter((it) => String(it.recommended_action || "").toUpperCase() !== "KEEP");
      const keepCnt = adoptionItems.length - actionable.length;
      const actCnt = actionable.filter((it) => String(it.recommended_action || "").toUpperCase() === "ACTIVATE").length;
      const sunCnt = actionable.filter((it) => String(it.recommended_action || "").toUpperCase() === "SUNSET").length;
      const shown = actionable.slice(0, 24);
      adoptHtml = `<div class="mt-8">
        <div style="display:flex;gap:8px;flex-wrap:wrap;align-items:center;">
          <strong style="font-size:12px;">📦 特性采纳矩阵 (${adoptionItems.length})</strong>
          <span class="badge badge-ok">KEEP ${keepCnt}</span>
          <span class="badge badge-warn">ACTIVATE ${actCnt}</span>
          <span class="badge" style="color:var(--purple);background:var(--purple-soft);">SUNSET ${sunCnt}</span>
        </div>
        ${shown.length ? `<div class="mt-4" style="display:flex;gap:6px;flex-wrap:wrap;">
          ${shown.map((it) => `<span style="display:inline-flex;gap:4px;align-items:center;padding:3px 7px;background:var(--panel-2);border:1px solid var(--border);border-radius:6px;font-size:11px;">${evoPillarBadgeHtml(it.strategic_quadrant)}<span class="mono">${esc(it.kind)}:${esc(it.name)}</span>${evoActionBadgeHtml(it.recommended_action)}</span>`).join("")}
          ${actionable.length > shown.length ? `<span class="muted-text" style="font-size:11px;align-self:center;">+${actionable.length - shown.length} 更多</span>` : ""}
        </div>` : `<div class="muted-text" style="font-size:11px;margin-top:4px;">全部已采纳能力均处于 KEEP 状态。</div>`}
      </div>`;
    }

    sigBox.innerHTML = `${dqHtml}<div class="mt-8"><strong style="font-size:12px;">🚦 优先级进化信号队列 (${signals.length})</strong><div class="mt-4">${sigHtml}</div>${clHtml}${adoptHtml}</div>`;
  }

  if (histBox) {
    const snaps = Array.isArray(rep.recent_snapshots) ? rep.recent_snapshots : [];
    histBox.innerHTML = snaps.length ? `
      <div style="padding:8px 10px;background:var(--panel-2);border:1px solid var(--border);border-radius:8px;overflow-x:auto;">
        <strong style="font-size:12px;">📈 纵向进化快照历史 (${snaps.length})</strong>
        <table class="data-table mt-4" style="width:100%;font-size:11px;">
          <thead>
            <tr>
              <th>快照 ID</th>
              <th>时间</th>
              <th>评分模型</th>
              <th style="text-align:right;">得分</th>
              <th>结论</th>
              <th style="text-align:right;">护栏触发</th>
              <th>象限 (B/C/A/F)</th>
              <th style="text-align:right;">MISS / 信号</th>
            </tr>
          </thead>
          <tbody>
            ${snaps.map((sn) => {
              const gt = Number(sn.guardrails_tripped ?? 0);
              return `<tr>
                <td class="mono">${esc(String(sn.snapshot_id || "").slice(0, 18))}</td>
                <td class="mono muted-text">${esc(String(sn.captured_at || "").replace("T", " ").slice(0, 19))}</td>
                <td><span class="badge mono" style="font-size:10px;">${esc(sn.scoring_model || "v1_claims")}</span></td>
                <td style="text-align:right;" class="mono"><strong>${Number(sn.overall_readiness_score || 0).toFixed(1)}</strong></td>
                <td>${evoStatusBadgeHtml(sn.overall_verdict || "-")}</td>
                <td style="text-align:right;" class="mono">${gt > 0 ? `<span class="badge badge-err">${gt}</span>` : "0"}</td>
                <td class="mono muted-text">${esc(evoCompactPillarSummary(sn.pillar_scores))}</td>
                <td style="text-align:right;" class="mono">${sn.miss_count ?? 0} / ${sn.open_signals ?? 0}</td>
              </tr>`;
            }).join("")}
          </tbody>
        </table>
      </div>` : `<div class="muted-text" style="font-size:12px;">尚无已落盘的进化快照，点击「📸 落盘进化快照」建立纵向演进基线。</div>`;
  }
}

async function loadBodyEvolution() {
  const win = document.getElementById("body-evo-window")?.value || "7d";
  mirrorBlackScreen(
    `agent-body body evolution --window ${win} --history 10`,
    "body_state",
    { action: "evolution_obs", window: win, limit: 10 }
  );
  try {
    const rep = await apiGet(`/api/v1/body/evolution?window=${encodeURIComponent(win)}&history=10`);
    renderBodyEvolutionReport(rep);
  } catch (e) {
    const sumBox = document.getElementById("body-evo-summary-box");
    if (sumBox) sumBox.innerHTML = `<div class="empty">加载产品自进化体检失败: ${esc(e.message)}</div>`;
  }
  loadBodyEvolutionCollect();
}

function renderBodyEvolutionCollect(st) {
  const modeSel = document.getElementById("body-evo-collect-mode");
  if (modeSel && st && st.mode) modeSel.value = st.mode;
  const badge = document.getElementById("body-evo-collect-badge");
  if (badge) {
    badge.innerText = st && st.zero_token_guarantee && st.local_only
      ? "+0 Token · 100% 本地"
      : "采集状态未知";
  }
  const meta = document.getElementById("body-evo-collect-meta");
  if (meta && st) {
    meta.innerText = `档位=${st.mode || "-"} · 快照=${st.snapshot_count ?? 0} · 摩擦样本=${st.harvest_case_count ?? 0}条/${st.harvest_bytes ?? 0}B · Shadow=${st.shadow_ab_samples_30d ?? 0} · 零Token=${st.zero_token_guarantee ? "是" : "否"}`;
  }
}

async function loadBodyEvolutionCollect() {
  try {
    const st = await apiGet("/api/v1/body/evolution/collect");
    renderBodyEvolutionCollect(st);
  } catch (e) {
    const meta = document.getElementById("body-evo-collect-meta");
    if (meta) meta.innerText = `加载采集状态失败: ${e.message}`;
  }
}

async function saveBodyEvolutionCollect() {
  const btn = document.getElementById("btn-body-evo-collect-save");
  const mode = document.getElementById("body-evo-collect-mode")?.value || "standard";
  const oldText = btn ? btn.innerText : "";
  if (btn) { btn.disabled = true; btn.innerText = "⏳ 应用中..."; }
  mirrorBlackScreen(
    `agent-body body evolution-collect --mode ${mode}`,
    "body_state",
    { action: "evolution_collect_update", mode }
  );
  try {
    const st = await apiPost("/api/v1/body/evolution/collect", { mode });
    renderBodyEvolutionCollect(st);
    showToast(`💾 已切换演进采集档位: ${st.mode || mode} (+0 Token)`, false);
  } catch (e) {
    showToast(`切换采集档位失败: ${e.message}`, true);
  } finally {
    if (btn) { btn.disabled = false; btn.innerText = oldText; }
  }
}

async function triggerBodyEvolutionExport() {
  const btn = document.getElementById("btn-body-evo-export");
  const box = document.getElementById("body-evo-export-box");
  const win = document.getElementById("body-evo-window")?.value || "14d";
  const oldText = btn ? btn.innerText : "";
  if (btn) { btn.disabled = true; btn.innerText = "⏳ 导出中..."; }
  mirrorBlackScreen(
    `agent-body body evolution-export --window ${win}`,
    "body_state",
    { action: "evolution_export", window: win }
  );
  try {
    const res = await apiPost("/api/v1/body/evolution/export", { window: win });
    const pa = res.privacy_audit || {};
    const auditOk = pa.raw_secrets_verified_zero && pa.raw_home_verified_zero;
    const auditText = auditOk ? "✅ 隐私复检通过（0 明文密钥 / 0 原始 HOME）" : "⚠️ 请检查隐私复检结果";
    if (box) {
      box.style.display = "block";
      box.innerHTML = `
        <div style="padding:10px;border:1px solid var(--border);border-radius:8px;font-size:12px;">
          <div style="display:flex;justify-content:space-between;gap:8px;flex-wrap:wrap;align-items:center;">
            <strong>📦 已导出脱敏改进包</strong>
            <span class="badge">${esc(auditText)}</span>
          </div>
          <div class="muted-text mt-8">目录: <code>${esc(res.output_dir || "-")}</code></div>
          <div class="muted-text">digest: <code>${esc(res.digest_path || "-")}</code></div>
          <div class="muted-text">jsonl: <code>${esc(res.harvest_jsonl_path || "-")}</code></div>
          <div class="muted-text">manifest: <code>${esc(res.manifest_path || "-")}</code></div>
          <div class="muted-text">复现命令: <code>${esc(res.replay_bench_command || "-")}</code></div>
          <details class="mt-8">
            <summary style="cursor:pointer;">查看 digest 预览（前 4KB）</summary>
            <pre style="white-space:pre-wrap;max-height:260px;overflow:auto;margin-top:6px;padding:8px;border-radius:6px;background:var(--panel-2, rgba(0,0,0,0.04));">${esc(res.digest_preview || "(空)")}</pre>
          </details>
        </div>
      `;
    }
    showToast("📦 已导出脱敏改进包（+0 Token · 100% 本地）", false);
  } catch (e) {
    if (box) {
      box.style.display = "block";
      box.innerHTML = `<div class="empty">导出脱敏改进包失败: ${esc(e.message)}</div>`;
    }
    showToast(`导出脱敏改进包失败: ${e.message}`, true);
  } finally {
    if (btn) { btn.disabled = false; btn.innerText = oldText; }
  }
}

async function triggerBodyEvolutionSnapshot() {
  const btn = document.getElementById("btn-body-evo-snapshot");
  const oldText = btn ? btn.innerText : "";
  const win = document.getElementById("body-evo-window")?.value || "7d";
  if (btn) { btn.disabled = true; btn.innerText = "⏳ 落盘中..."; }
  mirrorBlackScreen(
    `agent-body body evolution --window ${win} --history 10 --snapshot`,
    "body_state",
    { action: "evolution_snapshot", window: win, limit: 10 }
  );
  try {
    const res = await apiPost("/api/v1/body/evolution/snapshot", { window: win, history: 10 });
    const sid = res.snapshot_id || "-";
    showToast(`📸 已落盘进化快照: ${sid}`, false);
    if (res.report) renderBodyEvolutionReport(res.report);
  } catch (e) {
    showToast(`落盘进化快照失败: ${e.message}`, true);
  } finally {
    if (btn) { btn.disabled = false; btn.innerText = oldText; }
  }
}

/* ─── Phase 58/63: 三态运行模式、MCP 档位与 Shadow A/B H1~H5 面板 ───── */
async function loadBodyRuntimeAndAb() {
  const statusBox = document.getElementById("body-runtime-status-box");
  const reportBox = document.getElementById("body-ab-report-box");
  const win = document.getElementById("body-ab-window")?.value || "7d";
  try {
    const [rt, rep] = await Promise.all([
      apiGet("/api/v1/body/runtime-mode"),
      apiGet(`/api/v1/body/ab-report?window=${encodeURIComponent(win)}`),
    ]);
    const modeSel = document.getElementById("body-runtime-mode-select");
    const profSel = document.getElementById("body-mcp-profile-select");
    const primSel = document.getElementById("body-shadow-primary-select");
    if (modeSel && rt.effective_mode) modeSel.value = rt.effective_mode;
    if (profSel && rt.effective_mcp_profile) profSel.value = rt.effective_mcp_profile;
    if (primSel && rt.shadow_primary) primSel.value = rt.shadow_primary;

    if (statusBox) {
      statusBox.innerHTML = `<div class="summary-kpi-row">
        <div class="summary-kpi"><span class="sk-label">生效运行模式</span><span class="sk-val c-cyan">${esc(rt.effective_mode || "-")}</span></div>
        <div class="summary-kpi"><span class="sk-label">MCP 暴露档位</span><span class="sk-val c-green">${esc(rt.effective_mcp_profile || "-")} (${rt.exposed_mcp_tools ?? "-"} / 43 工具)</span></div>
        <div class="summary-kpi"><span class="sk-label">主响应侧</span><span class="sk-val">${esc(rt.shadow_primary || "live")}</span></div>
        <div class="summary-kpi"><span class="sk-label">H1/H2 自动自愈</span><span class="sk-val">${rt.auto_heal_on_hindering === true ? "开启" : "关闭"}</span></div>
      </div>`;
    }

    if (reportBox) {
      const verdictBadge = rep.verdict === "NET_POSITIVE" ? "badge-ok" : (rep.verdict === "HURTING_INVESTIGATE" ? "badge-err" : "badge-warn");
      const recs = (rep.recommendations || []).map((r) => `<li>${esc(r)}</li>`).join("");
      const worst = (rep.worst_regressions || []).slice(0, 5).map((w) => {
        const flags = (w.hindering_flags || []).map((f) => `<span class="badge badge-warn" style="margin-right:4px;">${esc(f)}</span>`).join("");
        return `<div class="list-item"><div class="item-top"><strong class="mono">${esc(w.query)}</strong><span class="badge">${esc(w.verdict)} (auto_healed=${w.auto_healed_count ?? 0})</span></div><div>${flags}<span class="muted-text">${esc(w.reason || "")}</span></div></div>`;
      }).join("");
      reportBox.innerHTML = `<div class="item-box">
        <div class="item-top"><strong>📊 Shadow A/B 实证总评 (${esc(rep.window || win)})</strong><span class="badge ${verdictBadge}">${esc(rep.verdict || "-")}</span></div>
        <div class="summary-kpi-row mt-8">
          <div class="summary-kpi"><span class="sk-label">双轨对照样本</span><span class="sk-val">${rep.shadow_comparisons ?? 0}</span></div>
          <div class="summary-kpi"><span class="sk-label">本体胜率</span><span class="sk-val c-green">${Number(rep.win_rate_pct || 0).toFixed(1)}%</span></div>
          <div class="summary-kpi"><span class="sk-label">负面回退+陈旧率</span><span class="sk-val c-orange">${Number(rep.regression_rate_pct || 0).toFixed(1)}%</span></div>
          <div class="summary-kpi"><span class="sk-label">平均相对召回</span><span class="sk-val">${Number(rep.avg_recall_vs_live_pct || 0).toFixed(1)}%</span></div>
        </div>
        <div class="muted-text mt-8">${esc(rep.verdict_summary || "")}</div>
        ${rep.simpson_reversal_detected ? `<div class="mt-8" style="padding:8px 10px;border-radius:6px;border:1px solid #f59e0b;background:rgba(245,158,11,0.12);"><strong>⚠️ 检测到 Simpson 混杂反转 (${(rep.simpson_alerts || []).length} 处)</strong>${(rep.simpson_alerts || []).map((a) => `<div style="font-size:12px;margin-top:4px;"><span class="badge ${a.severity === "high" ? "badge-err" : "badge-warn"}" style="margin-right:6px;">${esc(a.severity)}</span>${esc(a.message || "")}</div>`).join("")}</div>` : ""}
        ${(rep.by_stratum || []).length ? `<div class="mt-8"><strong>分层协变量切片 (by_stratum)</strong><table class="data-table mt-4" style="font-size:12px;"><thead><tr><th>维度</th><th>切片</th><th>样本</th><th>胜</th><th>平</th><th>退</th><th>陈旧</th><th>胜率</th><th>回退率</th></tr></thead><tbody>${rep.by_stratum.map((s) => `<tr><td>${esc(s.dimension)}</td><td class="mono">${esc(s.stratum)}</td><td>${s.comparisons ?? 0}</td><td>${s.body_wins ?? 0}</td><td>${s.ties ?? 0}</td><td>${s.regressions ?? 0}</td><td>${s.stale_hits ?? 0}</td><td>${Number(s.win_rate_pct || 0).toFixed(1)}%</td><td>${Number(s.regression_rate_pct || 0).toFixed(1)}%</td></tr>`).join("")}</tbody></table></div>` : ""}
        ${recs ? `<ul class="mt-8" style="margin-left:18px;font-size:12px;">${recs}</ul>` : ""}
        ${worst ? `<div class="mt-8"><strong>最近负向/自愈明细 (H1~H5)</strong>${worst}</div>` : ""}
      </div>`;
    }
  } catch (e) {
    if (statusBox) statusBox.innerHTML = `<div class="empty">读取运行模式失败: ${esc(e.message)}</div>`;
  }
}

async function saveBodyRuntimeMode() {
  const mode = document.getElementById("body-runtime-mode-select")?.value || "body_only";
  const mcp_profile = document.getElementById("body-mcp-profile-select")?.value || "full";
  const shadow_primary = document.getElementById("body-shadow-primary-select")?.value || "live";
  mirrorBlackScreen(
    `agent-body body runtime-mode --mode ${mode} --mcp-profile ${mcp_profile} --shadow-primary ${shadow_primary}`,
    "body_state",
    { action: "runtime_mode", mode, mcp_profile, shadow_primary }
  );
  try {
    await apiPost("/api/v1/body/runtime-mode", { mode, mcp_profile, shadow_primary });
    showToast(`⚖️ 已保存运行模式: ${mode} (mcp_profile=${mcp_profile})`);
    await loadBodyRuntimeAndAb();
  } catch (e) {
    showToast(`切换运行模式失败: ${e.message}`, true);
  }
}

function renderSupersetAbComparisonHtml(cmp) {
  const flags = (cmp.hindering_flags || []).length
    ? cmp.hindering_flags.map((f) => `<span class="badge badge-warn" style="margin-right:4px;">${esc(f)}</span>`).join("")
    : '<span class="badge badge-ok">无 H1~H5 帮倒忙</span>';
  const supersetOk = cmp.superset_satisfied === true || (cmp.body_missed_count ?? 0) === 0;
  const supersetBadge = supersetOk
    ? '<span class="badge badge-ok">✅ 超集达标 (无缺失)</span>'
    : `<span class="badge badge-err">❌ 存在缺失 (${cmp.body_missed_count})</span>`;
  const engineName = esc(cmp.baseline_engine || "ripgrep/grep");
  const liveHits = Array.isArray(cmp.live_hits) ? cmp.live_hits : [];
  const bodyHits = Array.isArray(cmp.body_hits) ? cmp.body_hits : [];
  const commonPaths = Array.isArray(cmp.common_paths) ? cmp.common_paths : [];
  const missedHits = Array.isArray(cmp.missed_by_body) ? cmp.missed_by_body : [];
  const extraHits = Array.isArray(cmp.extra_by_body) ? cmp.extra_by_body : [];

  const renderLiveRows = liveHits.length
    ? liveHits.map((h) => {
        const ln = h.line_number ? `L${h.line_number}: ` : "";
        return `<tr><td class="mono" style="font-size:11px;word-break:break-all;">${esc(h.path)}</td><td style="font-size:11px;">${esc(ln + (h.snippet || h.match_kind || ""))}</td></tr>`;
      }).join("")
    : '<tr><td colspan="2" class="muted-text">原生搜索无命中</td></tr>';

  const renderBodyRows = bodyHits.length
    ? bodyHits.map((b) => {
        const ch = (b.matched_channels || []).map((c) => `<span class="badge" style="font-size:10px;margin-right:3px;">${esc(c)}</span>`).join("");
        const tierBadge = b.match_tier === "deterministic"
          ? '<span class="badge badge-ok" style="font-size:10px;">精确超集</span>'
          : '<span class="badge" style="font-size:10px;">扩展</span>';
        const snip = b.matched_snippet ? `${b.matched_line ? `L${b.matched_line}: ` : ""}${b.matched_snippet}` : "";
        return `<tr><td class="mono" style="font-size:11px;word-break:break-all;">${esc(b.path)}<div style="margin-top:3px;">${tierBadge} ${ch}</div></td><td style="font-size:11px;"><div>score=${b.score ?? "-"}</div><div class="muted-text">${esc(snip)}</div></td></tr>`;
      }).join("")
    : '<tr><td colspan="2" class="muted-text">Agent Body 无命中</td></tr>';

  const missedHtml = missedHits.length
    ? missedHits.map((m) => `<div class="mono" style="font-size:11px;color:var(--err);">❌ ${esc(m.path)} (${esc(m.snippet || "")})</div>`).join("")
    : '<div class="muted-text" style="font-size:11px;">0 缺失（原生命中全部覆盖）</div>';
  const commonHtml = commonPaths.length
    ? commonPaths.slice(0, 10).map((p) => `<div class="mono" style="font-size:11px;">✅ ${esc(p)}</div>`).join("")
    : '<div class="muted-text" style="font-size:11px;">无交集</div>';
  const extraHtml = extraHits.length
    ? extraHits.slice(0, 12).map((e) => `<div class="mono" style="font-size:11px;">➕ ${esc(e.path)} <span class="badge" style="font-size:10px;">${esc((e.matched_channels || []).join("+"))}</span></div>`).join("")
    : '<div class="muted-text" style="font-size:11px;">0 额外扩展（严格精准无多余）</div>';

  return `<div class="item-box">
    <div class="item-top">
      <strong>⚔️ 超集 A/B 对照实测: <span class="mono">${esc(cmp.query)}</span></strong>
      <div>${supersetBadge} <span class="badge">${esc(cmp.verdict)} (healed=${cmp.auto_healed_count ?? 0})</span></div>
    </div>
    <div class="summary-kpi-row mt-8">
      <div class="summary-kpi"><span class="sk-label">不用 Body (${engineName})</span><span class="sk-val">${cmp.live_hit_count} 命中 · ${(cmp.live_elapsed_us / 1000).toFixed(1)}ms · ${cmp.live_tokens}tok</span></div>
      <div class="summary-kpi"><span class="sk-label">使用 Body (Omni-RRF)</span><span class="sk-val c-cyan">${cmp.body_hit_count} 命中 · ${(cmp.body_elapsed_us / 1000).toFixed(1)}ms · ${cmp.body_tokens}tok</span></div>
      <div class="summary-kpi"><span class="sk-label">相对原生召回</span><span class="sk-val ${supersetOk ? "c-green" : "c-orange"}">${cmp.recall_vs_live_pct}%</span></div>
      <div class="summary-kpi"><span class="sk-label">缺失 / 扩展</span><span class="sk-val">${missedHits.length} 漏 / ${extraHits.length} 扩</span></div>
    </div>
    <div class="mt-8">${flags} · <span class="muted-text">${esc(cmp.reason || "")}</span></div>
    <div class="grid-2 mt-8">
      <div>
        <div style="font-size:12px;font-weight:600;margin-bottom:4px;">🗂️ 不用 agent-body (${engineName} 原生模糊全文)</div>
        <table class="data-table"><thead><tr><th>路径</th><th>命中行与片段</th></tr></thead><tbody>${renderLiveRows}</tbody></table>
      </div>
      <div>
        <div style="font-size:12px;font-weight:600;margin-bottom:4px;">🧠 使用 agent-body (DB Fuzzy + BM25 + 向量/图谱 RRF)</div>
        <table class="data-table"><thead><tr><th>路径与通道</th><th>RRF 评分与摘要</th></tr></thead><tbody>${renderBodyRows}</tbody></table>
      </div>
    </div>
    <div class="grid-3 mt-8" style="display:grid;grid-template-columns:repeat(3,minmax(0,1fr));gap:8px;">
      <div class="card" style="padding:8px;"><strong>✅ 共同命中 (${commonPaths.length})</strong><div class="mt-4">${commonHtml}</div></div>
      <div class="card" style="padding:8px;"><strong>❌ Body 缺失 (${missedHits.length})</strong><div class="mt-4">${missedHtml}</div></div>
      <div class="card" style="padding:8px;"><strong>➕ Body 独有扩展 (${extraHits.length})</strong><div class="mt-4">${extraHtml}</div></div>
    </div>
  </div>`;
}

async function runBodyAbCompare() {
  const query = document.getElementById("body-ab-query")?.value?.trim() || "";
  const scope_path = document.getElementById("body-ab-scope")?.value?.trim() || "";
  const hybrid = document.getElementById("body-ab-hybrid")?.checked !== false;
  const use_fuzzy_index = document.getElementById("body-ab-fuzzy-idx")?.checked !== false;
  const cmpBox = document.getElementById("body-ab-compare-box");
  if (!query) {
    showToast("请输入对照检索词 query", true);
    return;
  }
  const payload = { query, limit: 15, hybrid, fuzzy: true, use_fuzzy_index };
  if (scope_path) payload.scope_path = scope_path;
  const cliCmd = `agent-body body ab-compare "${query}" --limit 15${scope_path ? ` --scope "${scope_path}"` : ""}${!hybrid ? " --no-hybrid" : ""}${!use_fuzzy_index ? " --no-fuzzy-index" : ""}`;
  mirrorBlackScreen(cliCmd, "body_state", { action: "ab_compare", ...payload });
  try {
    const cmp = await apiPost("/api/v1/body/ab-compare", payload);
    if (cmpBox) {
      cmpBox.innerHTML = renderSupersetAbComparisonHtml(cmp);
    }
    await loadBodyRuntimeAndAb();
  } catch (e) {
    if (cmpBox) cmpBox.innerHTML = `<div class="empty">对照失败: ${esc(e.message)}</div>`;
    showToast(`A/B 对照失败: ${e.message}`, true);
  }
}

/* ─── CoW 本地状态分支快照 (StateBranch · 只读) ───────────────────── */
async function loadBodyBranches() {
  const box = document.getElementById("body-branches-box");
  const badge = document.getElementById("body-branches-badge");
  if (!box) return;
  try {
    const res = await apiGet("/api/v1/body/branches");
    const branches = Array.isArray(res?.branches) ? res.branches : [];
    const total = Number(res?.total ?? branches.length);
    const active = Number(res?.active ?? branches.filter((b) => !b.expired && b.branch_db_exists).length);
    if (badge) badge.textContent = `${active}/${total} 活跃`;
    if (!res?.supported) {
      box.innerHTML = '<div class="empty">当前存储后端非文件型 SQLite，未启用本地 CoW 分支快照</div>';
      return;
    }
    if (!branches.length) {
      box.innerHTML = '<div class="empty">暂无本地状态分支快照（触发反熵增修复前将自动生成 24h TTL 快照）</div>';
      return;
    }
    box.innerHTML = branches.map((b) => {
      const meta = b.metadata || {};
      const branchId = String(meta.branch_id || "");
      const label = String(meta.label || "unnamed");
      const status = b.expired ? "expired" : (b.branch_db_exists ? "active" : "missing");
      const statusCls = status === "active" ? "badge-ok" : (status === "expired" ? "badge-warn" : "badge-err");
      const sizeKb = (Number(b.branch_db_bytes || 0) / 1024).toFixed(1);
      const shaPrefix = String(meta.sha256 || "").slice(0, 12);
      const restoreCmd = `agent-body body branches --restore ${branchId} --confirm`;
      return `
        <div class="list-item">
          <div class="item-top" style="flex-wrap:wrap;gap:6px;">
            <div>
              <strong class="mono">${esc(branchId)}</strong>
              <span class="muted-text" style="font-size:12px;margin-left:6px;">${esc(label)}</span>
            </div>
            <div style="display:flex;gap:6px;align-items:center;">
              <span class="badge ${statusCls}">${esc(status)}</span>
              <span class="mono muted-text" style="font-size:11px;">${esc(sizeKb)} KB</span>
              <span class="mono muted-text" style="font-size:11px;">sha256=${esc(shaPrefix)}…</span>
            </div>
          </div>
          <div class="muted-text mono" style="font-size:11px;margin-top:4px;">回滚命令: ${esc(restoreCmd)}</div>
        </div>
      `;
    }).join("");
  } catch (e) {
    if (badge) badge.textContent = "不可用";
    box.innerHTML = `<div class="empty">加载状态分支失败: ${esc(e?.message || String(e))}</div>`;
  }
}

/* ─── Wave 3–5 治理与证据面板 (只读聚合) ──────────────────────────── */
async function loadBodyGovernanceEvidence() {
  const safeGet = async (url) => {
    try { return await apiGet(url); } catch (_) { return null; }
  };
  const [scorecard, receipts, idem, sagas, cw, deleg] = await Promise.all([
    safeGet("/api/v1/body/feature-scorecard?window=7d"),
    safeGet("/api/v1/body/receipts?limit=10"),
    safeGet("/api/v1/body/idempotency?limit=10"),
    safeGet("/api/v1/body/sagas"),
    safeGet("/api/v1/body/change-window"),
    safeGet("/api/v1/body/delegations"),
  ]);

  const setText = (id, text) => { const el = document.getElementById(id); if (el) el.textContent = text; };
  const setHtml = (id, html) => { const el = document.getElementById(id); if (el) el.innerHTML = html; };

  const cards = Array.isArray(scorecard?.feature_scorecards) ? scorecard.feature_scorecards : [];
  const totalFeatures = Number(scorecard?.total_features ?? cards.length);
  const verdictCounts = scorecard?.verdict_counts || {};
  const activeFeatures = Number(
    scorecard?.active_features ?? cards.filter((c) => (c.verdict || "") !== "uninstrumented").length
  );
  const activationRate = totalFeatures > 0
    ? Number(scorecard?.activation_rate ?? (activeFeatures / totalFeatures))
    : 0;
  setText("body-scorecard-badge", `${cards.length} 项`);
  setText("body-scorecard-rate", `激活率 ${(activationRate * 100).toFixed(1)}% (${activeFeatures}/${totalFeatures})`);
  setText(
    "body-scorecard-summary",
    `proven ${verdictCounts.proven ?? 0} · neutral ${verdictCounts.neutral ?? 0} · insufficient_data ${verdictCounts.insufficient_data ?? 0} · uninstrumented ${verdictCounts.uninstrumented ?? 0} · vaporware ${verdictCounts.vaporware ?? 0} · harmful ${verdictCounts.harmful ?? 0}`
  );
  renderBodyScorecardInteractive(cards);

  const rcList = Array.isArray(receipts?.receipts) ? receipts.receipts : [];
  setText("body-receipts-badge", `${receipts?.count ?? rcList.length}`);
  setHtml("body-receipts-box", rcList.length
    ? rcList.slice(0, 5).map((r) => `
      <div class="list-item"><div class="item-top"><strong class="mono">${esc(r.receipt_id || r.id || "")}</strong><span class="badge">${esc(r.status || r.outcome || "ok")}</span></div></div>
    `).join("")
    : '<div class="empty">暂无工作收据</div>');

  const idList = Array.isArray(idem?.records) ? idem.records : [];
  setText("body-idempotency-badge", `${idem?.count ?? idList.length}`);
  setHtml("body-idempotency-box", idList.length
    ? idList.slice(0, 5).map((r) => `
      <div class="list-item"><div class="item-top"><strong class="mono">${esc(r.idempotency_key || r.key || r.tool || "")}</strong><span class="badge">${esc(r.status || "recorded")}</span></div></div>
    `).join("")
    : '<div class="empty">暂无幂等去重记录</div>');

  const sgList = Array.isArray(sagas?.sagas) ? sagas.sagas : [];
  setText("body-sagas-badge", `${sagas?.count ?? sgList.length}`);
  setHtml("body-sagas-box", sgList.length
    ? sgList.slice(0, 5).map((s) => `
      <div class="list-item"><div class="item-top"><strong class="mono">${esc(s.saga_id || s.id || "")}</strong><span class="badge">${esc(s.state || s.status || "active")}</span></div></div>
    `).join("")
    : '<div class="empty">暂无 Saga 事务</div>');

  const frozen = Boolean(cw?.decision?.frozen || cw?.decision?.is_frozen);
  const cwWins = Array.isArray(cw?.configured_windows) ? cw.configured_windows : [];
  setText("body-change-window-badge", frozen ? "冻结中" : "可变更");
  setHtml("body-change-window-box", `
    <div class="list-item">
      <div class="item-top"><strong>${frozen ? "当前处于变更冻结窗口" : "当前允许变更"}</strong><span class="badge ${frozen ? "badge-warn" : "badge-ok"}">${cwWins.length} 条规则</span></div>
      <div class="muted-text" style="font-size:12px;">${cwWins.length ? esc(cwWins.join(", ")) : "未配置 [runtime].change_freeze_windows"}</div>
    </div>
  `);

  const dgList = Array.isArray(deleg?.delegations) ? deleg.delegations : [];
  setText("body-delegations-badge", `${deleg?.count ?? dgList.length}`);
  setHtml("body-delegations-box", dgList.length
    ? dgList.slice(0, 5).map((d) => `
      <div class="list-item"><div class="item-top"><strong class="mono">${esc(d.delegation_id || d.id || "")}</strong><span class="badge">${esc(d.status || "active")}</span></div></div>
    `).join("")
    : '<div class="empty">暂无委托契约</div>');
  setText("body-gov-evidence-badge", `记分卡 ${cards.length} · 收据 ${rcList.length} · 幂等 ${idList.length}`);
}

let _bodyScorecardCache = [];
let _bodyScorecardFilter = "all";

function _scorecardActionBadgeClass(action) {
  if (action === "keep") return "badge-ok";
  if (action === "tune" || action === "wire") return "badge-warn";
  if (action === "demote_or_retire") return "badge-err";
  return "";
}

function _scorecardVerdictBadgeClass(verdict) {
  if (verdict === "proven") return "badge-ok";
  if (verdict === "harmful" || verdict === "vaporware") return "badge-err";
  if (verdict === "insufficient_data" || verdict === "neutral") return "badge-warn";
  return "";
}

function renderBodyScorecardInteractive(cards) {
  if (Array.isArray(cards)) {
    _bodyScorecardCache = cards;
  }
  const list = _bodyScorecardCache;
  const filtersEl = document.getElementById("body-scorecard-filters");
  const box = document.getElementById("body-scorecard-box");
  if (!box) return;

  const isActionNeeded = (c) => {
    const act = String(c.recommended_action || "");
    return Boolean(act && act !== "keep");
  };

  const countBy = (key) => {
    if (key === "all") return list.length;
    if (key === "action_needed") return list.filter(isActionNeeded).length;
    return list.filter((c) => String(c.verdict || "") === key).length;
  };

  const filterDefs = [
    ["all", "全部"],
    ["proven", "proven"],
    ["neutral", "neutral"],
    ["insufficient_data", "insufficient_data"],
    ["uninstrumented", "uninstrumented"],
    ["vaporware", "vaporware"],
    ["harmful", "harmful"],
    ["action_needed", "待动作"],
  ];

  if (filtersEl) {
    filtersEl.innerHTML = filterDefs.map(([key, label]) => {
      const active = _bodyScorecardFilter === key;
      const cls = active ? "btn btn-xs" : "btn btn-ghost btn-xs";
      return `<button type="button" class="${cls}" data-sc-filter="${esc(key)}">${esc(label)} (${countBy(key)})</button>`;
    }).join("");
    filtersEl.querySelectorAll("button[data-sc-filter]").forEach((btn) => {
      btn.addEventListener("click", () => {
        _bodyScorecardFilter = btn.getAttribute("data-sc-filter") || "all";
        renderBodyScorecardInteractive();
      });
    });
  }

  const filtered = list.filter((c) => {
    if (_bodyScorecardFilter === "all") return true;
    if (_bodyScorecardFilter === "action_needed") return isActionNeeded(c);
    return String(c.verdict || "") === _bodyScorecardFilter;
  });

  if (!filtered.length) {
    box.innerHTML = '<div class="empty">当前筛选下无记分卡条目</div>';
    return;
  }

  box.innerHTML = filtered.map((c) => {
    const fid = String(c.feature_id || c.id || "");
    const verdict = String(c.verdict || c.status || "uninstrumented");
    const action = String(c.recommended_action || "wire");
    const sample = Number(c.sample_size ?? 0);
    const minSample = Number(c.min_sample_size ?? 0);
    const events = Number(c.telemetry_events ?? 0);
    return `
      <div class="list-item" data-feature-id="${esc(fid)}" style="padding:6px 8px;">
        <div class="item-top" style="gap:6px;flex-wrap:wrap;">
          <div>
            <strong class="mono">${esc(fid)}</strong>
            <span class="muted-text mono" style="font-size:11px;margin-left:6px;">ev=${events} · n=${sample}/${minSample}</span>
          </div>
          <div style="display:flex;gap:4px;align-items:center;flex-wrap:wrap;">
            <span class="badge ${_scorecardVerdictBadgeClass(verdict)}">${esc(verdict)}</span>
            <span class="badge ${_scorecardActionBadgeClass(action)}" title="recommended_action">${esc(action)}</span>
          </div>
        </div>
      </div>
    `;
  }).join("");
}

