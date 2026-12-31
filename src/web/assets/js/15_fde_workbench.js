/* ─── RFC 39 Wave 3: FDE 5-Stage Delivery Workbench & Plugin Studio ───────── */
document.addEventListener("DOMContentLoaded", () => {
  document.getElementById("btn-fde-doctor-run")?.addEventListener("click", runFdeDoctor);
  document.getElementById("btn-fde-plugins-refresh")?.addEventListener("click", loadFdePlugins);
  document.getElementById("btn-fde-plugin-run")?.addEventListener("click", runFdeSelectedPlugin);
  document.getElementById("btn-fde-diff-run")?.addEventListener("click", runFdeDiff);
  document.getElementById("btn-fde-exam-case-save")?.addEventListener("click", saveFdeExamCase);
  document.getElementById("btn-fde-export-sanitize")?.addEventListener("click", runFdeSanitizedExport);
  document.getElementById("btn-fde-clone-run")?.addEventListener("click", runFdeClonePack);

  document.querySelectorAll(".fde-stage-jump-btn").forEach((btn) => {
    btn.addEventListener("click", () => {
      const targetId = btn.getAttribute("data-stage-target") || "";
      const target = targetId ? document.getElementById(targetId) : null;
      if (target) target.scrollIntoView({ behavior: "smooth", block: "start" });
    });
  });

  document.getElementById("fde-xray-role")?.addEventListener("change", () => {
    refreshFdeReadinessBar();
  });
  document.getElementById("btn-fde-roles-refresh")?.addEventListener("click", () => {
    refreshFdeReadinessBar();
    loadFdePlugins();
  });
});

function wbToast(msg, isErr) {
  if (typeof showToast === "function") showToast(msg, Boolean(isErr));
}

function wbActiveRoleId() {
  return (document.getElementById("fde-xray-role")?.value || "").trim();
}

function setWbBadge(id, text, cls) {
  const el = document.getElementById(id);
  if (!el) return;
  el.innerText = text;
  el.className = `badge ${cls || ""}`.trim();
}

async function refreshFdeReadinessBar() {
  const rid = wbActiveRoleId();
  if (!rid) {
    setWbBadge("fde-rb-contracts", "5契约: 未选岗位", "");
    setWbBadge("fde-rb-doctor", "连接器体检: -", "");
    setWbBadge("fde-rb-exam", "考卷pass^k: -", "");
    setWbBadge("fde-rb-conflicts", "待审冲突: 0", "");
    return;
  }
  try {
    const proj = await apiGet("/api/v1/body/roles");
    const role = (proj.roles || []).find((r) => r.role_id === rid);
    if (role) {
      const exam = role.last_exam;
      const examLabel = exam ? (exam.passed ? "考卷pass^k: PASS" : "考卷pass^k: FAIL") : "考卷pass^k: NONE";
      const examCls = exam ? (exam.passed ? "badge-ok" : "badge-err") : "badge-warn";
      setWbBadge("fde-rb-exam", examLabel, examCls);
      const pending = Number(role.superseded_count || 0);
      setWbBadge("fde-rb-conflicts", `待审冲突: ${pending}`, pending > 0 ? "badge-warn" : "badge-ok");
    }
  } catch (_) {
    // 保留现有徽章，避免瞬态抖动清空状态
  }
}

async function saveFdeExamCase() {
  const rid = wbActiveRoleId();
  if (!rid) {
    wbToast("请先选择或创建一个岗位", true);
    return;
  }
  const id = (document.getElementById("fde-exam-case-id")?.value || "").trim();
  const kind = (document.getElementById("fde-exam-case-kind")?.value || "knowledge_recall").trim();
  const description = (document.getElementById("fde-exam-case-desc")?.value || "").trim();
  const query = (document.getElementById("fde-exam-case-query")?.value || "").trim();
  const expect_verdict = (document.getElementById("fde-exam-case-verdict")?.value || "").trim();
  const mustIncludeRaw = (document.getElementById("fde-exam-case-terms")?.value || "").trim();
  const tool_name = (document.getElementById("fde-exam-case-tool")?.value || "").trim();

  if (!id) {
    wbToast("请填写考题 ID（仅允许 ASCII 字母/数字/-/_）", true);
    return;
  }
  const must_include_terms = mustIncludeRaw
    ? mustIncludeRaw.split(",").map((s) => s.trim()).filter(Boolean)
    : [];

  try {
    const res = await apiPost(`/api/v1/body/roles/${encodeURIComponent(rid)}/exam-cases`, {
      id,
      kind,
      description,
      query: query || undefined,
      expect_verdict: expect_verdict || undefined,
      tool_name: tool_name || undefined,
      must_include_terms,
    });
    const out = document.getElementById("fde-exam-case-result");
    if (out) {
      out.innerHTML = `<div class="muted-text mono" style="font-size:11px;">✅ exam.toml 已${esc(res.action === "updated" ? "更新" : "追加")}用例 <strong>${esc(res.case_id)}</strong> (${esc(res.kind)}) · 共 ${esc(res.total_cases)} 题</div>`;
    }
    wbToast(`考题 ${res.case_id} 已写入 exam.toml`);
  } catch (err) {
    wbToast(`写入考题失败: ${err.message || err}`, true);
  }
}

async function runFdeDoctor() {
  const rid = wbActiveRoleId();
  const box = document.getElementById("fde-doctor-result");
  if (!box) return;
  if (!rid) {
    box.innerHTML = `<div class="empty">请先选择一个岗位再执行体检</div>`;
    return;
  }
  const live = Boolean(document.getElementById("fde-doctor-live")?.checked);
  box.innerHTML = `<div class="empty">正在执行 5 契约与连接器活体体检...</div>`;
  try {
    const rep = await apiGet(`/api/v1/body/roles/${encodeURIComponent(rid)}/doctor?live=${live ? "true" : "false"}`);
    const ok = Boolean(rep.overall_ok);
    setWbBadge("fde-rb-contracts", `5契约: ${ok ? "OK" : "BLOCKED"}`, ok ? "badge-ok" : "badge-err");
    setWbBadge("fde-rb-doctor", `连接器体检: ${(rep.connector_checks || []).length}项`, ok ? "badge-ok" : "badge-warn");

    const blockers = (rep.blockers || []).map((b) => `<div style="color:var(--err-text,#b91c1c);font-size:12px;">⛔ ${esc(b)}</div>`).join("");
    const warnings = (rep.warnings || []).map((w) => `<div style="color:var(--warn-text,#b45309);font-size:12px;">⚠️ ${esc(w)}</div>`).join("");
    const unresolved = (rep.unresolved_placeholders || []).length
      ? `<div class="muted-text mono" style="font-size:11px;margin-top:4px;">未解析占位符: ${esc(rep.unresolved_placeholders.join(", "))}</div>`
      : "";
    const conns = (rep.connector_checks || []).map((c) => {
      const cls = c.secret_clean && c.env_present && c.policy_consistent && c.scheme_ok ? "badge-ok" : "badge-err";
      const tcp = c.tcp_checked ? `tcp=${c.tcp_reachable ? "OK" : "FAIL"}(${esc(c.tcp_latency_ms ?? "-")}ms)` : "tcp=skip";
      return `<div class="list-item"><div class="item-top"><span class="mono">${esc(c.kind)}/${esc(c.name)} (${esc(c.mode)})</span><span class="badge ${cls}">${esc(tcp)}</span></div><div class="muted-text mono" style="font-size:11px;">env=${esc(c.auth_env_var || "-")} present=${esc(c.env_present)} secret_clean=${esc(c.secret_clean)}</div></div>`;
    }).join("");
    box.innerHTML = `<div class="muted-text mono" style="font-size:11px;margin-bottom:6px;">
      sha=${esc((rep.pack_sha256 || "").slice(0, 12))} · overall=${ok ? "PASS" : "BLOCKED"} · blockers=${(rep.blockers || []).length} · warnings=${(rep.warnings || []).length}
    </div>${blockers}${warnings}${unresolved}${conns || `<div class="muted-text" style="font-size:11px;">无连接器条目</div>`}`;
  } catch (err) {
    setWbBadge("fde-rb-doctor", "连接器体检: ERR", "badge-err");
    box.innerHTML = `<div class="empty">体检失败: ${esc(err.message || err)}</div>`;
  }
}

async function loadFdePlugins() {
  const listBox = document.getElementById("fde-plugin-list");
  const select = document.getElementById("fde-plugin-select");
  if (!listBox) return;
  try {
    const res = await apiGet("/api/v1/body/fde-plugins");
    const plugins = res.plugins || [];
    if (select) {
      const prev = select.value;
      select.innerHTML = plugins.length
        ? plugins.map((p) => `<option value="${esc(p.id)}">${esc(p.id)} (${esc(p.kind)})</option>`).join("")
        : `<option value="">-- 无插件 --</option>`;
      if (prev && plugins.some((p) => p.id === prev)) select.value = prev;
    }
    if (!plugins.length) {
      listBox.innerHTML = `<div class="empty">插件目录暂无 <code>fde_plugin.toml</code> 插件（${esc(res.plugins_dir || "")}）</div>`;
      return;
    }
    listBox.innerHTML = plugins.map((p) => {
      const pinCls = p.pin_valid ? "badge-ok" : "badge-err";
      const pinTxt = p.pin_valid ? "SHA256钉扎✓" : "SHA256失配⛔";
      return `<div class="list-item"><div class="item-top" style="flex-wrap:wrap;gap:6px;">
        <span><strong>${esc(p.id)}</strong> <span class="badge">${esc(p.kind)}</span></span>
        <span class="badge ${pinCls}">${esc(pinTxt)}</span>
      </div><div class="muted-text" style="font-size:11px;margin-top:2px;">${esc(p.description || p.entrypoint)}</div></div>`;
    }).join("");
  } catch (err) {
    listBox.innerHTML = `<div class="empty">加载插件列表失败: ${esc(err.message || err)}</div>`;
  }
}

async function runFdeSelectedPlugin() {
  const pluginId = (document.getElementById("fde-plugin-select")?.value || "").trim();
  const paramsRaw = (document.getElementById("fde-plugin-params")?.value || "{}").trim();
  const out = document.getElementById("fde-plugin-result");
  if (!out) return;
  if (!pluginId) {
    out.innerHTML = `<div class="empty">请先刷新并选择一个插件</div>`;
    return;
  }
  let params = {};
  try {
    params = paramsRaw ? JSON.parse(paramsRaw) : {};
  } catch (err) {
    wbToast(`插件参数不是合法 JSON: ${err.message || err}`, true);
    return;
  }
  out.innerHTML = `<div class="empty">正在通过 fde_plugin.v1 安全沙盒运行 ${esc(pluginId)}...</div>`;
  try {
    const rep = await apiPost(`/api/v1/body/fde-plugins/${encodeURIComponent(pluginId)}/run`, {
      role_id: wbActiveRoleId() || "workbench",
      params,
      require_sha256_pin: true,
    });
    out.innerHTML = `<div class="muted-text mono" style="font-size:11px;">
      ✅ ${esc(rep.plugin_id || pluginId)} (${esc(rep.duration_ms || 0)}ms) · ${esc(rep.summary || "ok")} · corpus=${esc((rep.corpus_items || []).length)} · nodes=${esc((rep.fact_nodes || []).length)} · exams=${esc((rep.exam_cases || []).length)}
    </div>`;
    wbToast(`插件 ${pluginId} 执行成功`);
  } catch (err) {
    out.innerHTML = `<div class="empty" style="color:var(--err-text,#b91c1c);">⛔ 插件运行被拒/失败: ${esc(err.message || err)}</div>`;
  }
}

async function runFdeDiff() {
  const rid = wbActiveRoleId() || "workbench";
  const base_dir = (document.getElementById("fde-diff-base-dir")?.value || "").trim();
  const target_dir = (document.getElementById("fde-diff-target-dir")?.value || "").trim();
  const out = document.getElementById("fde-diff-result");
  if (!out) return;
  if (!base_dir) {
    wbToast("请填写基准版本目录 (base_dir)", true);
    return;
  }
  out.innerHTML = `<div class="empty">正在对比双版本岗位包契约...</div>`;
  try {
    const rep = await apiPost(`/api/v1/body/roles/${encodeURIComponent(rid)}/diff`, {
      base_dir,
      target_dir: target_dir || undefined,
    });
    const risks = (rep.breaking_risks || []).map((r) => `<div style="color:var(--err-text,#b91c1c);font-size:12px;">🚨 ${esc(r)}</div>`).join("");
    const line = (label, a, rm, m) =>
      `<div class="muted-text mono" style="font-size:11px;">${esc(label)}: +${(a || []).length} / -${(rm || []).length} / ~${(m || []).length}</div>`;
    out.innerHTML = `<div class="muted-text mono" style="font-size:11px;margin-bottom:4px;">
      changed=${esc(rep.changed)} · base=${esc((rep.base_sha256 || "").slice(0, 10))} → target=${esc((rep.target_sha256 || "").slice(0, 10))}
    </div>${line("corpus", rep.corpus_added, rep.corpus_removed, rep.corpus_modified)}${line("connectors", rep.connectors_added, rep.connectors_removed, rep.connectors_modified)}${line("guards", rep.guards_added, rep.guards_removed, rep.guards_modified)}${line("exam_cases", rep.exam_cases_added, rep.exam_cases_removed, rep.exam_cases_modified)}${risks || `<div class="muted-text" style="font-size:11px;margin-top:4px;">✅ 未检测到破坏性退化风险</div>`}`;
  } catch (err) {
    out.innerHTML = `<div class="empty">Diff 失败: ${esc(err.message || err)}</div>`;
  }
}

async function promoteFdeGap(roleId, gapKind, targetKey, patchKind) {
  try {
    const res = await apiPost(`/api/v1/body/roles/${encodeURIComponent(roleId)}/gap-promote`, {
      gap_kind: gapKind,
      target: targetKey,
      patch_kind: patchKind,
      note: "promoted_from_webui_gaps_box",
    });
    wbToast(`已回流为 ${patchKind}: ${res.artifact_id || ""}`);
  } catch (err) {
    wbToast(`盲区回流失败: ${err.message || err}`, true);
  }
}

async function runFdeSanitizedExport() {
  const rid = wbActiveRoleId();
  const out = document.getElementById("fde-clone-result");
  const out_dir = (document.getElementById("fde-clone-out-dir")?.value || "").trim();
  if (!rid) {
    wbToast("请先选择岗位", true);
    return;
  }
  if (!out_dir) {
    wbToast("请填写导出/克隆目标目录 (out_dir)", true);
    return;
  }
  try {
    const rep = await apiPost(`/api/v1/body/roles/${encodeURIComponent(rid)}/export`, {
      out_dir,
      sanitize: true,
      force: true,
    });
    if (out) {
      out.innerHTML = `<div class="muted-text mono" style="font-size:11px;">✅ 去敏导出完成: ${esc(rep.out_dir)} · files=${esc((rep.exported_files || []).length)} · sanitized_ok=${esc(rep.sanitized_ok)}</div>`;
    }
    wbToast("岗位包去敏导出完成");
  } catch (err) {
    if (out) out.innerHTML = `<div class="empty" style="color:var(--err-text,#b91c1c);">⛔ 导出失败: ${esc(err.message || err)}</div>`;
  }
}

async function runFdeClonePack() {
  const rid = wbActiveRoleId() || "cloned-role";
  const out = document.getElementById("fde-clone-result");
  const template_dir = (document.getElementById("fde-clone-template-dir")?.value || "").trim();
  const out_dir = (document.getElementById("fde-clone-out-dir")?.value || "").trim();
  const bindingsRaw = (document.getElementById("fde-clone-bindings")?.value || "{}").trim();
  if (!out_dir) {
    wbToast("请填写克隆输出目录 (out_dir)", true);
    return;
  }
  let bindings = {};
  try {
    bindings = bindingsRaw ? JSON.parse(bindingsRaw) : {};
  } catch (err) {
    wbToast(`bindings 不是合法 JSON: ${err.message || err}`, true);
    return;
  }
  try {
    const rep = await apiPost(`/api/v1/body/roles/${encodeURIComponent(rid)}/clone`, {
      template_dir: template_dir || undefined,
      out_dir,
      bindings,
    });
    if (out) {
      out.innerHTML = `<div class="muted-text mono" style="font-size:11px;">✅ 克隆成功: ${esc(rep.out_dir)} · files=${esc(rep.files_written)} · replaced=${esc(rep.placeholders_replaced)} · sha=${esc((rep.pack_sha256 || "").slice(0, 12))}</div>`;
    }
    wbToast("参数化克隆完成（零占位符残留）");
  } catch (err) {
    if (out) out.innerHTML = `<div class="empty" style="color:var(--err-text,#b91c1c);">⛔ 克隆阻断: ${esc(err.message || err)}</div>`;
  }
}
