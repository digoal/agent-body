/* RFC 41: Issue Flywheel v2 (0-Token Hard Friction -> Dedup -> Fail-Closed Submit) */
(function () {
  var _fwLoadedOnce = false;

  function fwEl(id) {
    return document.getElementById(id);
  }

  function fwBadgeColor(sev) {
    if (sev === "P0") return "background:#fee2e2;color:#991b1b;border:1px solid #fca5a5;";
    if (sev === "P1") return "background:#fef3c7;color:#92400e;border:1px solid #fcd34d;";
    return "background:#e0f2fe;color:#075985;border:1px solid #7dd3fc;";
  }

  function fwStateBadge(state) {
    if (state === "regression") return "background:#fce7f3;color:#9d174d;";
    if (state === "reported_cooldown") return "background:#e5e7eb;color:#374151;";
    if (state === "muted") return "background:#f3f4f6;color:#6b7280;";
    return "background:#dcfce7;color:#166534;";
  }

  async function loadIssueFlywheelCandidates() {
    var box = fwEl("body-issue-fw-list");
    var summary = fwEl("body-issue-fw-summary");
    if (!box || !summary) return;
    var win = (fwEl("body-issue-fw-window") || {}).value || "14d";
    var minCount = (fwEl("body-issue-fw-min") || {}).value || "1";
    var incRep = !!(fwEl("body-issue-fw-include-reported") || {}).checked;
    var cat = (fwEl("body-issue-fw-category") || {}).value || "";

    var qs =
      "?window=" + encodeURIComponent(win) +
      "&min_count=" + encodeURIComponent(minCount) +
      "&tier=l1&include_reported=" + (incRep ? "true" : "false") +
      (cat ? "&category=" + encodeURIComponent(cat) : "");

    try {
      var rep = await apiGet("/api/v1/body/issues/candidates" + qs);
      var so = rep.self_observability || {};
      var pa = rep.privacy_audit || {};
      summary.innerHTML =
        '<span class="badge" style="background:#dcfce7;color:#166534;">+0 Token · v' + esc(rep.flywheel_version || "2.0") + "</span> " +
        '<span class="badge">晋级 ' + esc((rep.candidates || []).length) + "</span> " +
        '<span class="badge">低频抑制 ' + esc(rep.suppressed_below_threshold || 0) + "</span> " +
        '<span class="badge">冷却/静默抑制 ' + esc(rep.suppressed_cooldown_or_muted || 0) + "</span> " +
        '<span class="badge">脱敏复检 ' + (pa.verified_clean ? "CLEAN" : "BLOCKED") + "</span> " +
        '<span class="badge">扫描事件 ' + esc(so.total_events_scanned || 0) + "</span> " +
        '<span class="badge">拦截外发 ' + esc(so.outbound_privacy_blocks_total || 0) + "</span> " +
        '<span class="badge">升级衰减 ' + esc(so.post_upgrade_decayed_count || 0) + "/" + esc(so.post_upgrade_prior_reported || 0) + "</span>";

      var list = rep.candidates || [];
      if (!list.length) {
        box.innerHTML = '<div class="empty">当前窗口无达阈值的硬摩擦候选（可降低最小频次或勾选“含已提报/静默”）。</div>';
        return;
      }

      var rows = list.map(function (c) {
        var ratePct = ((c.friction_rate_bps || 0) / 100).toFixed(2) + "%";
        return (
          '<div class="item" style="display:flex;justify-content:space-between;align-items:flex-start;gap:10px;flex-wrap:wrap;padding:8px 10px;border:1px solid var(--border);border-radius:8px;margin-top:6px;">' +
            '<div style="min-width:240px;flex:1;">' +
              '<div style="display:flex;gap:6px;flex-wrap:wrap;align-items:center;">' +
                '<span class="badge" style="' + fwBadgeColor(c.severity) + '">' + esc(c.severity) + "</span>" +
                '<span class="badge">' + esc(c.category) + "</span>" +
                '<span class="badge" style="' + fwStateBadge(c.report_state) + '">' + esc(c.report_state || "new") + "</span>" +
                '<code style="font-size:12px;">' + esc(c.fingerprint) + "</code>" +
              "</div>" +
              '<div style="margin-top:4px;font-weight:500;">' + esc(c.title_hint) + "</div>" +
              '<div class="muted-text" style="font-size:12px;margin-top:2px;">' +
                "组件: " + esc(c.component) +
                " · 频次/分母: " + esc(c.occurrences) + "/" + esc(c.denominator_calls || c.occurrences) +
                " (" + esc(ratePct) + ")" +
              "</div>" +
            "</div>" +
            '<div style="display:flex;gap:6px;flex-wrap:wrap;align-items:center;">' +
              '<button class="btn btn-ghost btn-xs" data-fw-act="draft" data-fp="' + esc(c.fingerprint) + '">📝 草案/润色包</button>' +
              '<button class="btn btn-primary btn-xs" data-fw-act="dryrun" data-fp="' + esc(c.fingerprint) + '">🔍 Dry-run 查重</button>' +
              '<button class="btn btn-ghost btn-xs" data-fw-act="mute" data-fp="' + esc(c.fingerprint) + '">🔇 静默</button>' +
              '<button class="btn btn-ghost btn-xs" data-fw-act="reset" data-fp="' + esc(c.fingerprint) + '">♻️ 重置</button>' +
            "</div>" +
          "</div>"
        );
      });
      box.innerHTML = rows.join("");
      box.querySelectorAll("[data-fw-act]").forEach(function (btn) {
        btn.addEventListener("click", function () {
          var act = btn.getAttribute("data-fw-act");
          var fp = btn.getAttribute("data-fp");
          if (act === "draft") previewIssueDraft(fp);
          else if (act === "dryrun") previewIssueSubmit(fp);
          else if (act === "mute") markIssueState(fp, "muted");
          else if (act === "reset") markIssueState(fp, "reset");
        });
      });
    } catch (e) {
      var msg = (e && e.message) || String(e || "");
      var isAuth = msg.includes("401") || msg.toLowerCase().includes("unauthorized");
      summary.innerHTML = isAuth
        ? '<span class="badge" style="background:#fef3c7;color:#92400e;">需要鉴权 Token</span>'
        : '<span class="badge" style="background:#fee2e2;color:#991b1b;">加载失败</span>';
      box.innerHTML = isAuth
        ? '<div class="empty">请先在右上角配置 Web Bearer Token 后刷新查看 Issue 候选。</div>'
        : '<div class="empty">读取 Issue 候选失败：' + esc(msg) + "</div>";
    }
  }

  async function previewIssueDraft(fp) {
    var box = fwEl("body-issue-fw-preview");
    if (!box) return;
    box.style.display = "block";
    box.innerHTML = '<div class="empty">正在生成脱敏草案与 &lt;=2KiB 隔离润色包...</div>';
    try {
      var win = (fwEl("body-issue-fw-window") || {}).value || "14d";
      var d = await apiGet(
        "/api/v1/body/issues/draft?window=" + encodeURIComponent(win) +
        "&fingerprint=" + encodeURIComponent(fp) +
        "&llm_bundle=true&include_reported=true"
      );
      var bundleJson = d.llm_enrichment_bundle ? JSON.stringify(d.llm_enrichment_bundle, null, 2) : "{}";
      box.innerHTML =
        '<div style="padding:10px;border:1px solid var(--border);border-radius:8px;background:var(--panel-2, rgba(0,0,0,0.02));">' +
          '<div style="display:flex;justify-content:space-between;align-items:center;gap:8px;flex-wrap:wrap;">' +
            "<strong>" + esc(d.title) + "</strong>" +
            '<span class="badge">bundle ' + esc(bundleJson.length) + " B / 2048 B</span>" +
          "</div>" +
          '<pre style="max-height:220px;overflow:auto;font-size:12px;margin-top:8px;white-space:pre-wrap;word-break:break-word;">' + esc(d.issue_markdown) + "</pre>" +
          '<details style="margin-top:6px;"><summary style="cursor:pointer;font-size:12px;">查看隔离式 LLM 润色输入包</summary>' +
            '<pre style="max-height:180px;overflow:auto;font-size:11px;white-space:pre-wrap;word-break:break-word;">' + esc(bundleJson) + "</pre>" +
          "</details>" +
        "</div>";
    } catch (e) {
      box.innerHTML = '<div class="empty">草案生成失败：' + esc((e && e.message) || e) + "</div>";
    }
  }

  async function previewIssueSubmit(fp) {
    var box = fwEl("body-issue-fw-preview");
    if (!box) return;
    box.style.display = "block";
    box.innerHTML = '<div class="empty">正在执行二次隐私验毒与 gh 查重 dry-run...</div>';
    try {
      var win = (fwEl("body-issue-fw-window") || {}).value || "14d";
      var res = await apiPost("/api/v1/body/issues/submit", {
        fingerprint: fp,
        window: win,
        confirm: false
      });
      box.innerHTML =
        '<div style="padding:10px;border:1px solid var(--border);border-radius:8px;background:var(--panel-2, rgba(0,0,0,0.02));">' +
          '<div style="display:flex;gap:6px;flex-wrap:wrap;align-items:center;">' +
            "<strong>Dry-run 结果</strong>" +
            '<span class="badge">action=' + esc(res.dedup_action) + "</span>" +
            '<span class="badge">verified_clean=' + esc(res.outbound_validation && res.outbound_validation.verified_clean) + "</span>" +
            '<span class="badge">gh_available=' + esc(res.gh_available) + "</span>" +
          "</div>" +
          '<div class="muted-text" style="font-size:12px;margin-top:4px;">' + esc(res.message) + "</div>" +
          '<pre style="max-height:180px;overflow:auto;font-size:12px;margin-top:6px;white-space:pre-wrap;word-break:break-word;">' + esc(res.preview_markdown || "") + "</pre>" +
        "</div>";
    } catch (e) {
      box.innerHTML = '<div class="empty">Dry-run 拦截/失败：' + esc((e && e.message) || e) + "</div>";
    }
  }

  async function markIssueState(fp, status) {
    try {
      await apiPost("/api/v1/body/issues/mark", {
        fingerprint: fp,
        status: status,
        note: "webui:" + status
      });
      await loadIssueFlywheelCandidates();
    } catch (e) {
      var box = fwEl("body-issue-fw-preview");
      if (box) {
        box.style.display = "block";
        box.innerHTML = '<div class="empty">状态更新失败：' + esc((e && e.message) || e) + "</div>";
      }
    }
  }

  function bindIssueFlywheel() {
    var btn = fwEl("btn-issue-fw-refresh");
    if (btn) btn.addEventListener("click", loadIssueFlywheelCandidates);
    ["body-issue-fw-window", "body-issue-fw-min", "body-issue-fw-category", "body-issue-fw-include-reported"].forEach(function (id) {
      var el = fwEl(id);
      if (el) el.addEventListener("change", loadIssueFlywheelCandidates);
    });
    document.querySelectorAll('[data-view="body"]').forEach(function (nav) {
      nav.addEventListener("click", function () {
        setTimeout(loadIssueFlywheelCandidates, 50);
      });
    });
    var viewBody = fwEl("view-body");
    if (viewBody && viewBody.classList.contains("active") && !_fwLoadedOnce) {
      _fwLoadedOnce = true;
      loadIssueFlywheelCandidates();
    }
  }

  window.loadIssueFlywheelCandidates = loadIssueFlywheelCandidates;
  if (document.readyState === "loading") {
    document.addEventListener("DOMContentLoaded", bindIssueFlywheel);
  } else {
    bindIssueFlywheel();
  }
})();
