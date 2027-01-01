/* ─── 3. 多 Agent 协作锁与死锁雷达 ──────────────────────────────── */
async function loadLocks() {
  try {
    const [locks, waits, deadlocks, history] = await Promise.all([
      apiGet("/api/v1/locks"),
      apiGet("/api/v1/locks/wait-queue"),
      apiGet("/api/v1/locks/deadlocks"),
      apiGet("/api/v1/locks/history"),
    ]);

    const activeEl = document.getElementById("locks-active-list");
    if (locks.length === 0) {
      activeEl.innerHTML = '<div class="empty">当前无活跃协作锁</div>';
    } else {
      activeEl.innerHTML = locks.map((l) => {
        const pct = Math.max(5, Math.min(100, Math.round((l.remaining_ttl_secs / 300) * 100)));
        return `<div class="item-box">
          <div class="item-top">
            <strong class="mono">${esc(l.resource_type)}:${esc(l.resource_id)}</strong>
            <div>
              <span class="badge">${esc(l.scope)}</span>
              <button class="btn btn-danger btn-xs lock-release-btn" data-lock-type="${esc(l.resource_type)}" data-lock-id="${esc(l.resource_id)}" data-holder="${esc(l.holder_agent)}">释放</button>
            </div>
          </div>
          <div class="muted-text">持有者: ${esc(l.holder_agent)} · 剩余 TTL: ${l.remaining_ttl_secs}s</div>
          <div class="ttl-bar"><div class="ttl-fill" style="width:${pct}%"></div></div>
        </div>`;
      }).join("");
      activeEl.querySelectorAll(".lock-release-btn").forEach((btn) => {
        btn.addEventListener("click", () => releaseLock(btn.dataset.lockType, btn.dataset.lockId, btn.dataset.holder));
      });
    }

    const dlBadge = document.getElementById("deadlock-badge");
    if (deadlocks.has_deadlock) {
      dlBadge.className = "badge badge-err";
      dlBadge.innerText = `发现 ${deadlocks.cycles?.length || 1} 条死锁环路!`;
    } else {
      dlBadge.className = "badge badge-ok";
      dlBadge.innerText = "WFG 无环路";
    }

    const wdEl = document.getElementById("locks-wait-deadlock");
    let wdHtml = "";
    if (deadlocks.has_deadlock && deadlocks.cycles?.length) {
      wdHtml += deadlocks.cycles.map((c) => `<div class="item-box" style="border-color:var(--red);">
        <strong style="color:var(--red);">死锁环路:</strong> ${esc((c.agents || []).join(" → "))}
        <div class="muted-text">涉及资源: ${esc((c.resources || []).join(", "))}</div>
        <div class="muted-text">建议: ${esc(c.suggestion || "")}</div>
      </div>`).join("");
    }
    if (waits.length === 0) {
      wdHtml += '<div class="empty">等待队列为空</div>';
    } else {
      wdHtml += waits.map((w) => `<div class="item-box">
        <div class="item-top"><strong class="mono">${esc(w.resource_type)}:${esc(w.resource_id)}</strong><span class="badge badge-warn">P${w.priority} · ${esc(w.status)}</span></div>
        <div class="muted-text">等待 Agent: ${esc(w.waiting_agent)}</div>
      </div>`).join("");
    }
    wdEl.innerHTML = wdHtml;

    const histEl = document.getElementById("locks-history-list");
    if (history.length === 0) {
      histEl.innerHTML = '<div class="empty">暂无锁审计历史记录</div>';
    } else {
      histEl.innerHTML = `<table class="data-table"><thead><tr><th>时间</th><th>事件</th><th>目标</th><th>说明</th></tr></thead><tbody>` +
        history.map((h) => `<tr><td class="mono">${esc(h.created_at || "-")}</td><td><span class="badge">${esc(h.change_type)}</span></td><td class="mono">${esc(h.target)}</td><td>${esc(h.description || "")}</td></tr>`).join("") +
        `</tbody></table>`;
    }
  } catch (e) {
    console.error("locks err:", e);
  }
}

window.releaseLock = async function (resourceType, resourceId, holderAgent) {
  const token = (document.getElementById("lock-auth-token")?.value || "").trim();
  try {
    await apiPost(
      "/api/v1/locks/release",
      { resource_type: resourceType, resource_id: resourceId, holder_agent: holderAgent, force: false },
      token
    );
    mirrorBlackScreen(`agent-body coordination release --resource-type ${resourceType} --resource-id "${resourceId}" --holder-agent "${holderAgent}"`, "body_lock_release", { resource_type: resourceType, resource_id: resourceId, holder_agent: holderAgent });
    loadLocks();
    loadOverview();
  } catch (e) {
    showToast("释放失败: " + e.message, true);
  }
};

async function runLockAction(mode) {
  const resource_type = document.getElementById("lock-acq-type")?.value || "custom";
  const resource_id = (document.getElementById("lock-acq-id")?.value || "").trim();
  const holder_agent = (document.getElementById("lock-acq-agent")?.value || "web-console").trim();
  const scope = document.getElementById("lock-acq-scope")?.value || "exclusive";
  const token = (document.getElementById("lock-auth-token")?.value || "").trim();
  const msgEl = document.getElementById("lock-acq-msg");
  if (!resource_id) return alert("请输入资源 ID");
  try {
    const url = mode === "wait" ? "/api/v1/locks/wait" : "/api/v1/locks/acquire";
    const data = await apiPost(url, { resource_type, resource_id, holder_agent, scope, ttl_seconds: 120, wait_timeout_ms: 800 }, token);
    mirrorBlackScreen(`agent-body coordination ${mode} -t ${resource_type} -i "${resource_id}" -a "${holder_agent}"`, mode === "wait" ? "body_lock_wait" : "body_lock_acquire", { resource_type, resource_id, holder_agent, scope });
    if (msgEl) msgEl.innerText = data.acquired ? `✅ 已获锁 (${data.lock_id || "ok"})` : `⏳ 冲突/排队: ${data.conflict_reason || data.status || "waiting"}`;
    loadLocks();
    loadOverview();
  } catch (e) {
    if (msgEl) msgEl.innerText = `失败: ${e.message}`;
  }
}

/* ─── 4. 生态防爆路由器 ──────────────────────────────────────────── */
async function loadEcosystem() {
  try {
    state.ecoData = await apiGet("/api/v1/ecosystem");
    document.getElementById("cnt-mcps").innerText = state.ecoData.summary?.total_mcps || 0;
    document.getElementById("cnt-skills").innerText = state.ecoData.summary?.total_skills || 0;
    document.getElementById("cnt-svcs").innerText = state.ecoData.summary?.total_services || 0;
    renderEcosystemLists();
    runContextRoute();
  } catch (e) {
    console.error("eco err:", e);
  }
}

function renderEcosystemLists() {
  if (!state.ecoData) return;
  const d = state.ecoData;
  const kw = (document.getElementById("eco-skill-filter")?.value || "").trim().toLowerCase();

  document.getElementById("eco-mcps").innerHTML = (d.mcps || []).map((m) => `<div class="item-box">
    <div class="item-top"><strong>${esc(m.server_name)}</strong><span class="badge">${esc(m.client_source)} · ${esc(m.transport)}</span></div>
    <div class="mono muted-text">${esc(m.command_or_url)}</div>
  </div>`).join("") || '<div class="empty">暂无 MCP 记录</div>';

  const skills = (d.skills || []).filter((s) =>
    !kw || s.skill_name.toLowerCase().includes(kw) || s.description.toLowerCase().includes(kw)
  );
  document.getElementById("eco-skills").innerHTML = skills.slice(0, 80).map((s) => `<div class="item-box">
    <div class="item-top"><strong>${esc(s.skill_name)}</strong><span class="badge">~${s.est_tokens} tok</span></div>
    <div class="muted-text">${esc(s.description.slice(0, 100))}</div>
  </div>`).join("") || '<div class="empty">无匹配 SKILL</div>';

  document.getElementById("eco-services").innerHTML = (d.services || []).map((s) => `<div class="item-box">
    <div class="item-top">
      <strong>${esc(s.service_name)}</strong>
      <div>
        <span class="badge ${s.status === "healthy" ? "badge-ok" : ""}">${esc(s.status)}</span>
        <button class="btn btn-ghost btn-xs eco-svc-check-btn" data-service-name="${esc(s.service_name)}">⚡ 探活</button>
      </div>
    </div>
    <div class="mono muted-text">${esc(s.endpoint)}</div>
    <div class="muted-text">鉴权环境变量: ${esc(s.auth_env_var || "无需")}</div>
  </div>`).join("") || '<div class="empty">暂无外部服务</div>';
  document.querySelectorAll("#eco-services .eco-svc-check-btn").forEach((btn) => {
    btn.addEventListener("click", () => checkExternalService(btn.dataset.serviceName));
  });
}

window.checkExternalService = async function (name) {
  try {
    const rep = await apiGet(`/api/v1/ecosystem/service-check?name=${encodeURIComponent(name)}`);
    mirrorBlackScreen(`agent-body service check "${name}"`, "body_service_contact", { action: "check", service_name: name });
    alert(`服务 ${name} 探活结果:\n${JSON.stringify(rep, null, 2)}`);
    loadEcosystem();
  } catch (e) {
    alert("探活失败: " + e.message);
  }
};

async function runHookTest(kind) {
  const tool_name = document.getElementById("hook-tool-name")?.value || "write_file";
  const rawArgs = document.getElementById("hook-tool-args")?.value || "{}";
  const error_output = document.getElementById("hook-error-output")?.value?.trim() || "";
  const out = document.getElementById("hook-result");
  let args = {};
  try { args = JSON.parse(rawArgs); } catch (e) { return alert("入参 JSON 格式错误: " + e.message); }
  const isFailure = kind === "post" && error_output.length > 0;
  try {
    const reqBody = kind === "pre"
      ? { tool_name, args }
      : { tool_name, args, success: !isFailure, error_output: isFailure ? error_output : null };
    const res = await apiPost(kind === "pre" ? "/api/v1/hooks/pre" : "/api/v1/hooks/post", reqBody);
    const cliMirror = isFailure
      ? `agent-body hooks post --tool-name ${tool_name} --args '${rawArgs}' --success=false --error-output '${error_output}'`
      : `agent-body hooks ${kind} --tool-name ${tool_name} --args '${rawArgs}'`;
    mirrorBlackScreen(cliMirror, kind === "pre" ? "body_hook_pre" : "body_hook_post", reqBody);
    if (out) {
      const hasWarn = Boolean(res.has_warnings || (res.warnings && res.warnings.length));
      const allowed = res.allowed !== false;
      const rx = res.recovery_prescription;
      const modeBadge = res.concurrency_mode
        ? `<span class="badge">${esc(res.concurrency_mode)}</span>`
        : "";
      const badgeCls = !allowed ? "badge-err" : (hasWarn || rx) ? "badge-warn" : "badge-ok";
      const badgeTxt = !allowed ? "🛑 已拦截 (BLOCK)" : rx ? `⚡ 自愈处方 (${esc(rx.failure_kind)})` : hasWarn ? "⚠️ 触发告警与建议" : "✅ 安全放行";
      const warns = (res.warnings || []).map((w) => `<div class="item-box" style="border-color:var(--orange);">${esc(w)}</div>`).join("");
      const sugs = (res.suggestions || []).map((s) => `<div class="item-box">${esc(s)}</div>`).join("");
      const rxHtml = rx
        ? `<div class="item-box" style="border-color:var(--orange);">
             <div><strong>🔧 ${esc(rx.failure_kind)}</strong> (${esc(rx.target)} · ${rx.elapsed_us} μs${rx.lease_downgraded ? " · 已降级乐观租约" : ""})</div>
             <div class="muted-text mt-4">${esc(rx.root_cause)}</div>
             ${(rx.recovery_actions || []).map((a) => `<div class="mt-4">• ${esc(a)}</div>`).join("")}
           </div>`
        : "";
      const modeReason = res.concurrency_reason ? `<div class="muted-text mt-4">${esc(res.concurrency_reason)}</div>` : "";
      out.innerHTML = `
        <div class="item-top"><strong>${kind === "pre" ? "Pre-Hook 预检结果" : "Post-Hook 回写与自愈结果"}</strong><div>${modeBadge} <span class="badge ${badgeCls}">${badgeTxt}</span></div></div>
        ${modeReason}
        <div class="mt-8">${rxHtml}${warns}${sugs || (!warns && !rx ? '<div class="muted-text">未发现冲突，操作已记录。</div>' : "")}</div>
        ${rawJsonDrawer(res, "查看 Hook 原始 JSON")}
      `;
    }
  } catch (e) {
    if (out) out.innerHTML = `<div class="empty">${esc(e.message)}</div>`;
  }
}

async function runHookGenerate() {
  const client = document.getElementById("hook-client-select")?.value || "agy";
  const out = document.getElementById("hook-result");
  try {
    const res = await apiGet(`/api/v1/hooks/generate?client=${encodeURIComponent(client)}`);
    mirrorBlackScreen(`agent-body hooks generate --client ${client} --dry-run`, "body_hook_generate", { client, dry_run: true });
    if (out) {
      out.innerHTML = `
        <div class="item-top"><strong>⚙️ 客户端 Hook 配置 (${esc(client)})</strong><span class="badge badge-ok">已生成</span></div>
        <div class="muted-text mt-8">目标路径: <code class="mono">${esc(res.target_path || "-")}</code></div>
        ${rawJsonDrawer(res, "查看生成配置详情 JSON")}
      `;
    }
  } catch (e) {
    if (out) out.innerHTML = `<div class="empty">${esc(e.message)}</div>`;
  }
}

async function runContextRoute() {
  const intent = document.getElementById("route-intent")?.value || "";
  const budget = document.getElementById("route-budget")?.value || "600";
  const badge = document.getElementById("eco-savings-badge");
  const out = document.getElementById("route-result");
  try {
    const plan = await apiGet(`/api/v1/ecosystem/route?intent=${encodeURIComponent(intent)}&budget=${encodeURIComponent(budget)}`);
    badge.innerText = `消耗 ${plan.route_tokens_used} tok · 节省 ${Number(plan.saved_pct || 0).toFixed(1)}% (全量 ${plan.total_skills_full_tokens} tok)`;
    mirrorBlackScreen(`agent-body skill route "${intent}" --budget-tokens ${budget}`, "body_skill_route", { intent, budget_tokens: Number(budget) });
    out.innerHTML = `
      <div class="item-box"><strong>命中 SKILL (${plan.skills.length})</strong>${plan.skills.map((s) => `<div class="mt-8"><span class="badge badge-ok">${esc(s.skill_name)}</span><div class="muted-text">${esc(s.summary)}</div></div>`).join("") || '<div class="muted-text">无</div>'}</div>
      <div class="item-box"><strong>推荐 MCP (${plan.mcps.length})</strong>${plan.mcps.map((m) => `<div class="mt-8"><span class="badge">${esc(m.server_name)}</span><div class="mono muted-text">${esc(m.transport)} · ${esc(m.client_source)}</div></div>`).join("") || '<div class="muted-text">无</div>'}</div>
      <div class="item-box"><strong>外部服务 (${plan.services.length})</strong>${plan.services.map((s) => `<div class="mt-8"><span class="badge badge-warn">${esc(s.service_name)}</span><div class="mono muted-text">${esc(s.endpoint)}</div></div>`).join("") || '<div class="muted-text">无</div>'}</div>
    `;
  } catch (e) {
    badge.innerText = "路由失败";
    out.innerHTML = `<div class="empty">${esc(e.message)}</div>`;
  }
}

/* ─── 5. 规约、记忆、变更审计与 Mesh ──────────────────────────────── */
async function loadGovernance() {
  try {
    const q = document.getElementById("gov-mem-search")?.value || "";
    const [gov, mesh] = await Promise.all([
      apiGet(`/api/v1/governance?q=${encodeURIComponent(q)}`),
      apiGet("/api/v1/mesh/status"),
    ]);
    state.govData = gov;

    document.getElementById("gov-rules").innerHTML = (gov.placement_rules || []).map((r) => `<div class="item-box">
      <div class="item-top"><strong>${esc(r.rule_name)}</strong><span class="badge">P${r.priority} · ${esc(r.pattern_type)}</span></div>
      <div class="mono" style="color:var(--green);">${esc(r.target_base_dir)}</div>
      <div class="muted-text">${esc(r.description || "")}</div>
    </div>`).join("");

    document.getElementById("gov-memories").innerHTML = (gov.memories || []).map((m) => {
      const revTag = (m.tags || []).find((t) => typeof t === "string" && t.startsWith("rev:v")) || "rev:v1";
      return `<div class="item-box">
      <div class="item-top"><span class="badge">${esc(m.memory_type)}</span><span class="badge">${esc(revTag)}</span><span class="mono muted-text">${esc(m.id || "")} · 权重 ${Number(m.weight || 0).toFixed(2)}</span></div>
      <div>${esc(m.summary || m.content.slice(0, 140))}</div>
    </div>`;
    }).join("") || '<div class="empty">暂无长期记忆</div>';

    document.getElementById("gov-changes").innerHTML = (gov.recent_changes || []).slice(0, 40).map((c) => `<div class="item-box">
      <div class="item-top"><span class="badge">${esc(c.change_type)}</span><span class="mono muted-text">${esc(c.created_at || "")}</span></div>
      <div class="mono">${esc(c.target)}</div>
    </div>`).join("") || '<div class="empty">暂无变更记录</div>';

    const pf = gov.preflight || {};
    document.getElementById("gov-mesh-preflight").innerHTML = `
      <div class="item-box">
        <div class="item-top"><strong>Peer Mesh 联邦节点</strong><span class="badge ${mesh.mesh_enabled ? "badge-ok" : ""}">${mesh.mesh_enabled ? "已启用" : "单机模式"}</span></div>
        <div class="mono muted-text">Node: ${esc(mesh.node_id)} · OS: ${esc(mesh.platform_os)} · Peers: ${(mesh.peers || []).length}</div>
      </div>
      <div class="item-box">
        <div class="item-top"><strong>Preflight 运行环境预检</strong><span class="badge ${pf.passed_required ? "badge-ok" : "badge-err"}">${pf.passed_required ? "PASS" : "FAIL"}</span></div>
        ${(pf.items || []).map((it) => `<div class="muted-text" style="margin-top:4px;">• <strong>${esc(it.name)}</strong> [${esc(it.status)}]: ${esc(it.message)}</div>`).join("")}
      </div>
    `;
  } catch (e) {
    console.error("gov err:", e);
  }
}

async function runBriefAssemble() {
  const intent = document.getElementById("brief-intent")?.value || "";
  const budget = document.getElementById("brief-budget")?.value || "1500";
  const includeReceipt = document.getElementById("brief-receipt-chk")?.checked ?? false;
  const out = document.getElementById("brief-result");
  try {
    const qs = `intent=${encodeURIComponent(intent)}&budget=${encodeURIComponent(budget)}${includeReceipt ? "&include_receipt=true" : ""}`;
    const res = await apiGet(`/api/v1/brief?${qs}`);
    const mcpArgs = includeReceipt
      ? { query: intent, budget_tokens: Number(budget), include_receipt: true }
      : { query: intent, budget_tokens: Number(budget) };
    mirrorBlackScreen(`agent-body brief${includeReceipt ? " --receipt" : ""}`, "body_brief", mcpArgs);
    const r = res.receipt;
    const receiptHtml = r
      ? `<div class="muted-text" style="margin:6px 0;">召回回执: mode=<code>${esc(r.search?.search_mode || "-")}</code> · delivered=${(r.delivered || []).length} · omitted=${(r.omitted || []).length}</div>${rawJsonDrawer(r, "查看脱敏召回回执 (RecallReceipt)")}`
      : "";
    if (out) out.innerHTML = `<div class="muted-text" style="margin-bottom:6px;">综合质量分: <span class="badge badge-ok">${res.quality?.overall ?? "-"}/100</span></div><pre class="md-pre">${esc(res.markdown)}</pre>${receiptHtml}`;
  } catch (e) {
    if (out) out.innerHTML = `<div class="empty">${esc(e.message)}</div>`;
  }
}

async function runPlaceSuggest() {
  const object_type = document.getElementById("place-type")?.value || "script";
  const name = document.getElementById("place-name")?.value || "unnamed";
  const intent = document.getElementById("place-intent")?.value || "";
  const out = document.getElementById("place-result");
  try {
    const res = await apiPost("/api/v1/placement/suggest", { object_type, name, intent });
    mirrorBlackScreen(`agent-body place suggest --type ${object_type} --name "${name}" --intent "${intent}"`, "body_placement_suggest", { object_type, name, intent });
    if (out) {
      out.innerHTML = `
        <div class="item-box">
          <div class="item-top">
            <strong class="mono" style="color:var(--green);font-size:13px;">${esc(res.suggested_path)}</strong>
            <span class="badge ${res.conflict_detected ? "badge-warn" : "badge-ok"}">${res.conflict_detected ? "存在同名冲突" : "路径安全可用"}</span>
          </div>
          <div class="muted-text">命中规约: <strong>${esc(res.rule_matched || "-")}</strong> · ${esc(res.reason || "")}</div>
          <div class="muted-text mt-8">${esc(res.naming_convention || "")}</div>
        </div>
        ${rawJsonDrawer(res, "查看放置推导原始 JSON")}
      `;
    }
  } catch (e) {
    if (out) out.innerHTML = `<div class="empty">${esc(e.message)}</div>`;
  }
}

async function runPlaceLearn() {
  const out = document.getElementById("place-result");
  try {
    const res = await apiGet("/api/v1/placement/learn?min_samples=3");
    mirrorBlackScreen("agent-body place learn --min-samples 3", "body_placement_learn", { min_samples: 3, accept: false });
    if (out) {
      const cands = res.candidates || res.suggestions || [];
      out.innerHTML = `
        <div class="item-box">
          <div class="item-top"><strong>🧠 放置规则自演化分析</strong><span class="badge">${cands.length} 个候选规则</span></div>
          ${cands.length ? cands.map((c) => `<div class="mt-8 mono">${esc(JSON.stringify(c))}</div>`).join("") : '<div class="muted-text mt-8">近期未发现偏离既有规则的新目录聚类。</div>'}
        </div>
        ${rawJsonDrawer(res, "查看自演化原始 JSON")}
      `;
    }
  } catch (e) {
    if (out) out.innerHTML = `<div class="empty">${esc(e.message)}</div>`;
  }
}

async function runMemoryAdd() {
  const memory_type = document.getElementById("mem-add-type")?.value || "decision";
  const content = (document.getElementById("mem-add-content")?.value || "").trim();
  const supersedes_id = (document.getElementById("mem-add-supersedes")?.value || "").trim() || null;
  const expectedVerRaw = (document.getElementById("mem-add-expected-ver")?.value || "").trim();
  const expected_version = expectedVerRaw ? Number(expectedVerRaw) : null;
  const evidenceRaw = (document.getElementById("mem-add-evidence")?.value || "").trim();
  const evidence_refs = evidenceRaw ? evidenceRaw.split(",").map((s) => s.trim()).filter(Boolean) : [];
  if (!content) return alert("请输入记忆内容");
  const payload = { memory_type, content };
  const mcpArgs = { type: memory_type, content };
  let cliExtra = "";
  if (supersedes_id) { payload.supersedes_id = supersedes_id; mcpArgs.supersedes_id = supersedes_id; cliExtra += ` --supersedes ${supersedes_id}`; }
  if (expected_version) { payload.expected_version = expected_version; mcpArgs.expected_version = expected_version; cliExtra += ` --expected-version ${expected_version}`; }
  if (evidence_refs.length) {
    payload.evidence_refs = evidence_refs;
    mcpArgs.evidence_refs = evidence_refs;
    evidence_refs.forEach((ev) => { cliExtra += ` --evidence ${ev}`; });
  }
  try {
    await apiPost("/api/v1/memories/add", payload);
    mirrorBlackScreen(`agent-body memory add --type ${memory_type}${cliExtra} "${content}"`, "body_memory_add", mcpArgs);
    document.getElementById("mem-add-content").value = "";
    if (document.getElementById("mem-add-supersedes")) document.getElementById("mem-add-supersedes").value = "";
    if (document.getElementById("mem-add-expected-ver")) document.getElementById("mem-add-expected-ver").value = "";
    if (document.getElementById("mem-add-evidence")) document.getElementById("mem-add-evidence").value = "";
    loadGovernance();
  } catch (e) {
    alert("写入失败: " + e.message);
  }
}

async function runMemoryHistory() {
  const historyId = (document.getElementById("mem-rev-id")?.value || "").trim();
  if (!historyId) return alert("请先填写目标 memory_id");
  const out = document.getElementById("mem-audit-result");
  try {
    const res = await apiGet(`/api/v1/memories/audit?history_id=${encodeURIComponent(historyId)}`);
    mirrorBlackScreen(`agent-body memory audit --history-id ${historyId}`, "body_memory_audit", { history_id: historyId });
    const hist = res.history || {};
    const chainHtml = (hist.chain || []).map((entry) => `<div class="item-box">
      <div class="item-top"><span class="badge">v${entry.version}</span><span class="badge">${esc(entry.status)}</span><span class="mono muted-text">${esc(entry.id)}</span></div>
      <div>${esc(entry.summary || entry.content_preview || "")}</div>
      ${(entry.evidence_refs || []).length ? `<div class="muted-text mono">evidence: ${esc(entry.evidence_refs.join(", "))}</div>` : ""}
    </div>`).join("") || '<div class="empty">无修订链记录</div>';
    if (out) {
      out.innerHTML = `<div class="muted-text" style="margin-bottom:6px;">修订链 ${esc(hist.requested_id || historyId)} · 共 ${hist.total_revisions ?? 0} 个版本 · 最新 ${esc(hist.latest_id || "-")} (v${hist.latest_version ?? 1})</div>${chainHtml}${rawJsonDrawer(res, "查看修订链 JSON")}`;
    }
  } catch (e) {
    if (out) out.innerHTML = `<div class="empty">${esc(e.message)}</div>`;
  }
}

async function runMemoryRetire() {
  const retireId = (document.getElementById("mem-rev-id")?.value || "").trim();
  if (!retireId) return alert("请先填写待淘汰 memory_id");
  const verRaw = (document.getElementById("mem-rev-ver")?.value || "").trim();
  const expected_version = verRaw ? Number(verRaw) : null;
  const retire_reason = (document.getElementById("mem-rev-reason")?.value || "").trim() || null;
  const payload = { retire_id: retireId };
  const mcpArgs = { retire_id: retireId };
  let cliCmd = `agent-body memory audit --retire-id ${retireId}`;
  if (expected_version) { payload.expected_version = expected_version; mcpArgs.expected_version = expected_version; cliCmd += ` --expected-version ${expected_version}`; }
  if (retire_reason) { payload.retire_reason = retire_reason; mcpArgs.retire_reason = retire_reason; cliCmd += ` --retire-reason "${retire_reason}"`; }
  const out = document.getElementById("mem-audit-result");
  try {
    const res = await apiPost("/api/v1/memories/audit", payload);
    mirrorBlackScreen(cliCmd, "body_memory_audit", mcpArgs);
    const r = res.retire || {};
    if (out) {
      out.innerHTML = `<div class="item-box"><div class="item-top"><span class="badge badge-ok">retired -> ${esc(r.new_status || "outdated")}</span><span class="mono muted-text">${esc(r.id || retireId)} (v${r.version ?? "?"})</span></div><div>${esc(r.reason || "已完成状态淘汰 (与 cold archive 区分)")}</div></div>${rawJsonDrawer(res, "查看淘汰响应 JSON")}`;
    }
    loadGovernance();
  } catch (e) {
    if (out) out.innerHTML = `<div class="empty">${esc(e.message)}</div>`;
  }
}

async function runMemorySearch() {
  const q = document.getElementById("gov-mem-search")?.value || "";
  const hybrid = document.getElementById("mem-hybrid-chk")?.checked ?? true;
  const includeReceipt = document.getElementById("mem-receipt-chk")?.checked ?? false;
  const out = document.getElementById("gov-memories");
  try {
    const res = await apiGet(`/api/v1/memories/search?q=${encodeURIComponent(q)}&hybrid=${hybrid}${includeReceipt ? "&include_receipt=true" : ""}`);
    const mcpArgs = includeReceipt ? { query: q, hybrid, include_receipt: true } : { query: q, hybrid };
    mirrorBlackScreen(`agent-body memory search "${q}"${hybrid ? " --hybrid" : ""}${includeReceipt ? " --receipt" : ""}`, "body_memory_search", mcpArgs);
    const items = res.items || [];
    const listHtml = items.map((item) => {
      const m = item.memory || item;
      const rrf = item.rrf_score !== undefined ? ` · RRF ${Number(item.rrf_score).toFixed(4)}` : "";
      return `<div class="item-box"><div class="item-top"><span class="badge">${esc(m.memory_type)}</span><span class="muted-text">${esc(res.mode)}${rrf}</span></div><div>${esc(m.summary || (m.content || "").slice(0, 160))}</div></div>`;
    }).join("") || '<div class="empty">无匹配记忆</div>';
    const r = res.receipt;
    const fb = r?.search?.fallback_reason ? ` · fallback=${esc(r.search.fallback_reason)}` : "";
    const receiptHtml = r
      ? `<div class="muted-text" style="margin:6px 0;">召回回执: mode=<code>${esc(r.search?.search_mode || res.mode || "-")}</code>${fb} · delivered=${(r.delivered || []).length} · omitted=${(r.omitted || []).length}</div>${rawJsonDrawer(r, "查看脱敏召回回执 (RecallReceipt)")}`
      : "";
    if (out) out.innerHTML = `${listHtml}${receiptHtml}`;
  } catch (e) {
    if (out) out.innerHTML = `<div class="empty">${esc(e.message)}</div>`;
  }
}

async function runMemoryAudit() {
  const out = document.getElementById("mem-audit-result");
  try {
    const rep = await apiGet("/api/v1/memories/audit");
    mirrorBlackScreen("agent-body memory audit", "body_memory_audit", {});
    if (out) {
      const conflictHtml = typeof renderMemoryConflictCards === "function" && (rep.conflicts || []).length
        ? renderMemoryConflictCards(rep)
        : "";
      out.innerHTML = `
        <div class="summary-kpi-row">
          <div class="summary-kpi"><span class="sk-label">总记忆数</span><span class="sk-val">${rep.total_memories ?? 0}</span></div>
          <div class="summary-kpi"><span class="sk-label">活跃记忆</span><span class="sk-val c-green">${rep.active_memories ?? 0}</span></div>
          <div class="summary-kpi"><span class="sk-label">半衰期衰减</span><span class="sk-val c-orange">${rep.decayed_count ?? 0}</span></div>
          <div class="summary-kpi"><span class="sk-label">语义矛盾</span><span class="sk-val">${rep.conflict_count ?? 0}</span></div>
        </div>
        ${conflictHtml}
        ${rawJsonDrawer(rep, "查看记忆审计明细 JSON")}
      `;
    }
  } catch (e) {
    if (out) out.innerHTML = `<div class="empty">${esc(e.message)}</div>`;
  }
}

async function loadAnalytics() {
  const hEl = document.getElementById("ana-heatmap");
  const tEl = document.getElementById("ana-trend");
  try {
    const [heat, trend] = await Promise.all([apiGet("/api/v1/analytics/heatmap?days=30"), apiGet("/api/v1/analytics/trend?days=30")]);
    mirrorBlackScreen("agent-body analytics heatmap --days 30", "body_analytics_heatmap", { days: 30 });
    if (hEl) {
      const cells = heat.heatmap || [];
      const maxCnt = Math.max(1, ...cells.map((c) => c.change_count || 0));
      hEl.innerHTML = `
        ${cells.length ? cells.slice(0, 10).map((c) => {
          const pct = Math.max(6, Math.round(((c.change_count || 0) / maxCnt) * 100));
          return `<div class="bar-row"><div class="bar-row-head"><span class="mono">${esc(c.directory)}</span><strong>${c.change_count} 次变更</strong></div><div class="bar-track"><div class="bar-fill warn" style="width:${pct}%"></div></div></div>`;
        }).join("") : '<div class="empty">近 30 天暂无变更热力记录</div>'}
        ${rawJsonDrawer(heat, "查看 DuckDB 热力图原始 JSON")}
      `;
    }
    if (tEl) {
      const rows = trend.asset_growth_trend || [];
      const maxAsset = Math.max(1, ...rows.map((r) => r.cumulative_count || r.daily_count || 0));
      const gs = trend.graph_stats || {};
      tEl.innerHTML = `
        <div class="summary-kpi-row">
          <div class="summary-kpi"><span class="sk-label">统计窗口</span><span class="sk-val">${trend.time_span_days ?? 30} 天</span></div>
          <div class="summary-kpi"><span class="sk-label">图谱节点</span><span class="sk-val c-cyan">${gs.total_nodes ?? "-"}</span></div>
          <div class="summary-kpi"><span class="sk-label">图谱边</span><span class="sk-val c-green">${gs.total_edges ?? "-"}</span></div>
        </div>
        ${rows.slice(0, 8).map((r) => {
          const val = r.cumulative_count || r.daily_count || 0;
          const pct = Math.max(6, Math.round((val / maxAsset) * 100));
          return `<div class="bar-row"><div class="bar-row-head"><span>${esc(r.asset_type)}</span><strong>${val}</strong></div><div class="bar-track"><div class="bar-fill ok" style="width:${pct}%"></div></div></div>`;
        }).join("")}
        ${rawJsonDrawer(trend, "查看 DuckDB 趋势原始 JSON")}
      `;
    }
  } catch (e) {
    if (hEl) hEl.innerHTML = `<div class="empty">${esc(e.message)}</div>`;
  }
}

async function runAnalyticsExport() {
  const table = document.getElementById("ana-export-table")?.value || "assets";
  const msgEl = document.getElementById("ana-export-msg");
  try {
    const res = await apiPost("/api/v1/analytics/export", { table });
    const actualOut = res.output_path || `<temp_dir>/agent_body_${table}.parquet`;
    mirrorBlackScreen(`agent-body analytics export --table ${table} --output-path ${actualOut}`, "body_analytics_export", { table, output_path: actualOut });
    if (msgEl) msgEl.innerText = `✅ 已导出 ${res.rows_exported ?? ""} 行至 ${actualOut}`;
  } catch (e) {
    if (msgEl) msgEl.innerText = `导出失败: ${e.message}`;
  }
}

async function runGcPreview() {
  const out = document.getElementById("gc-result");
  try {
    const res = await apiGet("/api/v1/env/gc?max_age_hours=72");
    mirrorBlackScreen("agent-body gc --max-age-hours 72", "body_env_gc", { max_age_hours: 72, apply: false });
    if (out) {
      const mb = ((res.candidate_bytes_reclaimed || 0) / 1048576).toFixed(1);
      const scanned = res.tmp_dir_scanned || "temp_dir";
      out.innerHTML = `
        <div class="item-top"><strong>🧹 ${esc(scanned)} 扫描结果</strong><span class="badge badge-ok">Dry-Run 安全预览</span></div>
        <div class="summary-kpi-row mt-8">
          <div class="summary-kpi"><span class="sk-label">待清理文件数</span><span class="sk-val c-orange">${res.candidate_files_count ?? 0}</span></div>
          <div class="summary-kpi"><span class="sk-label">可释放空间</span><span class="sk-val">${mb} MB</span></div>
          <div class="summary-kpi"><span class="sk-label">实际删除</span><span class="sk-val c-green">${res.deleted_files_count ?? 0} (零误删)</span></div>
        </div>
        ${rawJsonDrawer(res, "查看 GC 候选列表 JSON")}
      `;
    }
  } catch (e) {
    if (out) out.innerHTML = `<div class="empty">${esc(e.message)}</div>`;
  }
}

async function runSessionClosePreview() {
  const out = document.getElementById("gc-result");
  try {
    const res = await apiPost("/api/v1/session/close", { session_id: "web-preview", clean_temp: true });
    mirrorBlackScreen("agent-body close web-preview --dry-run", "body_session_close", { session_id: "web-preview", dry_run: true });
    if (out) {
      out.innerHTML = `
        <div class="item-top"><strong>📋 会话完工结清预览</strong><span class="badge badge-ok">Dry-Run 模拟</span></div>
        <div class="muted-text mt-8">会话 ID: <code class="mono">${esc(res.session_id || "web-preview")}</code> · 已检测关联记忆与临时清理清单。</div>
        ${rawJsonDrawer(res, "查看结清报告 JSON")}
      `;
    }
  } catch (e) {
    if (out) out.innerHTML = `<div class="empty">${esc(e.message)}</div>`;
  }
}

async function runMeshQuery(action) {
  const port = Number(document.getElementById("mesh-port-input")?.value || 8080);
  const out = document.getElementById("mesh-query-result");
  try {
    const res = await apiGet(`/api/v1/mesh/query?action=${action}&port=${port}`);
    mirrorBlackScreen(`agent-body mesh ${action === "port" ? "port " + port : action}`, "body_mesh_query", { action, port });
    if (out) {
      out.innerHTML = `
        <div class="item-box">
          <div class="item-top"><strong>🌐 Peer Mesh 查询 (${esc(action)})</strong><span class="badge badge-ok">已响应</span></div>
          ${rawJsonDrawer(res, "查看 Mesh 返回 JSON")}
        </div>
      `;
    }
  } catch (e) {
    if (out) out.innerHTML = `<div class="empty">${esc(e.message)}</div>`;
  }
}

async function loadParityMatrix() {
  const badge = document.getElementById("parity-summary-badge");
  const box = document.getElementById("parity-matrix-box");
  if (!box) return;
  try {
    const m = await apiGet("/api/v1/parity/matrix");
    if (badge) badge.innerText = `${m.synced_count}/${m.total_mcp_tools} (${Number(m.coverage_pct).toFixed(0)}%)`;
    box.innerHTML = `<table class="data-table"><thead><tr><th>MCP 工具</th><th>CLI 命令</th><th>Web 端点</th><th>状态</th></tr></thead><tbody>` +
      (m.items || []).map((it) => `<tr>
        <td class="mono"><strong>${esc(it.mcp_tool)}</strong></td>
        <td class="mono">${esc(it.cli_command)}</td>
        <td class="mono">${esc(it.web_endpoint)}</td>
        <td><span class="badge ${it.status === "synced" ? "badge-ok" : "badge-err"}">${esc(it.status)}</span></td>
      </tr>`).join("") + `</tbody></table>`;
  } catch (e) {
    box.innerHTML = `<div class="empty">${esc(e.message)}</div>`;
  }
}

/* ─── SSE 实时事件流 ─────────────────────────────────────────────── */
function initSSE() {
  const badge = document.getElementById("sse-badge");
  const stream = document.getElementById("event-stream");
  if (!badge || !stream) return;
  if (state.sseClient) {
    try { state.sseClient.close(); } catch (_) {}
    state.sseClient = null;
  }
  try {
    state.sseClient = createAuthSSE("/api/v1/stream", {
      onOpen() {
        badge.dataset.needAuth = "0";
        badge.style.cursor = "";
        badge.className = "sse-pill";
        badge.innerText = "SSE 在线";
        badge.title = "实时事件流已连接";
      },
      onMessage(event) {
        let evType = "EVENT";
        let evBody = event.data;
        let evTime = new Date().toLocaleTimeString("zh-CN", { hour12: false });
        try {
          const parsed = JSON.parse(event.data);
          evType = String(parsed.type || "event").toUpperCase();
          evBody = parsed.message || parsed.path || event.data;
          if (parsed.timestamp) {
            evTime = new Date(parsed.timestamp).toLocaleTimeString("zh-CN", { hour12: false });
          }
        } catch (_) {}
        const div = document.createElement("div");
        div.className = "event-item ok";
        div.innerHTML = `<div class="ev-head"><span class="badge">${esc(evType)}</span><span class="ev-time">${esc(evTime)}</span></div><div class="ev-body">${esc(evBody)}</div>`;
        stream.prepend(div);
        while (stream.children.length > 80) stream.removeChild(stream.lastChild);

        const sb = document.getElementById("sse-sidebar");
        const ub = document.getElementById("sse-unread-badge");
        if (sb && sb.classList.contains("collapsed") && ub) {
          state.unreadSse = (state.unreadSse || 0) + 1;
          ub.innerText = String(state.unreadSse);
          ub.classList.remove("hidden");
        }
        loadOverview();
        if (state.activeView === "locks") loadLocks();
      },
      onAuthError(status) {
        badge.dataset.needAuth = "1";
        badge.style.cursor = "pointer";
        badge.className = "sse-pill connecting";
        badge.innerText = "SSE 需 Token";
        badge.title = `SSE 鉴权失败 (HTTP ${status})，点击配置 [web].auth_token`;
      },
      onError() {
        badge.dataset.needAuth = "0";
        badge.style.cursor = "";
        badge.className = "sse-pill connecting";
        badge.innerText = "SSE 重连中";
        badge.title = "实时事件流断开，正在自动重连...";
      },
    });
  } catch (e) {
    badge.innerText = "SSE 不可用";
  }
}

/* ─── Hooks Token Audit & Replay Bench (低成本高收益对齐) ─────────── */
async function runHooksTokenAudit() {
  const box = document.getElementById("hooks-token-audit-box");
  if (!box) return;
  const session = document.getElementById("hooks-ta-session")?.value?.trim() || "";
  const latest = document.getElementById("hooks-ta-latest")?.value || "1";
  const compactOnly = Boolean(document.getElementById("hooks-ta-compact")?.checked);
  const qs = new URLSearchParams({ latest });
  if (session) qs.set("session", session);
  if (compactOnly) qs.set("compact_only", "true");
  box.innerHTML = '<div class="muted-text">正在执行 Token Guard 归因审计...</div>';
  mirrorBlackScreen(`agent-body hooks token-audit --latest ${latest}${session ? ` --session "${session}"` : ""}${compactOnly ? " --compact-only" : ""}`, null, { session, latest: Number(latest), compact_only: compactOnly });
  try {
    const res = await apiGet(`/api/v1/hooks/token-audit?${qs.toString()}`);
    const reports = res.reports || res.sessions || [];
    const totalTok = res.total_tokens ?? res.total_tool_tokens ?? "-";
    const savedTok = res.estimated_saved_tokens ?? res.saved_tokens ?? "-";
    box.innerHTML = `
      <div class="summary-kpi-row">
        <div class="summary-kpi"><span class="sk-label">会话数</span><span class="sk-val">${reports.length || res.session_count || "-"}</span></div>
        <div class="summary-kpi"><span class="sk-label">Tool Output Token</span><span class="sk-val">${esc(String(totalTok))}</span></div>
        <div class="summary-kpi"><span class="sk-label">可节省 Token</span><span class="sk-val c-green">${esc(String(savedTok))}</span></div>
      </div>
      ${rawJsonDrawer(res, "查看 Token Audit 明细 JSON")}
    `;
  } catch (e) {
    box.innerHTML = `<div class="empty">Token Audit 失败: ${esc(e.message)}</div>`;
  }
}

function fmtHookBytes(bytes) {
  const n = Number(bytes);
  if (!Number.isFinite(n)) return "-";
  const abs = Math.abs(n);
  const sign = n < 0 ? "-" : "";
  if (abs >= 1024 * 1024) return `${sign}${(abs / (1024 * 1024)).toFixed(2)} MB`;
  if (abs >= 1024) return `${sign}${(abs / 1024).toFixed(1)} KB`;
  return `${sign}${Math.round(abs).toLocaleString()} B`;
}

async function runHooksReplayBench() {
  const box = document.getElementById("hooks-replay-bench-box");
  if (!box) return;
  const client = document.getElementById("hooks-rb-client")?.value || "all";
  const cwRaw = document.getElementById("hooks-rb-context-window")?.value?.trim() || "";
  const contextWindow = /^\d+$/.test(cwRaw) ? Number(cwRaw) : 0;
  const session = document.getElementById("hooks-rb-session")?.value?.trim() || "";
  const latestRaw = Number(document.getElementById("hooks-rb-latest")?.value || "3");
  const latest = Number.isFinite(latestRaw) ? Math.max(1, Math.min(20, latestRaw)) : 3;
  const compactOnly = Boolean(document.getElementById("hooks-rb-compact")?.checked);
  const qs = new URLSearchParams({ latest: String(latest) });
  if (client && client !== "all") qs.set("client", client);
  if (contextWindow >= 32000) qs.set("context_window", String(contextWindow));
  if (session) qs.set("session", session);
  if (compactOnly) qs.set("compact_only", "true");
  box.innerHTML = '<div class="muted-text">正在按时间正序回放离线 Transcript 进行 A/B 压测...</div>';
  mirrorBlackScreen(
    `agent-body hooks replay-bench --latest ${latest}${client && client !== "all" ? ` --client ${client}` : ""}${contextWindow >= 32000 ? ` --context-window ${contextWindow}` : ""}${session ? ` --session "${session}"` : ""}${compactOnly ? " --compact-only" : ""}`,
    null,
    {
      client,
      session,
      latest,
      compact_only: compactOnly,
      ...(contextWindow >= 32000 ? { context_window: contextWindow } : {}),
    }
  );
  try {
    const res = await apiGet(`/api/v1/hooks/replay-bench?${qs.toString()}`);
    const sessions = Array.isArray(res.sessions) ? res.sessions : [];
    const byClient = Array.isArray(res.by_client) ? res.by_client : [];
    const cs = res.cross_session || {};
    const scanned = res.scanned_sessions ?? sessions.length;
    const dynSavedBytes = Number(res.total_dynamic_saved_bytes ?? 0);
    const dynSavedPct = Number(res.total_dynamic_saved_pct ?? 0).toFixed(1);
    const activeCwTok = Number(res.context_window_tokens ?? (contextWindow || 0));
    const cwLabel = activeCwTok >= 1000000
      ? `${(activeCwTok / 1000000).toFixed(activeCwTok % 1000000 === 0 ? 0 : 2)}M tok`
      : (activeCwTok > 0 ? `${Math.round(activeCwTok / 1000)}K tok` : "默认");
    const csHits = Number(cs.cross_session_reused_hits ?? 0);
    const csRawSaved = Number(cs.cross_session_reused_saved_bytes ?? 0);
    const csOverhead = Number(cs.cross_session_digest_overhead_bytes ?? 0);
    const csNetSaved = cs.cross_session_net_saved_bytes != null
      ? Number(cs.cross_session_net_saved_bytes)
      : Math.max(0, csRawSaved - csOverhead);
    const extraSaved = Number(res.total_watermark_extra_saved_bytes ?? 0);
    const stackPct = Number(res.overall_failure_stack_preservation_pct ?? 100).toFixed(1);
    const cacheBadge = res.prefix_cache_preserved ? "100%保持" : "异常";

    const clientRows = byClient.length
      ? byClient.map((r) => `<tr>
          <td><strong>${esc(String(r.brain_client || "-"))}</strong></td>
          <td>${esc(String(r.sessions ?? 0))}</td>
          <td>${esc(String(r.tool_executions ?? 0))}</td>
          <td>${esc(fmtHookBytes(r.baseline_bytes ?? 0))}</td>
          <td class="c-green">${esc(fmtHookBytes(r.dynamic_saved_bytes ?? 0))} (${esc(Number(r.dynamic_saved_pct ?? 0).toFixed(1))}%)</td>
          <td class="c-cyan">${esc(String(r.cross_session_reuse_hits ?? 0))} 次</td>
          <td class="c-green">${esc(fmtHookBytes(r.cross_session_net_saved_bytes ?? 0))}</td>
          <td>${esc(Number(r.failure_stack_preservation_pct ?? 100).toFixed(1))}%</td>
        </tr>`).join("")
      : "";

    const highlights = [];
    for (const s of sessions) {
      const tops = Array.isArray(s.top_savings) ? s.top_savings : [];
      for (const item of tops) {
        highlights.push({
          conv: s.conversation_id || "-",
          mechanism: item.mechanism || "-",
          tool: item.tool_name || "-",
          target: item.target || "-",
          saved: Number(item.saved_bytes ?? 0),
          before: Number(item.baseline_bytes ?? 0),
          after: Number(item.treatment_bytes ?? 0),
        });
      }
    }
    highlights.sort((a, b) => {
      const aCs = String(a.mechanism).includes("跨会话摘要复用") ? 1 : 0;
      const bCs = String(b.mechanism).includes("跨会话摘要复用") ? 1 : 0;
      if (aCs !== bCs) return bCs - aCs;
      return b.saved - a.saved;
    });
    const topRows = highlights.slice(0, 6).map((h) => `<tr>
      <td>${esc(String(h.conv).slice(0, 10))}</td>
      <td><span class="badge ${String(h.mechanism).includes("跨会话摘要复用") ? "badge-ok" : ""}">${esc(String(h.mechanism))}</span></td>
      <td>${esc(String(h.tool))}</td>
      <td style="max-width:200px;overflow:hidden;text-overflow:ellipsis;white-space:nowrap;" title="${esc(String(h.target))}">${esc(String(h.target))}</td>
      <td>${esc(fmtHookBytes(h.before))} → ${esc(fmtHookBytes(h.after))}</td>
      <td class="c-green">${esc(fmtHookBytes(h.saved))}</td>
    </tr>`).join("");

    box.innerHTML = `
      <div class="summary-kpi-row">
        <div class="summary-kpi"><span class="sk-label">回放会话数</span><span class="sk-val">${esc(String(scanned))}</span></div>
        <div class="summary-kpi"><span class="sk-label">Dynamic 总净省</span><span class="sk-val c-green">${esc(fmtHookBytes(dynSavedBytes))} (${esc(dynSavedPct)}%)</span></div>
        <div class="summary-kpi"><span class="sk-label">跨会话复用命中</span><span class="sk-val c-cyan">${esc(String(csHits))} 次</span></div>
        <div class="summary-kpi"><span class="sk-label">跨会话复用净省</span><span class="sk-val c-green">${esc(fmtHookBytes(csNetSaved))}</span></div>
        <div class="summary-kpi"><span class="sk-label">水位额外净省</span><span class="sk-val c-purple">${esc(`${extraSaved >= 0 ? "+" : ""}${fmtHookBytes(extraSaved)}`)}</span></div>
        <div class="summary-kpi"><span class="sk-label">堆栈保真 & Prefix Cache</span><span class="sk-val">${esc(`${stackPct}% · ${cacheBadge}`)}</span></div>
      </div>
      <div class="muted-text mt-8" style="font-size:12px;">
        窗口档位 ${esc(cwLabel)} ｜ Baseline ${esc(fmtHookBytes(res.total_baseline_bytes ?? 0))} → Static ${esc(fmtHookBytes(res.total_static_bytes ?? 0))} (${esc(Number(res.total_static_saved_pct ?? 0).toFixed(1))}%) → Dynamic ${esc(fmtHookBytes(res.total_dynamic_bytes ?? 0))} (${esc(dynSavedPct)}%) ｜ 跨会话复用明细：毛省 ${esc(fmtHookBytes(csRawSaved))} − 摘要开销 ${esc(fmtHookBytes(csOverhead))} = 净省 ${esc(fmtHookBytes(csNetSaved))}
      </div>
      ${clientRows ? `<div class="mt-8" style="overflow-x:auto;"><table class="data-table"><thead><tr><th>客户端</th><th>会话</th><th>工具</th><th>Baseline</th><th>Dynamic 净省</th><th>跨会话复用</th><th>跨会话净省</th><th>堆栈保真</th></tr></thead><tbody>${clientRows}</tbody></table></div>` : ""}
      ${topRows ? `<div class="mt-8" style="overflow-x:auto;"><table class="data-table"><thead><tr><th>会话</th><th>机制</th><th>工具</th><th>目标</th><th>载荷变化</th><th>省流</th></tr></thead><tbody>${topRows}</tbody></table></div>` : ""}
      ${rawJsonDrawer(res, "查看 Replay Bench 报告 JSON")}
    `;
  } catch (e) {
    box.innerHTML = `<div class="empty">Replay Bench 失败: ${esc(e.message)}</div>`;
  }
}

/* ─── Cross-Session Digest Cache (多客户端共享工作区摘要缓存可观测面板) ────── */
let __lastCrossSessionStaleCount = 0;
let __pruneConfirmTimer = null;

function resetPruneStaleConfirm(btn) {
  if (__pruneConfirmTimer) {
    clearTimeout(__pruneConfirmTimer);
    __pruneConfirmTimer = null;
  }
  if (!btn) return;
  delete btn.dataset.confirmArmed;
  btn.classList.remove("btn-danger");
  btn.classList.add("btn-ghost");
}

function syncPruneStaleButton(staleCount) {
  if (typeof staleCount === "number" && Number.isFinite(staleCount)) {
    __lastCrossSessionStaleCount = Math.max(0, Math.floor(staleCount));
  }
  const btn = document.getElementById("btn-hooks-prune-stale");
  if (!btn) return;
  resetPruneStaleConfirm(btn);
  const hasToken = Boolean(getStoredAuthToken());
  if (!hasToken) {
    btn.classList.add("hidden");
    btn.disabled = true;
    return;
  }
  btn.classList.remove("hidden");
  if (__lastCrossSessionStaleCount > 0) {
    btn.disabled = false;
    btn.textContent = `🧹 清理已失效条目 (${__lastCrossSessionStaleCount})`;
  } else {
    btn.disabled = true;
    btn.textContent = "🧹 无失效条目 (0)";
  }
}
window.syncPruneStaleButton = syncPruneStaleButton;

async function pruneStaleCrossSessionDigests() {
  const btn = document.getElementById("btn-hooks-prune-stale");
  if (!btn) return;
  if (!getStoredAuthToken()) {
    syncPruneStaleButton();
    showToast("请先点击右上角「🔑 Token」配置 [web].auth_token", true);
    return;
  }
  if (__lastCrossSessionStaleCount <= 0) {
    syncPruneStaleButton(0);
    return;
  }
  if (btn.dataset.confirmArmed !== "1") {
    btn.dataset.confirmArmed = "1";
    btn.classList.remove("btn-ghost");
    btn.classList.add("btn-danger");
    btn.textContent = `⚠️ 确认清理 ${__lastCrossSessionStaleCount} 条失效摘要？(4s)`;
    if (__pruneConfirmTimer) clearTimeout(__pruneConfirmTimer);
    __pruneConfirmTimer = setTimeout(() => syncPruneStaleButton(), 4000);
    return;
  }
  resetPruneStaleConfirm(btn);
  btn.disabled = true;
  btn.textContent = "🧹 正在清理...";
  mirrorBlackScreen(
    "agent-body hooks read-ledger --cross-session --prune-stale --json",
    null,
    { cross_session: true, prune_stale: true }
  );
  try {
    const out = await apiPost("/api/v1/hooks/read-ledger/cross-session/prune", { dry_run: false });
    const rbr = out?.removed_by_reason || {};
    showToast(
      `已清理 ${out?.removed_entries ?? 0} 条失效摘要（变更 ${rbr.modified_on_disk ?? 0} / 缺失 ${rbr.missing_on_disk ?? 0} / 过期 ${rbr.ttl_expired ?? 0}），保留 ${out?.remaining_entries ?? 0} 条新鲜摘要`,
      false
    );
    await loadCrossSessionDigests();
  } catch (e) {
    showToast(`清理失效摘要失败: ${e.message}`, true);
    syncPruneStaleButton();
  }
}

function filterCrossSessionByStatus(nextStatus) {
  const sel = document.getElementById("hooks-csd-status");
  if (!sel) return;
  sel.value = (sel.value === nextStatus && nextStatus !== "all") ? "all" : nextStatus;
  loadCrossSessionDigests();
}
window.filterCrossSessionByStatus = filterCrossSessionByStatus;

function renderCrossDigestStatusBadge(st) {
  const val = String(st || "stale");
  if (val === "fresh") {
    return '<span class="badge badge-ok">fresh</span>';
  }
  if (val === "modified_on_disk") {
    return '<span class="badge badge-warn" title="文件物理指纹 (mtime/size/hash64) 已变更">modified_on_disk</span>';
  }
  if (val === "missing_on_disk") {
    return '<span class="badge badge-err" title="源文件已从磁盘删除或不可访问">missing_on_disk</span>';
  }
  if (val === "ttl_expired") {
    return '<span class="badge" title="超过 72h 跨会话摘要缓存 TTL">ttl_expired</span>';
  }
  return `<span class="badge badge-warn">${esc(val)}</span>`;
}

async function loadCrossSessionDigests() {
  const box = document.getElementById("hooks-cross-digests-box");
  if (!box) return;
  const client = document.getElementById("hooks-csd-client")?.value || "all";
  const status = document.getElementById("hooks-csd-status")?.value || "all";
  const workspace = document.getElementById("hooks-csd-workspace")?.value?.trim() || "";
  const qs = new URLSearchParams({ limit: "100" });
  if (client && client !== "all") qs.set("client", client);
  if (status && status !== "all") qs.set("status", status);
  if (workspace) qs.set("workspace", workspace);
  box.innerHTML = '<div class="muted-text">正在只读巡检多客户端共享摘要缓存...</div>';
  mirrorBlackScreen(
    "agent-body hooks read-ledger --cross-session --json",
    null,
    { cross_session: true, client, status, workspace }
  );
  try {
    const res = await apiGet(`/api/v1/hooks/read-ledger/cross-session?${qs.toString()}`);
    const byWs = Array.isArray(res.by_workspace) ? res.by_workspace : [];
    const byClient = Array.isArray(res.by_client) ? res.by_client : [];
    const entries = Array.isArray(res.entries) ? res.entries : [];
    const maxEntries = Number(res.max_entries ?? 256);
    const ttlHours = Math.round(Number(res.ttl_secs ?? 259200) / 3600);
    const filteredCount = res.filtered_entries ?? entries.length;
    const staleCount = Number(res.stale_entries ?? 0);
    const sbr = res.stale_by_reason || {};
    const modCnt = Number(sbr.modified_on_disk ?? 0);
    const missCnt = Number(sbr.missing_on_disk ?? 0);
    const ttlCnt = Number(sbr.ttl_expired ?? 0);
    syncPruneStaleButton(staleCount);
    const tokenHint = !getStoredAuthToken() && staleCount > 0
      ? " ｜ 💡 配置右上角 🔑 Token 后可清理已失效条目"
      : "";
    const activeBorder = (target) => status === target
      ? "outline:2px solid var(--accent, #3b82f6);outline-offset:1px;"
      : "";
    const reasonBadgesHtml = `
      <div id="hooks-csd-reason-badges" class="inline-bar mt-8" style="flex-wrap:wrap;gap:6px;align-items:center;">
        <span class="muted-text" style="font-size:12px;">失效原因分类：</span>
        <button type="button" class="badge csd-filter-btn ${modCnt > 0 ? "badge-warn" : ""}" data-csd-status="modified_on_disk" style="cursor:pointer;border:none;${activeBorder("modified_on_disk")}" title="点击快捷筛选磁盘已变更条目">📝 磁盘变更 modified_on_disk: ${esc(String(modCnt))}</button>
        <button type="button" class="badge csd-filter-btn ${missCnt > 0 ? "badge-err" : ""}" data-csd-status="missing_on_disk" style="cursor:pointer;border:none;${activeBorder("missing_on_disk")}" title="点击快捷筛选磁盘已删除条目">🗑️ 文件缺失 missing_on_disk: ${esc(String(missCnt))}</button>
        <button type="button" class="badge csd-filter-btn" data-csd-status="ttl_expired" style="cursor:pointer;border:none;${activeBorder("ttl_expired")}" title="点击快捷筛选超过 72h TTL 条目">⏳ TTL 过期 ttl_expired: ${esc(String(ttlCnt))}</button>
        ${status !== "all" ? '<button type="button" class="badge badge-ok csd-filter-btn" data-csd-status="all" style="cursor:pointer;border:none;" title="重置状态筛选">↺ 显示全部 (all)</button>' : ""}
      </div>
    `;

    const wsRows = byWs.length
      ? byWs.map((w) => {
          const clients = Array.isArray(w.observed_clients) && w.observed_clients.length
            ? w.observed_clients.join(", ")
            : "-";
          const wStale = Number(w.stale_entries ?? 0);
          const wsbr = w.stale_by_reason || {};
          const wsReasonDetail = wStale > 0
            ? `<div class="muted-text" style="font-size:10.5px;">变${esc(String(wsbr.modified_on_disk ?? 0))}/缺${esc(String(wsbr.missing_on_disk ?? 0))}/过${esc(String(wsbr.ttl_expired ?? 0))}</div>`
            : "";
          const wsReasonTitle = `变更=${wsbr.modified_on_disk ?? 0}, 缺失=${wsbr.missing_on_disk ?? 0}, 过期=${wsbr.ttl_expired ?? 0}`;
          return `<tr>
            <td style="max-width:240px;overflow:hidden;text-overflow:ellipsis;white-space:nowrap;" title="${esc(String(w.workspace_root || "-"))}">${esc(String(w.workspace_root || "-"))}</td>
            <td title="${esc(wsReasonTitle)}">${esc(String(w.total_entries ?? 0))} (${esc(String(w.fresh_entries ?? 0))}/${esc(String(wStale))})${wsReasonDetail}</td>
            <td class="c-cyan">${esc(String(w.multi_client_shared_entries ?? 0))}</td>
            <td>${esc(String(w.reuse_hits ?? 0))} (${esc(String(w.cross_client_reuse_hits ?? 0))})</td>
            <td class="c-green">${esc(fmtHookBytes(w.net_saved_bytes ?? 0))}</td>
            <td>${esc(clients)}</td>
          </tr>`;
        }).join("")
      : '<tr><td colspan="6" class="empty">暂无工作区摘要缓存记录</td></tr>';

    const clRows = byClient.length
      ? byClient.map((c) => `<tr>
          <td><strong>${esc(String(c.client || "-"))}</strong></td>
          <td>${esc(String(c.participating_entries ?? 0))}</td>
          <td>${esc(String(c.last_writer_entries ?? 0))}</td>
          <td class="c-cyan">${esc(String(c.reuse_hits_attributed ?? 0))} 次</td>
        </tr>`).join("")
      : '<tr><td colspan="4" class="empty">暂无客户端归因记录</td></tr>';

    const entryRows = entries.length
      ? entries.map((e) => {
          const stBadge = renderCrossDigestStatusBadge(e.freshness_status);
          const clients = Array.isArray(e.observed_clients) && e.observed_clients.length
            ? e.observed_clients.join(", ")
            : (e.last_client || "-");
          return `<tr>
            <td>${stBadge}</td>
            <td style="max-width:260px;overflow:hidden;text-overflow:ellipsis;white-space:nowrap;" title="${esc(String(e.path || "-"))}"><strong>${esc(String(e.path || "-").split("/").pop() || e.path)}</strong><div class="muted-text" style="font-size:11px;">${esc(String(e.workspace_root || "-"))}</div></td>
            <td>${esc(String(e.language || "-"))} / ${esc(String(e.total_lines ?? 0))}L / ${esc(fmtHookBytes(e.size ?? 0))}</td>
            <td>L1~${esc(String(e.head_end_line ?? 0))}</td>
            <td>${esc(clients)}</td>
            <td>${esc(String(e.reuse_hits ?? 0))} (${esc(String(e.cross_client_reuse_hits ?? 0))})</td>
            <td class="c-green">${esc(fmtHookBytes(e.cumulative_net_saved_bytes ?? 0))}</td>
          </tr>`;
        }).join("")
      : "";

    box.innerHTML = `
      <div class="summary-kpi-row">
        <div class="summary-kpi"><span class="sk-label">缓存容量水位</span><span class="sk-val">${esc(String(res.total_entries ?? 0))} / ${esc(String(maxEntries))}</span></div>
        <div class="summary-kpi"><span class="sk-label">新鲜 / 失效条目</span><span class="sk-val">${esc(String(res.fresh_entries ?? 0))} / ${esc(String(res.stale_entries ?? 0))}</span></div>
        <div class="summary-kpi"><span class="sk-label">多客户端共享文件</span><span class="sk-val c-cyan">${esc(String(res.multi_client_shared_entries ?? 0))}</span></div>
        <div class="summary-kpi"><span class="sk-label">累计复用命中</span><span class="sk-val">${esc(String(res.total_reuse_hits ?? 0))} 次</span></div>
        <div class="summary-kpi"><span class="sk-label">跨客户端复用命中</span><span class="sk-val c-purple">${esc(String(res.cross_client_reuse_hits ?? 0))} 次</span></div>
        <div class="summary-kpi"><span class="sk-label">累计净省字节</span><span class="sk-val c-green">${esc(fmtHookBytes(res.total_net_saved_bytes ?? 0))}</span></div>
      </div>
      ${reasonBadgesHtml}
      <div class="muted-text mt-8" style="font-size:12px;">
        索引: ${esc(String(res.index_path || "-"))} ｜ TTL: ${esc(String(ttlHours))}h ｜ 筛选命中: ${esc(String(filteredCount))} 条${esc(tokenHint)}
      </div>
      <div class="grid-2 mt-12">
        <div>
          <div class="muted-text" style="font-size:12px;margin-bottom:4px;"><strong>按共享工作区聚合</strong></div>
          <div style="overflow-x:auto;"><table class="data-table"><thead><tr><th>工作区</th><th>条目(新/旧)</th><th>多端共享</th><th>复用(跨端)</th><th>净省</th><th>客户端</th></tr></thead><tbody>${wsRows}</tbody></table></div>
        </div>
        <div>
          <div class="muted-text" style="font-size:12px;margin-bottom:4px;"><strong>按客户端参与归因</strong></div>
          <div style="overflow-x:auto;"><table class="data-table"><thead><tr><th>客户端</th><th>参与共享条目</th><th>最后写入</th><th>归因复用命中</th></tr></thead><tbody>${clRows}</tbody></table></div>
        </div>
      </div>
      ${entryRows
        ? `<div class="mt-12" style="overflow-x:auto;"><table class="data-table"><thead><tr><th>状态</th><th>文件 / 工作区</th><th>语言 / 行数 / 体积</th><th>首屏收敛</th><th>客户端</th><th>命中(跨端)</th><th>累计净省</th></tr></thead><tbody>${entryRows}</tbody></table></div>`
        : '<div class="empty mt-12">当前筛选条件下暂无跨会话摘要缓存条目；任意已接入 Hook 的客户端读取 ≥6KB 文本文件后将自动预热。</div>'}
      ${rawJsonDrawer(res, "查看 Cross-Session Digest 缓存快照 JSON")}
    `;
    box.querySelectorAll(".csd-filter-btn").forEach((btn) => {
      btn.addEventListener("click", () => filterCrossSessionByStatus(btn.dataset.csdStatus || "all"));
    });
  } catch (e) {
    box.innerHTML = `<div class="empty">加载跨会话摘要缓存统计失败: ${esc(e.message)}</div>`;
  }
}

/* ─── Sovereign Ledger (象限 B × C 跨大脑主权效能与护城河账本) ────── */
async function runSovereignLedger() {
  const box = document.getElementById("hooks-sovereign-ledger-box");
  if (!box) return;
  const client = document.getElementById("hooks-sl-client")?.value || "all";
  const latestRaw = Number(document.getElementById("hooks-sl-latest")?.value || "12");
  const latest = Number.isFinite(latestRaw) ? Math.max(1, Math.min(30, latestRaw)) : 12;
  const qs = new URLSearchParams({ latest: String(latest) });
  if (client && client !== "all") qs.set("client", client);
  box.innerHTML = '<div class="muted-text">正在聚合跨大脑主权效能与护城河账本...</div>';
  mirrorBlackScreen(
    `agent-body hooks token-audit --sovereign --client ${client} --latest ${latest}`,
    "body_state",
    { action: "sovereign_ledger", client, latest }
  );
  try {
    const res = await apiGet(`/api/v1/body/sovereign-ledger?${qs.toString()}`);
    const qb = res.quadrant_b_vendor_conflict || {};
    const qc = res.quadrant_c_hard_limits || {};
    const rows = Array.isArray(res.per_brain) ? res.per_brain : [];
    const insights = Array.isArray(res.insights) ? res.insights : [];
    const detectedCnt = Array.isArray(qb.brains_detected) ? qb.brains_detected.length : 0;
    const enforcedCnt = Array.isArray(qb.brains_enforced) ? qb.brains_enforced.length : 0;
    const graphLabel = qc.storage_attached
      ? `${qc.fact_nodes_count ?? 0} / ${qc.fact_edges_count ?? 0}`
      : "-";
    const handoffLabel = qc.storage_attached
      ? `${qc.cross_brain_handoff_count ?? 0} / ${qc.checkpoint_count ?? 0}`
      : "-";
    const tableRows = rows.length
      ? rows.map((r) => {
          const deny = (Number(r.read_ledger_hook_denies) || 0) + (Number(r.token_guard_denies) || 0);
          const isEnforced = r.control_plane_status === "active_enforced";
          const ctrlBadge = isEnforced
            ? '<span class="badge badge-ok">enforced</span>'
            : '<span class="badge">log_only</span>';
          return `<tr>
            <td><strong>${esc(String(r.brain_client || "-"))}</strong></td>
            <td>${esc(String(r.sessions ?? 0))}</td>
            <td>${esc(String(r.planner_turns ?? 0))}</td>
            <td>${esc(String(r.total_input_tokens ?? 0))}</td>
            <td>${esc(String(r.total_cache_creation_tokens ?? 0))}</td>
            <td>${esc(String(r.total_cache_read_tokens ?? 0))}</td>
            <td>${esc(Number(r.avg_cache_hit_pct ?? 0).toFixed(1))}%</td>
            <td>${esc(Number(r.effective_input_cost_units ?? 0).toFixed(1))}</td>
            <td>${esc(String(r.total_distill_saved_bytes ?? 0))} B</td>
            <td>${esc(String(deny))}</td>
            <td>${ctrlBadge}</td>
          </tr>`;
        }).join("")
      : '<tr><td colspan="11" class="empty">暂未扫描到三大脑 transcript 日志</td></tr>';
    const insightItems = insights.length
      ? `<ul class="mt-8" style="padding-left:18px;font-size:12.5px;line-height:1.55;">${insights.map((s) => `<li>${esc(String(s))}</li>`).join("")}</ul>`
      : "";
    box.innerHTML = `
      <div style="font-size:12.5px;padding:6px 10px;border-radius:6px;background:var(--bg-elev,rgba(125,140,145,0.08));margin-bottom:8px;">
        <strong>价值公式：</strong>${esc(String(res.value_formula || "-"))}
      </div>
      <div class="summary-kpi-row">
        <div class="summary-kpi"><span class="sk-label">采样会话数</span><span class="sk-val">${esc(String(res.scanned_sessions ?? 0))}</span></div>
        <div class="summary-kpi"><span class="sk-label">已观测 / 已实装大脑</span><span class="sk-val">${esc(`${detectedCnt} / ${enforcedCnt}`)}</span></div>
        <div class="summary-kpi"><span class="sk-label">精确事实节点 / 边</span><span class="sk-val">${esc(graphLabel)}</span></div>
        <div class="summary-kpi"><span class="sk-label">24h OUT_OF_AGENT</span><span class="sk-val">${esc(String(qc.storage_attached ? (qc.audit_24h_out_of_agent ?? 0) : "-"))}</span></div>
        <div class="summary-kpi"><span class="sk-label">跨大脑接力闭环 / 胶囊</span><span class="sk-val">${esc(handoffLabel)}</span></div>
        <div class="summary-kpi"><span class="sk-label">SKILL 常驻泄漏税</span><span class="sk-val c-warn">~${esc(String(qb.skill_leaked_description_tokens ?? 0))} tok/轮</span></div>
      </div>
      <div class="mt-8" style="overflow-x:auto;">
        <table class="data-table">
          <thead>
            <tr>
              <th>BRAIN</th><th>SESS</th><th>TURNS</th><th>IN_TOK</th><th>CACHE_WR</th><th>CACHE_RD</th>
              <th>HIT%</th><th>EFF_UNITS</th><th>DISTILL_SV</th><th>DENY</th><th>CTRL</th>
            </tr>
          </thead>
          <tbody>${tableRows}</tbody>
        </table>
      </div>
      ${insightItems}
      <div class="muted-text mt-8" style="font-size:11.5px;">${esc(String(res.honest_notice || ""))}</div>
      ${rawJsonDrawer(res, "查看 Sovereign Ledger 明细 JSON")}
    `;
  } catch (e) {
    box.innerHTML = `<div class="empty">Sovereign Ledger 查询失败: ${esc(e.message)}</div>`;
  }
}

