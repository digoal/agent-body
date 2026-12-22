// 事实层面元数据手工录入工作台 (Assets / Multimodal Segments / Property Graph Nodes & Edges)
// 1:1:1 同源映射 MCP body_state(fact_*) & CLI `agent-body fact manual ...`

const FACT_MANUAL_ASSET_TYPES = [
  "script", "project", "document", "dataset", "config", "media", "directory", "other"
];
const FACT_MANUAL_MODALITIES = [
  "document", "image", "audio", "video", "code", "text", "table", "other"
];
const FACT_MANUAL_NODE_TYPES = [
  "service", "port", "project", "tool", "cron", "file",
  "authoritative_site", "section", "domain_term", "knowhow"
];
const FACT_MANUAL_RELATIONS = [
  "depends_on", "listens_on", "scheduled_by", "reads", "writes", "part_of",
  "calls", "contains", "uses_tool", "runs_as", "documented_by",
  "semantically_related", "mentions", "co_occurs_with", "causes",
  "mitigates", "contrasts_with", "applies_when", "supersedes"
];
const FACT_MANUAL_EVIDENCE_TIERS = [
  "L1_EXPLICIT", "L1_INTERVENTIONAL", "L2_STRUCTURAL", "L3_SEMANTIC",
  "L1_KNOWLEDGE", "L2_KNOWLEDGE_PMI", "L2_KNOWHOW"
];

function optsHtml(list, selected) {
  return list.map((v) =>
    `<option value="${esc(v)}"${v === selected ? " selected" : ""}>${esc(v)}</option>`
  ).join("");
}

function parseJsonObjectInput(raw, label) {
  const txt = (raw || "").trim();
  if (!txt) return {};
  const parsed = JSON.parse(txt);
  if (!parsed || typeof parsed !== "object" || Array.isArray(parsed)) {
    throw new Error(`${label} 必须是 JSON 对象`);
  }
  return parsed;
}

function parseCsvTagsInput(raw) {
  return (raw || "")
    .split(",")
    .map((s) => s.trim())
    .filter((s) => s.length > 0);
}

function setFmStatus(id, msg, isErr) {
  const el = document.getElementById(id);
  if (!el) return;
  el.textContent = msg;
  el.style.color = isErr ? "var(--danger, #b91c1c)" : "var(--ok, #15803d)";
}

function fmParseProps(raw) {
  if (!raw) return {};
  if (typeof raw === "object" && !Array.isArray(raw)) return raw;
  if (typeof raw === "string") {
    try {
      const parsed = JSON.parse(raw);
      return parsed && typeof parsed === "object" && !Array.isArray(parsed) ? parsed : {};
    } catch (_) {
      return {};
    }
  }
  return {};
}

function fmEpistemicBadge(props) {
  const status = typeof props.epistemic_status === "string" ? props.epistemic_status.trim() : "";
  const alpha = typeof props.evidence_alpha === "number" ? props.evidence_alpha.toFixed(2) : null;
  const beta = typeof props.evidence_beta === "number" ? props.evidence_beta.toFixed(2) : null;
  const hit = typeof props.hit_count === "number" ? props.hit_count : null;
  const miss = typeof props.miss_count === "number" ? props.miss_count : null;
  let badge = "";
  if (status === "verified") {
    badge = '<span class="badge badge-ok">✅ verified</span>';
  } else if (status === "quarantined") {
    badge = '<span class="badge badge-err">🚫 quarantined</span>';
  } else if (status === "corroborated") {
    badge = '<span class="badge badge-ok">✓ corroborated</span>';
  } else if (status) {
    badge = `<span class="badge">${esc(status)}</span>`;
  }
  const stats = [];
  if (alpha !== null && beta !== null) stats.push(`α=${alpha} β=${beta}`);
  if (hit !== null || miss !== null) stats.push(`hit=${hit ?? 0} miss=${miss ?? 0}`);
  if (!badge && !stats.length) return '<span class="muted-text" style="font-size:11px;">—</span>';
  return `${badge}${stats.length ? `<div class="mono muted-text" style="font-size:10px;margin-top:2px;">${esc(stats.join(" · "))}</div>` : ""}`;
}

function renderFactManualPanel(el) {
  if (!el.dataset.fmDelegated) {
    el.dataset.fmDelegated = "1";
    el.addEventListener("click", (ev) => {
      const btn = ev.target.closest("[data-fm-action]");
      if (!btn || !el.contains(btn)) return;
      const act = btn.dataset.fmAction;
      if (act === "delete-segment") {
        fmDeleteSegment(btn.dataset.path || "", btn.dataset.segId || "");
      } else if (act === "set-edge-src") {
        const sEl = document.getElementById("fm-edge-src");
        if (sEl) sEl.value = btn.dataset.nodeId || "";
      } else if (act === "set-edge-dst") {
        const dEl = document.getElementById("fm-edge-dst");
        if (dEl) dEl.value = btn.dataset.nodeId || "";
      } else if (act === "delete-node") {
        fmDeleteNode(btn.dataset.nodeId || "");
      } else if (act === "toggle-edge-history") {
        fmToggleEdgeHistory(Number(btn.dataset.idx));
      } else if (act === "feedback-edge") {
        fmSelectEdgeForFeedback(btn.dataset.src || "", btn.dataset.dst || "", btn.dataset.rel || "");
      } else if (act === "delete-edge") {
        fmDeleteEdge(btn.dataset.src || "", btn.dataset.dst || "", btn.dataset.rel || "");
      }
    });
  }
  el.innerHTML = `
    <div class="card mb-12">
      <div class="card-header">
        <h3>📦 1. 资产元数据手工录入 / 合并 (assets)</h3>
        <span class="badge">annotation_status = manual · 重扫防覆盖</span>
      </div>
      <div class="card-body">
        <div class="inline-bar" style="flex-wrap:wrap;gap:6px;">
          <input id="fm-asset-path" class="input flex-1" style="min-width:220px;" type="text" placeholder="资产绝对或逻辑路径 (如 /data/report.pdf)" />
          <select id="fm-asset-type" class="input input-sm" style="width:118px;">${optsHtml(FACT_MANUAL_ASSET_TYPES, "document")}</select>
          <input id="fm-asset-owner" class="input input-sm" style="width:110px;" type="text" placeholder="owner (可选)" />
          <select id="fm-asset-sec" class="input input-sm" style="width:115px;">${optsHtml(["public", "internal", "confidential", "secret"], "internal")}</select>
          <select id="fm-asset-tier" class="input input-sm" style="width:110px;">${optsHtml(["deep", "shallow", "restricted"], "deep")}</select>
          <select id="fm-asset-status" class="input input-sm" style="width:100px;">${optsHtml(["active", "archived", "missing"], "active")}</select>
        </div>
        <div class="inline-bar" style="flex-wrap:wrap;gap:6px;margin-top:6px;">
          <input id="fm-asset-desc" class="input flex-1" style="min-width:200px;" type="text" placeholder="文字描述 (自动脱敏密钥)" />
          <input id="fm-asset-usage" class="input flex-1" style="min-width:180px;" type="text" placeholder="用途 / 使用方式说明" />
          <input id="fm-asset-tags" class="input" style="width:180px;" type="text" placeholder="标签 (逗号分隔)" />
        </div>
        <div class="inline-bar" style="flex-wrap:wrap;gap:6px;margin-top:6px;">
          <input id="fm-asset-kv" class="input flex-1 mono" style="min-width:220px;" type="text" value="{}" placeholder='desc_kv JSON 对象 (如 {"domain":"ops"})' />
          <label style="font-size:12px;display:inline-flex;align-items:center;gap:4px;color:var(--muted);">
            <input id="fm-asset-merge" type="checkbox" checked /> 合并保留既有字段
          </label>
          <button id="btn-fm-asset-save" class="btn btn-primary btn-xs">💾 录入/更新资产</button>
          <span id="fm-asset-msg" class="muted-text"></span>
        </div>
      </div>
    </div>

    <div class="card mb-12">
      <div class="card-header">
        <h3>🧩 2. 内容 / 多模态语义切片维护 (asset_segments)</h3>
        <span class="badge">extraction_tier = MANUAL · 检索最高优先级</span>
      </div>
      <div class="card-body">
        <div class="inline-bar" style="flex-wrap:wrap;gap:6px;">
          <input id="fm-seg-path" class="input flex-1" style="min-width:220px;" type="text" placeholder="所属资产路径 (如 /media/arch.mp4)" />
          <select id="fm-seg-modality" class="input input-sm" style="width:110px;">${optsHtml(FACT_MANUAL_MODALITIES, "document")}</select>
          <input id="fm-seg-index" class="input input-sm" style="width:92px;" type="number" min="0" placeholder="序号(可选)" />
          <input id="fm-seg-locator" class="input input-sm" style="width:150px;" type="text" placeholder="定位 (如 page:2 / 00:01:10)" />
          <input id="fm-seg-title" class="input" style="width:160px;" type="text" placeholder="切片标题 (可选)" />
        </div>
        <div class="inline-bar" style="flex-wrap:wrap;gap:6px;margin-top:6px;">
          <input id="fm-seg-summary" class="input flex-1" style="min-width:220px;" type="text" placeholder="语义摘要 (必填或填标题)" />
          <input id="fm-seg-tags" class="input" style="width:170px;" type="text" placeholder="关键实体/标签 (逗号分隔)" />
        </div>
        <div class="inline-bar" style="flex-wrap:wrap;gap:6px;margin-top:6px;">
          <textarea id="fm-seg-content" class="input flex-1" style="min-height:54px;" placeholder="正文摘录 / 图片文字 / 音视频转写语义 (可选，缺省使用摘要)"></textarea>
        </div>
        <div class="inline-bar" style="flex-wrap:wrap;gap:6px;margin-top:6px;">
          <label style="font-size:12px;display:inline-flex;align-items:center;gap:4px;color:var(--muted);">
            <input id="fm-seg-ensure" type="checkbox" checked /> 父资产不存在时自动补建宿主记录
          </label>
          <button id="btn-fm-seg-save" class="btn btn-primary btn-xs">💾 录入/更新切片</button>
          <button id="btn-fm-seg-load" class="btn btn-ghost btn-xs">🔍 加载该路径切片</button>
          <span id="fm-seg-msg" class="muted-text"></span>
        </div>
        <div id="fm-seg-list" class="mt-12"><div class="muted-text">输入资产路径后点击「加载该路径切片」查看明细</div></div>
      </div>
    </div>

    <div class="grid-2">
      <div class="card">
        <div class="card-header">
          <h3>🔵 3A. 事实图谱节点 (fact_nodes)</h3>
          <label style="font-size:12px;display:inline-flex;align-items:center;gap:4px;color:var(--muted);">
            <input id="fm-nodes-manual-only" type="checkbox" checked /> 仅手工
          </label>
        </div>
        <div class="card-body">
          <div class="inline-bar" style="flex-wrap:wrap;gap:6px;">
            <input id="fm-node-id" class="input input-sm flex-1 mono" style="min-width:140px;" type="text" placeholder="ID (留空自动生成)" />
            <select id="fm-node-type" class="input input-sm" style="width:135px;">${optsHtml(FACT_MANUAL_NODE_TYPES, "service")}</select>
          </div>
          <div class="inline-bar" style="flex-wrap:wrap;gap:6px;margin-top:6px;">
            <input id="fm-node-label" class="input flex-1" type="text" placeholder="显示标签 label (必填)" />
            <input id="fm-node-summary" class="input flex-1" type="text" placeholder="摘要 summary (可选)" />
          </div>
          <div class="inline-bar" style="flex-wrap:wrap;gap:6px;margin-top:6px;">
            <input id="fm-node-props" class="input flex-1 mono" type="text" value="{}" placeholder='properties JSON' />
            <button id="btn-fm-node-save" class="btn btn-primary btn-xs">💾 录入节点</button>
            <button id="btn-fm-nodes-refresh" class="btn btn-ghost btn-xs">🔄 刷新</button>
          </div>
          <div id="fm-node-msg" class="muted-text" style="margin-top:4px;"></div>
          <div id="fm-nodes-list" class="mt-12"><div class="muted-text">正在加载节点...</div></div>
        </div>
      </div>

      <div class="card">
        <div class="card-header">
          <h3>🔗 3B. 事实图谱关系边 (fact_edges)</h3>
          <label style="font-size:12px;display:inline-flex;align-items:center;gap:4px;color:var(--muted);">
            <input id="fm-edges-manual-only" type="checkbox" checked /> 仅手工
          </label>
        </div>
        <div class="card-body">
          <div class="inline-bar" style="flex-wrap:wrap;gap:6px;">
            <input id="fm-edge-src" class="input input-sm flex-1 mono" type="text" placeholder="source_id (必填)" />
            <input id="fm-edge-dst" class="input input-sm flex-1 mono" type="text" placeholder="target_id (必填)" />
          </div>
          <div class="inline-bar" style="flex-wrap:wrap;gap:6px;margin-top:6px;">
            <select id="fm-edge-rel" class="input input-sm" style="width:150px;">${optsHtml(FACT_MANUAL_RELATIONS, "depends_on")}</select>
            <select id="fm-edge-tier" class="input input-sm" style="width:145px;">${optsHtml(FACT_MANUAL_EVIDENCE_TIERS, "L1_EXPLICIT")}</select>
            <input id="fm-edge-weight" class="input input-sm" style="width:74px;" type="number" step="0.05" min="0.05" max="1" value="1.0" title="权重 (0,1]" />
            <input id="fm-edge-conf" class="input input-sm" style="width:74px;" type="number" step="0.05" min="0.05" max="1" value="1.0" title="置信度 (0,1]" />
          </div>
          <div class="inline-bar" style="flex-wrap:wrap;gap:6px;margin-top:6px;">
            <input id="fm-edge-props" class="input flex-1 mono" type="text" value="{}" placeholder='properties JSON' />
            <button id="btn-fm-edge-save" class="btn btn-primary btn-xs">💾 录入关系边</button>
            <button id="btn-fm-edges-refresh" class="btn btn-ghost btn-xs">🔄 刷新</button>
          </div>
          <div id="fm-edge-msg" class="muted-text" style="margin-top:4px;"></div>
          <div id="fm-edges-list" class="mt-12"><div class="muted-text">正在加载关系边...</div></div>
          <div style="margin-top:14px;padding-top:12px;border-top:1px dashed var(--line, #cbd5e1);">
            <div style="font-weight:600;font-size:12.5px;margin-bottom:6px;">🧪 边认识论反馈（确认 / 反证 / 受控干预）</div>
            <div class="inline-bar" style="flex-wrap:wrap;gap:6px;">
              <input id="fm-fb-src" class="input input-sm flex-1 mono" style="min-width:120px;" type="text" placeholder="source_id" />
              <input id="fm-fb-rel" class="input input-sm mono" style="width:125px;" type="text" placeholder="relation" value="depends_on" />
              <input id="fm-fb-dst" class="input input-sm flex-1 mono" style="min-width:120px;" type="text" placeholder="target_id" />
            </div>
            <div class="inline-bar" style="flex-wrap:wrap;gap:6px;margin-top:6px;">
              <select id="fm-fb-outcome" class="input input-sm" style="width:170px;">
                <option value="confirmed">confirmed（观察确认）</option>
                <option value="refuted">refuted（非对称证伪 2x）</option>
                <option value="interventional_verified">interventional_verified（受控干预晋升）</option>
              </select>
              <input id="fm-fb-weight" class="input input-sm" style="width:74px;" type="number" step="0.1" min="0.1" max="5" value="1.0" title="证据权重 (0.1~5.0)" />
              <input id="fm-fb-note" class="input input-sm flex-1" style="min-width:150px;" type="text" placeholder="备注说明 / 混杂排查（自动脱敏）" />
            </div>
            <div class="inline-bar" style="flex-wrap:wrap;gap:6px;margin-top:6px;">
              <input id="fm-fb-pre" class="input input-sm flex-1" style="min-width:120px;" type="text" placeholder="pre_state (干预前，interventional 必填)" />
              <input id="fm-fb-intervention" class="input input-sm flex-1" style="min-width:120px;" type="text" placeholder="intervention (动作，interventional 必填)" />
              <input id="fm-fb-post" class="input input-sm flex-1" style="min-width:120px;" type="text" placeholder="post_state (干预后，interventional 必填)" />
              <button id="btn-fm-fb-submit" class="btn btn-primary btn-xs">🧪 提交反馈</button>
            </div>
            <div id="fm-fb-msg" class="muted-text" style="margin-top:4px;"></div>
          </div>
        </div>
      </div>
    </div>
  `;

  document.getElementById("btn-fm-asset-save")?.addEventListener("click", fmSaveAsset);
  document.getElementById("btn-fm-seg-save")?.addEventListener("click", fmSaveSegment);
  document.getElementById("btn-fm-seg-load")?.addEventListener("click", fmLoadSegments);
  document.getElementById("btn-fm-node-save")?.addEventListener("click", fmSaveNode);
  document.getElementById("btn-fm-nodes-refresh")?.addEventListener("click", fmLoadNodes);
  document.getElementById("fm-nodes-manual-only")?.addEventListener("change", fmLoadNodes);
  document.getElementById("btn-fm-edge-save")?.addEventListener("click", fmSaveEdge);
  document.getElementById("btn-fm-edges-refresh")?.addEventListener("click", fmLoadEdges);
  document.getElementById("fm-edges-manual-only")?.addEventListener("change", fmLoadEdges);
  document.getElementById("btn-fm-fb-submit")?.addEventListener("click", fmSubmitEdgeFeedback);

  fmLoadNodes();
  fmLoadEdges();
}

async function fmSaveAsset() {
  const path = document.getElementById("fm-asset-path")?.value?.trim() || "";
  if (!path) return setFmStatus("fm-asset-msg", "请填写资产路径", true);
  let desc_kv;
  try {
    desc_kv = parseJsonObjectInput(document.getElementById("fm-asset-kv")?.value, "desc_kv");
  } catch (e) {
    return setFmStatus("fm-asset-msg", e.message, true);
  }
  const payload = {
    path,
    asset_type: document.getElementById("fm-asset-type")?.value || "other",
    owner: document.getElementById("fm-asset-owner")?.value?.trim() || undefined,
    security_level: document.getElementById("fm-asset-sec")?.value || "internal",
    scan_tier: document.getElementById("fm-asset-tier")?.value || "deep",
    status: document.getElementById("fm-asset-status")?.value || "active",
    description: document.getElementById("fm-asset-desc")?.value?.trim() || undefined,
    usage: document.getElementById("fm-asset-usage")?.value?.trim() || undefined,
    tags: parseCsvTagsInput(document.getElementById("fm-asset-tags")?.value),
    desc_kv,
    merge: document.getElementById("fm-asset-merge")?.checked !== false,
  };
  mirrorBlackScreen(
    `agent-body fact manual asset --path "${path}" --asset-type ${payload.asset_type}${payload.description ? ` --desc "${payload.description}"` : ""} --json`,
    "body_state",
    { action: "fact_asset_upsert", ...payload }
  );
  try {
    const rep = await apiPost("/api/v1/facts/manual/asset", payload);
    setFmStatus("fm-asset-msg", `✅ 已${rep.created ? "新建" : rep.merged ? "合并" : "覆盖"}: ${rep.id} (disk_exists=${rep.disk_exists})`, false);
  } catch (e) {
    setFmStatus("fm-asset-msg", `❌ ${e.message}`, true);
  }
}

async function fmSaveSegment() {
  const asset_path = document.getElementById("fm-seg-path")?.value?.trim() || "";
  const summary = document.getElementById("fm-seg-summary")?.value?.trim() || "";
  const title = document.getElementById("fm-seg-title")?.value?.trim() || "";
  if (!asset_path) return setFmStatus("fm-seg-msg", "请填写所属资产路径", true);
  if (!summary && !title) return setFmStatus("fm-seg-msg", "请填写语义摘要或标题", true);
  const idxRaw = document.getElementById("fm-seg-index")?.value?.trim();
  const payload = {
    asset_path,
    modality: document.getElementById("fm-seg-modality")?.value || "document",
    segment_index: idxRaw !== "" ? Number(idxRaw) : undefined,
    locator: document.getElementById("fm-seg-locator")?.value?.trim() || undefined,
    title: title || undefined,
    summary: summary || title,
    content_text: document.getElementById("fm-seg-content")?.value?.trim() || undefined,
    tags: parseCsvTagsInput(document.getElementById("fm-seg-tags")?.value),
    ensure_asset: document.getElementById("fm-seg-ensure")?.checked !== false,
  };
  mirrorBlackScreen(
    `agent-body fact manual segment --path "${asset_path}" --modality ${payload.modality} --summary "${payload.summary}" --json`,
    "body_state",
    { action: "fact_segment_upsert", ...payload }
  );
  try {
    const rep = await apiPost("/api/v1/assets/segments", payload);
    setFmStatus("fm-seg-msg", `✅ 切片 #${rep.segment.segment_index} 已入库 [MANUAL]${rep.asset_auto_created ? "（已自动补建宿主资产）" : ""}`, false);
    fmLoadSegments();
  } catch (e) {
    setFmStatus("fm-seg-msg", `❌ ${e.message}`, true);
  }
}

async function fmLoadSegments() {
  const path = document.getElementById("fm-seg-path")?.value?.trim() || "";
  const box = document.getElementById("fm-seg-list");
  if (!box) return;
  if (!path) {
    box.innerHTML = '<div class="muted-text">请先输入资产路径</div>';
    return;
  }
  try {
    const data = await apiGet(`/api/v1/assets/segments?path=${encodeURIComponent(path)}&limit=100`);
    const segs = Array.isArray(data) ? data : (data.segments || []);
    if (!segs.length) {
      box.innerHTML = '<div class="empty">该路径暂无语义切片</div>';
      return;
    }
    box.innerHTML = `<table class="data-table"><thead><tr><th>#</th><th>Tier</th><th>模态</th><th>定位</th><th>摘要</th><th>操作</th></tr></thead><tbody>` +
      segs.map((s) => `<tr>
        <td class="mono">${esc(s.segment_index)}</td>
        <td><span class="badge ${s.extraction_tier === "MANUAL" ? "badge-ok" : ""}">${esc(s.extraction_tier)}</span></td>
        <td>${esc(s.modality)}</td>
        <td class="mono">${esc(s.locator)}</td>
        <td>${esc(s.semantic_summary || s.title || "")}</td>
        <td><button class="btn btn-ghost btn-xs" data-fm-action="delete-segment" data-path="${esc(path)}" data-seg-id="${esc(s.id)}">🗑️ 删除</button></td>
      </tr>`).join("") + `</tbody></table>`;
  } catch (e) {
    box.innerHTML = `<div class="empty">加载切片失败: ${esc(e.message)}</div>`;
  }
}

async function fmDeleteSegment(assetPath, segId) {
  mirrorBlackScreen(
    `agent-body fact manual segment-delete --path "${assetPath}" --segment-id "${segId}" --json`,
    "body_state",
    { action: "fact_segment_delete", asset_path: assetPath, segment_id: segId }
  );
  try {
    await apiDelete(`/api/v1/assets/segments?path=${encodeURIComponent(assetPath)}&segment_id=${encodeURIComponent(segId)}`);
    setFmStatus("fm-seg-msg", "✅ 已删除切片", false);
    fmLoadSegments();
  } catch (e) {
    setFmStatus("fm-seg-msg", `❌ ${e.message}`, true);
  }
}

async function fmSaveNode() {
  const node_type = document.getElementById("fm-node-type")?.value || "service";
  const label = document.getElementById("fm-node-label")?.value?.trim() || "";
  if (!label) return setFmStatus("fm-node-msg", "请填写节点 label", true);
  let properties;
  try {
    properties = parseJsonObjectInput(document.getElementById("fm-node-props")?.value, "properties");
  } catch (e) {
    return setFmStatus("fm-node-msg", e.message, true);
  }
  const payload = {
    id: document.getElementById("fm-node-id")?.value?.trim() || undefined,
    node_type,
    label,
    summary: document.getElementById("fm-node-summary")?.value?.trim() || undefined,
    properties,
    merge: true,
  };
  mirrorBlackScreen(
    `agent-body fact manual node --node-type ${node_type} --label "${label}" --json`,
    "body_state",
    { action: "fact_node_upsert", ...payload }
  );
  try {
    const rep = await apiPost("/api/v1/facts/nodes", payload);
    setFmStatus("fm-node-msg", `✅ 节点已保存: ${rep.id}`, false);
    fmLoadNodes();
  } catch (e) {
    setFmStatus("fm-node-msg", `❌ ${e.message}`, true);
  }
}

async function fmLoadNodes() {
  const box = document.getElementById("fm-nodes-list");
  if (!box) return;
  const manualOnly = document.getElementById("fm-nodes-manual-only")?.checked !== false;
  try {
    const data = await apiGet(`/api/v1/facts/nodes?manual_only=${manualOnly}&limit=50`);
    const nodes = data.nodes || [];
    if (!nodes.length) {
      box.innerHTML = '<div class="empty">暂无符合条件的节点</div>';
      return;
    }
    box.innerHTML = `<table class="data-table"><thead><tr><th>类型</th><th>标签 / ID</th><th>操作</th></tr></thead><tbody>` +
      nodes.map((n) => {
        const nidEsc = esc(n.id);
        return `<tr>
          <td><span class="badge">${esc(n.node_type)}</span></td>
          <td><strong>${esc(n.label)}</strong><div class="mono muted-text" style="font-size:11px;">${nidEsc}</div></td>
          <td style="white-space:nowrap;">
            <button class="btn btn-ghost btn-xs" data-fm-action="set-edge-src" data-node-id="${nidEsc}">源</button>
            <button class="btn btn-ghost btn-xs" data-fm-action="set-edge-dst" data-node-id="${nidEsc}">宿</button>
            <button class="btn btn-ghost btn-xs" data-fm-action="delete-node" data-node-id="${nidEsc}">🗑️</button>
          </td>
        </tr>`;
      }).join("") + `</tbody></table>`;
  } catch (e) {
    box.innerHTML = `<div class="empty">加载节点失败: ${esc(e.message)}</div>`;
  }
}

async function fmDeleteNode(id) {
  mirrorBlackScreen(
    `agent-body fact manual node-delete --id "${id}" --json`,
    "body_state",
    { action: "fact_node_delete", node_id: id }
  );
  try {
    await apiDelete(`/api/v1/facts/nodes?id=${encodeURIComponent(id)}`);
    setFmStatus("fm-node-msg", `✅ 已删除节点: ${id}`, false);
    fmLoadNodes();
    fmLoadEdges();
  } catch (e) {
    setFmStatus("fm-node-msg", `❌ ${e.message}`, true);
  }
}

async function fmSaveEdge() {
  const source_id = document.getElementById("fm-edge-src")?.value?.trim() || "";
  const target_id = document.getElementById("fm-edge-dst")?.value?.trim() || "";
  const relation = document.getElementById("fm-edge-rel")?.value || "depends_on";
  if (!source_id || !target_id) return setFmStatus("fm-edge-msg", "请填写 source_id 与 target_id", true);
  let properties;
  try {
    properties = parseJsonObjectInput(document.getElementById("fm-edge-props")?.value, "properties");
  } catch (e) {
    return setFmStatus("fm-edge-msg", e.message, true);
  }
  const payload = {
    source_id,
    target_id,
    relation,
    evidence_tier: document.getElementById("fm-edge-tier")?.value || "L1_EXPLICIT",
    weight: Number(document.getElementById("fm-edge-weight")?.value || "1.0"),
    confidence: Number(document.getElementById("fm-edge-conf")?.value || "1.0"),
    properties,
  };
  mirrorBlackScreen(
    `agent-body fact manual edge --source-id "${source_id}" --target-id "${target_id}" --relation ${relation} --json`,
    "body_state",
    { action: "fact_edge_upsert", ...payload }
  );
  try {
    await apiPost("/api/v1/facts/edges", payload);
    setFmStatus("fm-edge-msg", `✅ 边已录入: ${relation}`, false);
    fmLoadEdges();
  } catch (e) {
    setFmStatus("fm-edge-msg", `❌ ${e.message}`, true);
  }
}

async function fmLoadEdges() {
  const box = document.getElementById("fm-edges-list");
  if (!box) return;
  const manualOnly = document.getElementById("fm-edges-manual-only")?.checked !== false;
  try {
    const data = await apiGet(`/api/v1/facts/edges?manual_only=${manualOnly}&limit=50`);
    const edges = data.edges || [];
    if (!edges.length) {
      box.innerHTML = '<div class="empty">暂无符合条件的关系边</div>';
      return;
    }
    box.innerHTML = `<table class="data-table"><thead><tr><th>关系</th><th>等级</th><th>认识论状态</th><th>操作</th></tr></thead><tbody>` +
      edges.map((e, idx) => {
        const s = esc(e.source_id);
        const t = esc(e.target_id);
        const r = esc(e.relation);
        const props = fmParseProps(e.properties);
        const hist = Array.isArray(props.evidence_history) ? props.evidence_history : [];
        const histBtn = hist.length
          ? `<button class="btn btn-ghost btn-xs" data-fm-action="toggle-edge-history" data-idx="${idx}" title="查看最近证据历史">📜 历史 (${hist.length})</button>`
          : "";
        const histRows = hist.length
          ? `<tr id="fm-edge-hist-${idx}" class="hidden"><td colspan="4" style="background:var(--bg-soft, rgba(148,163,184,0.08));padding:8px;">` +
            hist.map((h) => {
              const parts = [
                h.ts ? `<span class="mono muted-text">${esc(h.ts)}</span>` : "",
                h.outcome ? `<span class="badge">${esc(h.outcome)}</span>` : "",
                h.evidence_weight != null ? `w=${esc(h.evidence_weight)}` : "",
                h.status ? `status=${esc(h.status)}` : "",
                h.note ? `note=${esc(h.note)}` : "",
              ].filter(Boolean).join(" · ");
              const tri = (h.pre_state || h.intervention || h.post_state)
                ? `<div class="mono muted-text" style="font-size:10.5px;margin-top:2px;">pre: ${esc(h.pre_state || "-")} | act: ${esc(h.intervention || "-")} | post: ${esc(h.post_state || "-")}</div>`
                : "";
              return `<div style="font-size:11px;padding:3px 0;border-bottom:1px dotted var(--line, #cbd5e1);">${parts}${tri}</div>`;
            }).join("") +
            `</td></tr>`
          : "";
        return `<tr>
          <td class="mono" style="font-size:11px;">${esc(e.source_id)} <strong>-[${esc(e.relation)}]-></strong> ${esc(e.target_id)}</td>
          <td><span class="badge">${esc(e.evidence_tier)}</span></td>
          <td>${fmEpistemicBadge(props)}</td>
          <td style="white-space:nowrap;">
            <button class="btn btn-ghost btn-xs" data-fm-action="feedback-edge" data-src="${s}" data-dst="${t}" data-rel="${r}" title="选中此边提交反馈">🧪 反馈</button>
            ${histBtn}
            <button class="btn btn-ghost btn-xs" data-fm-action="delete-edge" data-src="${s}" data-dst="${t}" data-rel="${r}">🗑️</button>
          </td>
        </tr>${histRows}`;
      }).join("") + `</tbody></table>`;
  } catch (e) {
    box.innerHTML = `<div class="empty">加载关系边失败: ${esc(e.message)}</div>`;
  }
}

function fmSelectEdgeForFeedback(src, dst, rel) {
  const sEl = document.getElementById("fm-fb-src");
  const dEl = document.getElementById("fm-fb-dst");
  const rEl = document.getElementById("fm-fb-rel");
  const oEl = document.getElementById("fm-fb-outcome");
  if (sEl) sEl.value = src || "";
  if (dEl) dEl.value = dst || "";
  if (rEl) rEl.value = rel || "depends_on";
  if (oEl) {
    oEl.scrollIntoView({ behavior: "smooth", block: "center" });
    oEl.focus();
  }
}

function fmToggleEdgeHistory(idx) {
  document.getElementById(`fm-edge-hist-${idx}`)?.classList.toggle("hidden");
}

async function fmSubmitEdgeFeedback() {
  const source_id = document.getElementById("fm-fb-src")?.value?.trim() || "";
  const target_id = document.getElementById("fm-fb-dst")?.value?.trim() || "";
  const relation = document.getElementById("fm-fb-rel")?.value?.trim() || "";
  const outcome = document.getElementById("fm-fb-outcome")?.value || "confirmed";
  const weightRaw = Number(document.getElementById("fm-fb-weight")?.value || "1.0");
  const evidence_weight = Number.isFinite(weightRaw) && weightRaw > 0 ? weightRaw : 1.0;
  const note = document.getElementById("fm-fb-note")?.value?.trim() || undefined;
  const pre_state = document.getElementById("fm-fb-pre")?.value?.trim() || undefined;
  const intervention = document.getElementById("fm-fb-intervention")?.value?.trim() || undefined;
  const post_state = document.getElementById("fm-fb-post")?.value?.trim() || undefined;

  if (!source_id || !target_id || !relation) {
    return setFmStatus("fm-fb-msg", "请填写 source_id、target_id 与 relation", true);
  }
  if (outcome === "interventional_verified" && (!pre_state || !intervention || !post_state)) {
    return setFmStatus("fm-fb-msg", "interventional_verified 必须同时填写 pre_state、intervention 与 post_state", true);
  }

  const payload = { source_id, target_id, relation, outcome, evidence_weight, note, pre_state, intervention, post_state };
  mirrorBlackScreen(
    `agent-body fact manual edge-feedback --source-id "${source_id}" --target-id "${target_id}" --relation ${relation} --outcome ${outcome} --json`,
    "body_state",
    { action: "fact_edge_feedback", ...payload }
  );
  try {
    const rep = await apiPost("/api/v1/facts/edges/feedback", payload);
    const qTag = rep.quarantined ? " [已隔离]" : "";
    setFmStatus(
      "fm-fb-msg",
      `✅ 反馈已记录: status=${rep.epistemic_status} tier=${rep.evidence_tier} conf=${Number(rep.confidence).toFixed(2)}${qTag}`,
      false
    );
    fmLoadEdges();
  } catch (e) {
    setFmStatus("fm-fb-msg", `❌ ${e.message}`, true);
  }
}

async function fmDeleteEdge(src, dst, rel) {
  mirrorBlackScreen(
    `agent-body fact manual edge-delete --source-id "${src}" --target-id "${dst}" --relation ${rel} --json`,
    "body_state",
    { action: "fact_edge_delete", source_id: src, target_id: dst, relation: rel }
  );
  try {
    await apiDelete(`/api/v1/facts/edges?source_id=${encodeURIComponent(src)}&target_id=${encodeURIComponent(dst)}&relation=${encodeURIComponent(rel)}`);
    setFmStatus("fm-edge-msg", "✅ 已删除关系边", false);
    fmLoadEdges();
  } catch (e) {
    setFmStatus("fm-edge-msg", `❌ ${e.message}`, true);
  }
}
