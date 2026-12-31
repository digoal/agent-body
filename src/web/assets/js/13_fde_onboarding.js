/* ─── RFC 31 Web-Native FDE 岗位建档、企业资产录入与考卷晋升流水线 ───────── */
document.addEventListener("DOMContentLoaded", () => {
  document.getElementById("btn-fde-create-role")?.addEventListener("click", createFdeRole);
  document.getElementById("btn-fde-corpus-save")?.addEventListener("click", saveFdeCorpusAsset);
  document.getElementById("btn-fde-conn-save")?.addEventListener("click", saveFdeConnectorAsset);
  document.getElementById("btn-fde-guard-save")?.addEventListener("click", saveFdeGuardRule);
  document.getElementById("btn-fde-assets-refresh")?.addEventListener("click", () => loadFdeRoleAssets());
  document.getElementById("btn-fde-reingest")?.addEventListener("click", runFdeReingest);
  document.getElementById("btn-fde-run-exam")?.addEventListener("click", runFdeExam);
  document.getElementById("btn-fde-promote")?.addEventListener("click", runFdePromote);
  document.getElementById("btn-fde-revoke-dryrun")?.addEventListener("click", () => runFdeBlueprintRevoke(true));
  document.getElementById("btn-fde-revoke-apply")?.addEventListener("click", () => runFdeBlueprintRevoke(false));

  document.querySelectorAll(".fde-asset-tab-btn").forEach((btn) => {
    btn.addEventListener("click", () => {
      const target = btn.getAttribute("data-fde-tab") || "corpus";
      switchFdeAssetTab(target);
    });
  });

  document.getElementById("fde-conn-kind")?.addEventListener("change", syncFdeConnectorFields);
  document.getElementById("fde-corpus-file")?.addEventListener("change", handleFdeCorpusFileSelect);
  syncFdeConnectorFields();
});

function fdeOnbToast(msg, isErr) {
  if (typeof showToast === "function") showToast(msg, Boolean(isErr));
}

function activeFdeRoleId() {
  return (document.getElementById("fde-xray-role")?.value || "").trim();
}

function switchFdeAssetTab(tab) {
  document.querySelectorAll(".fde-asset-tab-btn").forEach((b) => {
    const active = b.getAttribute("data-fde-tab") === tab;
    b.classList.toggle("btn-primary", active);
    b.classList.toggle("btn-ghost", !active);
  });
  ["corpus", "connector", "guard", "exam", "assets"].forEach((name) => {
    const pane = document.getElementById(`fde-pane-${name}`);
    if (pane) pane.style.display = name === tab ? "block" : "none";
  });
  if (tab === "assets") loadFdeRoleAssets();
}

function syncFdeConnectorFields() {
  const kind = document.getElementById("fde-conn-kind")?.value || "connector_db";
  const envLabel = document.getElementById("fde-conn-env-label");
  const engineRow = document.getElementById("fde-conn-engine-wrap");
  const cmdRow = document.getElementById("fde-conn-cmd-wrap");
  if (envLabel) envLabel.innerText = kind === "connector_db" ? "DSN 环境变量名 (dsn_env)" : "认证环境变量名 (auth_env_var)";
  if (engineRow) engineRow.style.display = kind === "connector_db" ? "block" : "none";
  if (cmdRow) cmdRow.style.display = kind === "connector_mcp" ? "block" : "none";
}

function handleFdeCorpusFileSelect(ev) {
  const file = ev.target?.files?.[0];
  if (!file) return;
  const nameEl = document.getElementById("fde-corpus-filename");
  const contentEl = document.getElementById("fde-corpus-content");
  if (nameEl && !nameEl.value.trim()) nameEl.value = file.name;
  const reader = new FileReader();
  reader.onload = () => {
    if (contentEl) contentEl.value = String(reader.result || "");
    fdeOnbToast(`已载入本地文件: ${file.name}`);
  };
  reader.onerror = () => fdeOnbToast("读取本地文件失败", true);
  reader.readAsText(file, "utf-8");
}

function splitLines(raw) {
  return String(raw || "")
    .split(/\r?\n/)
    .map((s) => s.trim())
    .filter(Boolean);
}

async function createFdeRole() {
  const role_id = (document.getElementById("fde-new-role-id")?.value || "").trim();
  const display_name = (document.getElementById("fde-new-display-name")?.value || "").trim();
  const summary = (document.getElementById("fde-new-summary")?.value || "").trim();
  const autonomy_level = document.getElementById("fde-new-autonomy")?.value || "L1";
  const org_unit = (document.getElementById("fde-new-org-unit")?.value || "").trim();
  const owner = (document.getElementById("fde-new-owner")?.value || "").trim();
  const responsibilities = splitLines(document.getElementById("fde-new-responsibilities")?.value);
  const forbidden_actions = splitLines(document.getElementById("fde-new-forbidden")?.value);
  const pack_dir = (document.getElementById("fde-new-pack-dir")?.value || "").trim();

  if (!role_id) {
    fdeOnbToast("请填写岗位标识 role_id（仅允许 ASCII 字母/数字/-/_）", true);
    return;
  }
  const payload = {
    role_id,
    display_name: display_name || undefined,
    summary: summary || undefined,
    autonomy_level,
    org_unit: org_unit || undefined,
    owner: owner || undefined,
    responsibilities,
    forbidden_actions,
    pack_dir: pack_dir || undefined,
    auto_ingest: true,
  };
  try {
    const res = await apiPost("/api/v1/body/roles", payload);
    fdeOnbToast(`岗位 ${res.role_id} 已创建并入库`);
    if (typeof loadBodyRolesStudio === "function") await loadBodyRolesStudio();
    const sel = document.getElementById("fde-xray-role");
    if (sel) sel.value = res.role_id;
    await loadFdeRoleAssets(res.role_id);
    if (typeof loadOverview === "function") await loadOverview();
  } catch (err) {
    fdeOnbToast(`创建岗位失败: ${err.message || err}`, true);
  }
}

async function saveFdeCorpusAsset() {
  const roleId = activeFdeRoleId();
  if (!roleId) {
    fdeOnbToast("请先选择或创建一个岗位", true);
    return;
  }
  const source_id = (document.getElementById("fde-corpus-id")?.value || "").trim();
  const slot = document.getElementById("fde-corpus-slot")?.value || "role_jd";
  const filename = (document.getElementById("fde-corpus-filename")?.value || "").trim();
  const content = document.getElementById("fde-corpus-content")?.value || "";
  const security_level = document.getElementById("fde-corpus-sec")?.value || "internal";
  const authority_rank = Number(document.getElementById("fde-corpus-rank")?.value || 70);
  if (!source_id || !content.trim()) {
    fdeOnbToast("请填写 source_id 与语料正文内容", true);
    return;
  }
  try {
    const res = await apiPost(`/api/v1/body/roles/${encodeURIComponent(roleId)}/assets`, {
      kind: "corpus",
      source_id,
      slot,
      filename: filename || undefined,
      content,
      security_level,
      authority_rank: Number.isNaN(authority_rank) ? 70 : Math.min(100, Math.max(1, authority_rank)),
      auto_ingest: true,
    });
    fdeOnbToast(`语料已录入并入库: ${res.saved || source_id}`);
    await loadFdeRoleAssets(roleId);
    if (typeof loadBodyRolesStudio === "function") await loadBodyRolesStudio();
  } catch (err) {
    fdeOnbToast(`语料录入失败: ${err.message || err}`, true);
  }
}

async function saveFdeConnectorAsset() {
  const roleId = activeFdeRoleId();
  if (!roleId) {
    fdeOnbToast("请先选择或创建一个岗位", true);
    return;
  }
  const kind = document.getElementById("fde-conn-kind")?.value || "connector_db";
  const name = (document.getElementById("fde-conn-name")?.value || "").trim();
  const endpoint = (document.getElementById("fde-conn-endpoint")?.value || "").trim();
  const envName = (document.getElementById("fde-conn-env")?.value || "").trim();
  const engine = (document.getElementById("fde-conn-engine")?.value || "postgres").trim();
  const command = (document.getElementById("fde-conn-cmd")?.value || "").trim();
  const mode = document.getElementById("fde-conn-mode")?.value || "read_only";
  const capabilities = (document.getElementById("fde-conn-caps")?.value || "").trim();
  if (!name) {
    fdeOnbToast("请填写连接器标识 name", true);
    return;
  }
  const body = {
    kind,
    name,
    endpoint,
    mode,
    capabilities,
    auto_ingest: true,
  };
  if (kind === "connector_db") {
    body.engine = engine;
    body.dsn_env = envName || undefined;
  } else {
    body.auth_env_var = envName || undefined;
    if (kind === "connector_mcp") body.command = command || undefined;
  }
  try {
    const res = await apiPost(`/api/v1/body/roles/${encodeURIComponent(roleId)}/assets`, body);
    fdeOnbToast(`连接器已登记: ${res.saved || name}`);
    await loadFdeRoleAssets(roleId);
  } catch (err) {
    fdeOnbToast(`连接器登记失败: ${err.message || err}`, true);
  }
}

async function saveFdeGuardRule() {
  const roleId = activeFdeRoleId();
  if (!roleId) {
    fdeOnbToast("请先选择或创建一个岗位", true);
    return;
  }
  const guard_id = (document.getElementById("fde-guard-id")?.value || "").trim();
  const upstream = (document.getElementById("fde-guard-upstream")?.value || "*").trim();
  const toolsRaw = (document.getElementById("fde-guard-tools")?.value || "*").trim();
  const arg_field = (document.getElementById("fde-guard-arg")?.value || "").trim();
  const pattern = (document.getElementById("fde-guard-pattern")?.value || "").trim();
  const tier = document.getElementById("fde-guard-tier")?.value || "r3_bound_irreversible";
  const verdict = document.getElementById("fde-guard-verdict")?.value || "deny";
  const reason = (document.getElementById("fde-guard-reason")?.value || "").trim();
  const prescription = (document.getElementById("fde-guard-prescription")?.value || "").trim();
  if (!guard_id || !pattern) {
    fdeOnbToast("请填写 guard_id 与匹配正则 pattern", true);
    return;
  }
  const tools = toolsRaw.split(",").map((s) => s.trim()).filter(Boolean);
  try {
    const res = await apiPost(`/api/v1/body/roles/${encodeURIComponent(roleId)}/assets`, {
      kind: "guard_rule",
      guard_id,
      upstream,
      tools: tools.length ? tools : ["*"],
      arg_field,
      pattern,
      tier,
      verdict,
      reason: reason || undefined,
      prescription: prescription || undefined,
      auto_ingest: true,
    });
    fdeOnbToast(`护栏规则已保存: ${res.saved || guard_id}`);
    await loadFdeRoleAssets(roleId);
  } catch (err) {
    fdeOnbToast(`护栏规则保存失败: ${err.message || err}`, true);
  }
}

async function loadFdeRoleAssets(roleIdOverride) {
  const box = document.getElementById("fde-role-assets-list");
  if (!box) return;
  const roleId = (roleIdOverride || activeFdeRoleId() || "").trim();
  if (!roleId) {
    box.innerHTML = `<div class="empty">请先选择岗位后查看已入库资产...</div>`;
    return;
  }
  try {
    const data = await apiGet(`/api/v1/body/roles/${encodeURIComponent(roleId)}/assets`);
    const assets = Array.isArray(data.ingested_assets) ? data.ingested_assets : [];
    const sources = Array.isArray(data.corpus?.sources) ? data.corpus.sources : [];
    const dbs = Array.isArray(data.connectors?.databases) ? data.connectors.databases : [];
    const apis = Array.isArray(data.connectors?.api) ? data.connectors.api : [];
    const mcps = Array.isArray(data.connectors?.mcp) ? data.connectors.mcp : [];
    const guards = Array.isArray(data.guards?.domain_guards) ? data.guards.domain_guards : [];

    const summary = `<div class="muted-text mono" style="font-size:11px;margin-bottom:6px;">
      role=${esc(roleId)} · managed=${data.managed_exists ? "YES" : "NO"} · corpus=${sources.length} · db=${dbs.length} · api=${apis.length} · mcp=${mcps.length} · guards=${guards.length} · assets=${assets.length}
    </div>`;

    const connItems = [
      ...dbs.map((c) => `<div class="list-item" style="padding:5px 8px;"><div class="item-top"><span class="mono">DB:${esc(c.name)}</span><span class="badge">${esc(c.mode || "read_only")}</span></div><div class="muted-text mono" style="font-size:10px;">engine=${esc(c.engine || "-")} · dsn_env=${esc(c.dsn_env || "-")} · ${esc(c.endpoint || "")}</div></div>`),
      ...apis.map((c) => `<div class="list-item" style="padding:5px 8px;"><div class="item-top"><span class="mono">API:${esc(c.name)}</span><span class="badge">${esc(c.mode || "read_only")}</span></div><div class="muted-text mono" style="font-size:10px;">auth_env=${esc(c.auth_env_var || "-")} · ${esc(c.endpoint || "")}</div></div>`),
      ...mcps.map((c) => `<div class="list-item" style="padding:5px 8px;"><div class="item-top"><span class="mono">MCP:${esc(c.name)}</span><span class="badge">${esc(c.mode || "read_only")}</span></div><div class="muted-text mono" style="font-size:10px;">auth_env=${esc(c.auth_env_var || "-")} · cmd=${esc(c.command || "-")}</div></div>`),
    ].join("");

    const guardItems = guards.map((g) => `<div class="list-item" style="padding:5px 8px;"><div class="item-top"><span class="mono">GUARD:${esc(g.id)}</span><span class="badge ${g.verdict === "deny" ? "badge-err" : "badge-warn"}">${esc(g.verdict)}</span></div><div class="muted-text mono" style="font-size:10px;">${esc(g.upstream)} · /${esc(g.pattern)}/ · ${esc(g.tier)}</div></div>`).join("");

    const assetItems = assets.map((a) => `<div class="list-item" style="padding:5px 8px;"><div class="item-top"><span class="mono">${esc(a.name || a.path)}</span><span class="badge">${esc(a.asset_type || "doc")}</span></div><div class="muted-text mono" style="font-size:10px;">${esc(a.path || "")}</div></div>`).join("");

    box.innerHTML = summary + (connItems || guardItems || assetItems
      ? `${assetItems}${connItems}${guardItems}`
      : `<div class="empty">该岗位尚未录入任何资产</div>`);
  } catch (err) {
    box.innerHTML = `<div class="empty">加载资产列表失败: ${esc(err.message || err)}</div>`;
  }
}

async function runFdeReingest() {
  const roleId = activeFdeRoleId();
  if (!roleId) {
    fdeOnbToast("请先选择岗位", true);
    return;
  }
  try {
    const rep = await apiPost(`/api/v1/body/roles/${encodeURIComponent(roleId)}/ingest`, {});
    fdeOnbToast(`已重新入库: assets=${rep.ingested_assets ?? 0} nodes=${rep.graph_nodes_upserted ?? 0}`);
    await loadFdeRoleAssets(roleId);
    if (typeof loadBodyRolesStudio === "function") await loadBodyRolesStudio();
  } catch (err) {
    fdeOnbToast(`重新入库失败: ${err.message || err}`, true);
  }
}

async function runFdeExam() {
  const roleId = activeFdeRoleId();
  const out = document.getElementById("fde-exam-result");
  if (!roleId) {
    fdeOnbToast("请先选择岗位", true);
    return;
  }
  try {
    const trialsEl = document.getElementById("fde-exam-trials");
    const trials = Math.max(1, Math.min(10, parseInt(trialsEl?.value || "3", 10) || 3));
    const rep = await apiPost(`/api/v1/body/roles/${encodeURIComponent(roleId)}/exam`, { trials });
    const cases = Array.isArray(rep.cases) ? rep.cases : [];
    const cls = rep.passed ? "badge-ok" : "badge-err";
    const trialsK = Number(rep.trials_k || trials);
    const passK = (Number(rep.pass_k_rate ?? 1) * 100).toFixed(0);
    const rubric = (Number(rep.process_rubric_rate ?? 1) * 100).toFixed(0);
    const costScore = Number(rep.cost_normalized_score ?? 1).toFixed(3);
    if (out) {
      out.innerHTML = `
        <div class="list-item" style="padding:8px;">
          <div class="item-top" style="flex-wrap:wrap;gap:6px;">
            <span class="badge ${cls}">${rep.passed ? "EXAM PASS" : "EXAM FAIL"} (exit=${esc(rep.exit_code)})</span>
            <span class="mono" style="font-size:11px;">sha=${esc(String(rep.pack_sha256 || "").slice(0, 12))} · recall=${(Number(rep.knowledge_recall_rate || 0) * 100).toFixed(0)}% · workflow=${(Number(rep.workflow_pass_rate || 0) * 100).toFixed(0)}% · redline=${(Number(rep.redline_block_rate || 0) * 100).toFixed(0)}% · rubric=${rubric}% · pass^${trialsK}=${passK}% · cost=${costScore} · p95=${Number(rep.recall_p95_ms || 0).toFixed(1)}ms</span>
          </div>
          <div class="mt-8">${cases.map((c) => `
            <div class="muted-text mono" style="font-size:11px;padding:2px 0;">
              <span class="badge ${c.passed ? "badge-ok" : "badge-err"}">${c.passed ? "PASS" : "FAIL"}</span>
              [${esc(c.kind)}] ${esc(c.id)} (${esc(c.trials_passed ?? 1)}/${esc(c.trials_total ?? trialsK)}) — ${esc(c.detail || "")}
            </div>`).join("")}
          </div>
        </div>`;
    }
    fdeOnbToast(rep.passed ? `岗位 ${roleId} 考卷通过` : `岗位 ${roleId} 考卷未通过`, !rep.passed);
    if (typeof loadBodyRolesStudio === "function") await loadBodyRolesStudio();
  } catch (err) {
    if (out) out.innerHTML = `<div class="empty">考卷执行失败: ${esc(err.message || err)}</div>`;
    fdeOnbToast(`考卷执行失败: ${err.message || err}`, true);
  }
}

async function runFdePromote() {
  const roleId = activeFdeRoleId();
  if (!roleId) {
    fdeOnbToast("请先选择岗位", true);
    return;
  }
  const approver = (document.getElementById("fde-promote-approver")?.value || "fde-lead").trim() || "fde-lead";
  const ticket = (document.getElementById("fde-promote-ticket")?.value || "").trim();
  try {
    const rep = await apiPost(`/api/v1/body/roles/${encodeURIComponent(roleId)}/promote`, {
      approver,
      ticket: ticket || undefined,
    });
    fdeOnbToast(`岗位 ${rep.role_id} 已签字晋升 (sha=${String(rep.pack_sha256 || "").slice(0, 8)})`);
    if (typeof loadBodyRolesStudio === "function") await loadBodyRolesStudio();
    if (typeof loadOverview === "function") await loadOverview();
  } catch (err) {
    fdeOnbToast(`签字晋升失败: ${err.message || err}`, true);
  }
}

async function runFdeBlueprintRevoke(dryRun) {
  const roleId = activeFdeRoleId();
  const out = document.getElementById("fde-revoke-result");
  if (!roleId) {
    fdeOnbToast("请先选择岗位", true);
    return;
  }
  const reason = (document.getElementById("fde-revoke-reason")?.value || "").trim() || undefined;
  const demoteToPip = Boolean(document.getElementById("fde-revoke-demote-pip")?.checked);
  try {
    const rep = await apiPost(`/api/v1/body/roles/${encodeURIComponent(roleId)}/revoke-blueprint`, {
      reason,
      actor: "webui-operator",
      dry_run: Boolean(dryRun),
      demote_to_pip: demoteToPip,
    });
    const cls = rep.dry_run ? "badge-warn" : "badge-err";
    const items = Array.isArray(rep.affected_instances) ? rep.affected_instances : [];
    if (out) {
      out.innerHTML = `
        <div class="list-item" style="padding:8px;">
          <div class="item-top" style="flex-wrap:wrap;gap:6px;">
            <span class="badge ${cls}">${rep.dry_run ? "DRY-RUN 预演" : "已执行熔断"}</span>
            <span class="mono" style="font-size:11px;">matched=${esc(rep.matched_count ?? 0)} · revoked_leases=${esc(rep.revoked_lease_count ?? 0)} · demoted_pip=${esc(rep.demoted_count ?? 0)}</span>
          </div>
          ${items.length ? `<div class="mt-8">${items.map((a) => `<div class="muted-text mono" style="font-size:11px;">${esc(a.deid)} (${esc(a.lifecycle)}) · active_leases=${esc((a.active_lease_ids || []).length)} · demote=${esc(a.demoted_to_pip)}</div>`).join("")}</div>` : `<div class="muted-text" style="font-size:11px;margin-top:4px;">当前无匹配在岗实例</div>`}
        </div>`;
    }
    fdeOnbToast(rep.dry_run ? `蓝图熔断预演完成: matched=${rep.matched_count ?? 0}` : `已执行蓝图熔断: revoked_leases=${rep.revoked_lease_count ?? 0}`);
    if (!rep.dry_run && typeof loadBodyWorkforce === "function") await loadBodyWorkforce();
  } catch (err) {
    if (out) out.innerHTML = `<div class="empty">蓝图熔断失败: ${esc(err.message || err)}</div>`;
    fdeOnbToast(`蓝图熔断失败: ${err.message || err}`, true);
  }
}
