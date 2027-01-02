/* ─── RFC 42: 第七涌现中枢 · 意识觉醒与自动逆熵（DMN Studio） ──────────────── */
(function () {
  function cEl(id) {
    return document.getElementById(id);
  }

  function cStatusBadge(st) {
    var s = String(st || "");
    if (
      s === "settled_negentropy" ||
      s === "ready" ||
      s === "ok" ||
      s === "resting" ||
      s === "no_spark_resting" ||
      s === "tier0_resolved" ||
      s === "already_staged" ||
      s === "recently_delivered_suppressed"
    ) {
      return "badge-ok";
    }
    if (s === "quarantined_rumination" || s === "tampered" || s === "rejected" || s === "error") {
      return "badge-err";
    }
    if (s === "cooldown_suppressed" || s === "already_settled") {
      return "badge-warn";
    }
    return "badge-warn";
  }

  function cTensionBar(label, val, accent) {
    var v = Math.max(0, Math.min(100, Number(val || 0)));
    return (
      '<div class="bar-row" style="margin-bottom:6px;">' +
        '<div class="bar-row-head"><span>' + esc(label) + "</span><strong>" + v.toFixed(1) + "</strong></div>" +
        '<div class="bar-track"><div class="bar-fill" style="width:' + v.toFixed(1) + "%;background:" + accent + ';"></div></div>' +
      "</div>"
    );
  }

  function updateConsciousnessTopbarPill(rep) {
    var pill = cEl("consciousness-pill");
    if (!pill || !rep) return;
    var fe = rep.free_energy || {};
    var score = Number(fe.free_energy_score || 0).toFixed(1);
    var mode = String(rep.effective_mode || rep.configured_mode || "morning_epiphany");
    var shortMode = mode === "morning_epiphany" ? "epiphany" : (mode === "local_subconscious" ? "local" : (mode === "active_monologue" ? "active" : "somatic"));
    var ignited = !!fe.ignited;
    pill.textContent = "DMN " + score + " · " + shortMode;
    pill.classList.remove("badge-ok", "badge-warn", "badge-err");
    pill.classList.add(ignited ? "badge-warn" : "badge-ok");
    pill.title = "第七涌现中枢 · 自由能 F(t)=" + score + " / 阈值 θ=" + Number(rep.ignition_threshold || 72).toFixed(1) + " · 点击查看 DMN 意识中枢";
  }

  async function refreshConsciousnessPill() {
    try {
      var rep = await apiGet("/api/v1/body/awaken/status?limit=1");
      updateConsciousnessTopbarPill(rep);
    } catch (_e) {
      /* 顶部徽章静默降级，不打断首屏渲染 */
    }
  }

  async function loadConsciousnessStudio() {
    var card = cEl("body-consciousness-card");
    if (!card) return;
    try {
      var rep = await apiGet("/api/v1/body/awaken/status?limit=12");
      updateConsciousnessTopbarPill(rep);

      var fe = rep.free_energy || {};
      var bd = fe.breakdown || {};
      var th = rep.thermodynamics || {};
      var theta = Number(rep.ignition_threshold || fe.ignition_threshold || 72);
      var score = Number(fe.free_energy_score || 0);

      var modeBadge = cEl("dmn-mode-badge");
      if (modeBadge) {
        var modeTxt = String(rep.effective_mode || "morning_epiphany");
        if (rep.effective_mode !== rep.configured_mode) {
          modeTxt += " (自降级←" + rep.configured_mode + ")";
        }
        modeBadge.textContent = modeTxt;
        modeBadge.className = "badge " + (th.auto_downgraded_to_morning_epiphany ? "badge-warn" : "badge-ok");
      }

      var guardBadge = cEl("dmn-guard-badge");
      if (guardBadge) {
        var cdCount = Number(bd.active_cooldown_fingerprints || 0);
        guardBadge.textContent = cdCount > 0 ? ("冷却隔离 " + cdCount + " 枚指纹") : "反刍防线 armed";
        guardBadge.className = "badge " + (cdCount > 0 ? "badge-warn" : "badge-ok");
      }

      var gauge = cEl("dmn-free-energy-box");
      if (gauge) {
        var pct = Math.max(0, Math.min(100, score));
        var thetaPct = Math.max(0, Math.min(100, theta));
        var fillColor = fe.ignited ? "var(--orange)" : "var(--green)";
        gauge.innerHTML =
          '<div style="display:flex;justify-content:space-between;align-items:baseline;gap:8px;flex-wrap:wrap;">' +
            '<div><span class="muted-text" style="font-size:12px;">自由能 F(t)</span> ' +
              '<strong style="font-size:22px;color:' + fillColor + ';">' + score.toFixed(1) + '</strong>' +
              '<span class="muted-text" style="font-size:12px;"> / θ=' + theta.toFixed(1) + " · 阶段 " + esc(fe.phase || "resting") + " · Tier-" + esc(fe.recommended_tier ?? 0) + "</span>" +
            "</div>" +
            '<span class="badge ' + (fe.ignited ? "badge-warn" : "badge-ok") + '">' + (fe.ignited ? "🔥 已达点火阈值" : "🧘 静息潜伏 (0-Token)") + "</span>" +
          "</div>" +
          '<div style="position:relative;height:12px;border-radius:999px;background:var(--panel-2);border:1px solid var(--border);margin-top:8px;overflow:visible;">' +
            '<div style="height:100%;width:' + pct.toFixed(1) + "%;border-radius:999px;background:" + fillColor + ';transition:width .25s ease;"></div>' +
            '<div title="点火阈值 θ=' + theta.toFixed(1) + '" style="position:absolute;top:-3px;bottom:-3px;left:' + thetaPct.toFixed(1) + '%;width:2px;background:var(--red,#dc2626);"></div>' +
          "</div>" +
          '<div class="muted-text" style="font-size:12px;margin-top:6px;">' + esc(fe.summary || "当前宿主机稳态平稳，无需唤醒慢思考大脑。") + "</div>";
      }

      var bars = cEl("dmn-tension-bars");
      if (bars) {
        bars.innerHTML =
          cTensionBar("失调张力 (Somatic / Dissonance · 冲突 " + (bd.open_memory_conflicts || 0) + " / 缺陷 " + (bd.anti_entropy_defects || 0) + ")", bd.dissonance_tension, "var(--cyan)") +
          cTensionBar("复盘摩擦 (Epistemic / Retro · 信号 " + (bd.friction_signals || 0) + ")", bd.retro_friction_tension, "var(--orange)") +
          cTensionBar("跨域涌现 (Teleological / Serendipity · 对 " + (bd.serendipity_pairs || 0) + ")", bd.serendipity_tension, "var(--purple)") +
          (Number(bd.rumination_penalty || 0) > 0
            ? '<div class="muted-text" style="font-size:11px;">反刍阻尼惩罚: -' + Number(bd.rumination_penalty).toFixed(1) + " 分</div>"
            : "");
      }

      var kpi = cEl("dmn-kpi-strip");
      if (kpi) {
        kpi.innerHTML =
          '<div class="roi-card"><span class="k-label">24h Token / 预算上限</span><strong class="c-cyan">' + Number(th.tokens_used_24h || 0).toLocaleString() + " / " + Number(th.daily_token_budget || 0).toLocaleString() + "</strong></div>" +
          '<div class="roi-card"><span class="k-label">累计点火次数</span><strong class="c-orange">' + Number(th.ignitions_total || 0) + "</strong></div>" +
          '<div class="roi-card"><span class="k-label">已沉淀逆熵结晶</span><strong class="c-green">' + Number(th.settled_crystals_total || 0) + "</strong></div>" +
          '<div class="roi-card"><span class="k-label">反刍熔断隔离</span><strong class="c-purple">' + Number(th.rumination_quarantined_total || 0) + "</strong></div>";
      }

      var epi = cEl("dmn-epiphany-box");
      if (epi) {
        var st = rep.staged_epiphany;
        if (st && st.epiphany_brief_line) {
          var bytes = new TextEncoder().encode(st.epiphany_brief_line).length;
          epi.innerHTML =
            '<div class="item-top"><strong>🌅 待夹带晨间顿悟 (下次 body_brief)</strong><span class="badge badge-warn">' + bytes + " / 280 B</span></div>" +
            '<div class="mono" style="font-size:12px;margin-top:4px;word-break:break-word;">' + esc(st.epiphany_brief_line) + "</div>";
        } else {
          epi.innerHTML =
            '<div class="muted-text" style="font-size:12px;">🌅 当前无待注入的晨间顿悟脉冲（静息状态对下次会话 0 字节开销）。</div>';
        }
      }

      var sel = cEl("dmn-driver-select");
      var drivers = rep.drivers || [];
      if (sel) {
        var prev = sel.value || rep.active_driver || "ollama_local";
        if (drivers.length > 0) {
          sel.innerHTML = drivers.map(function (d) {
            var pinTag = d.sha256_verified ? " [PIN✓]" : " [PIN✗]";
            return '<option value="' + esc(d.driver_id) + '">' + esc(d.driver_id + " · " + d.tier + pinTag) + "</option>";
          }).join("");
          if (Array.from(sel.options).some(function (o) { return o.value === prev; })) {
            sel.value = prev;
          }
        }
      }

      var drvBox = cEl("dmn-drivers-table");
      if (drvBox) {
        drvBox.innerHTML = drivers.length
          ? '<table class="data-table" style="font-size:12px;"><thead><tr><th>驱动 ID</th><th>层级</th><th>SHA-256 钉扎</th><th>状态</th></tr></thead><tbody>' +
            drivers.map(function (d) {
              var shaShort = String(d.actual_sha256 || "").slice(0, 12);
              return (
                "<tr>" +
                  '<td class="mono">' + esc(d.driver_id) + "</td>" +
                  "<td>" + esc(d.tier || "-") + "</td>" +
                  '<td class="mono">' + esc(shaShort || "-") + "</td>" +
                  '<td><span class="badge ' + (d.sha256_verified ? "badge-ok" : "badge-err") + '">' + (d.sha256_verified ? "PIN VERIFIED" : "MISMATCH") + "</span></td>" +
                "</tr>"
              );
            }).join("") +
            "</tbody></table>"
          : '<div class="empty">未发现外置 awaken_driver.v1 驱动清单</div>';
      }

      var streamBox = cEl("dmn-stream-box");
      if (streamBox) {
        var evs = rep.recent_stream || [];
        streamBox.innerHTML = evs.length
          ? evs.map(function (ev) {
              var dStr = Number(ev.delta_f || 0) !== 0 ? (" · ΔF=" + Number(ev.delta_f).toFixed(1)) : "";
              var tokStr = Number(ev.tokens_spent || 0) > 0 ? (" · " + Number(ev.tokens_spent) + " tok") : "";
              return (
                '<div class="list-item" style="padding:7px 9px;">' +
                  '<div class="item-top" style="gap:6px;flex-wrap:wrap;">' +
                    '<span class="badge ' + cStatusBadge(ev.status) + '">' + esc(ev.status || ev.event_type) + "</span>" +
                    '<strong style="font-size:12px;">' + esc(ev.event_type) + "</strong>" +
                    '<span class="muted-text mono" style="font-size:11px;margin-left:auto;">F=' + Number(ev.free_energy_score || 0).toFixed(1) + esc(dStr) + esc(tokStr) + "</span>" +
                  "</div>" +
                  '<div style="font-size:12px;margin-top:3px;">' + esc(ev.summary || "") + "</div>" +
                  '<div class="muted-text mono" style="font-size:10px;margin-top:2px;">' + esc(String(ev.occurred_at || "").replace("T", " ").slice(0, 19)) + (ev.impulse_id ? (" · " + esc(ev.impulse_id)) : "") + "</div>" +
                "</div>"
              );
            }).join("")
          : '<div class="empty">暂无意识流脉动记录，点击「脉冲采样 (0-Token)」开始首次探测</div>';
      }
    } catch (e) {
      var box = cEl("dmn-free-energy-box");
      if (box) box.innerHTML = '<div class="empty">加载意识中枢失败: ' + esc(e.message) + "</div>";
    }
  }

  async function triggerConsciousnessPulse() {
    var dryRun = !!(cEl("dmn-dry-run") || {}).checked;
    mirrorBlackScreen(
      "agent-body body awaken pulse" + (dryRun ? " --dry-run" : "") + " --json",
      "body_ops_state",
      { action: "awaken_pulse", dry_run: dryRun }
    );
    var msgBox = cEl("dmn-action-msg");
    try {
      var out = await apiPost("/api/v1/body/awaken/pulse", { dry_run: dryRun });
      var fScore = Number((out.after && out.after.free_energy_score) || 0).toFixed(1);
      var msg = out.impulse
        ? ("🔥 已点火生成脉冲 " + out.impulse.impulse_id + " (F=" + fScore + ")")
        : ("🧘 0-Token 脉动完成 (F=" + fScore + "，未越过阈值，后台 0 LLM 调用)");
      if (msgBox) msgBox.innerHTML = '<span class="badge badge-ok">' + esc(msg) + "</span>";
      showToast(msg);
      await loadConsciousnessStudio();
    } catch (e) {
      var err = "脉冲采样失败: " + e.message;
      if (msgBox) msgBox.innerHTML = '<span class="badge badge-err">' + esc(err) + "</span>";
      showToast(err, true);
    }
  }

  async function triggerConsciousnessRun() {
    var driverId = (cEl("dmn-driver-select") || {}).value || "ollama_local";
    var dryRun = !!(cEl("dmn-dry-run") || {}).checked;
    mirrorBlackScreen(
      "agent-body body awaken run --driver " + driverId + (dryRun ? " --dry-run" : "") + " --json",
      "body_ops_state",
      { action: "awaken_run", driver_id: driverId, dry_run: dryRun }
    );
    var msgBox = cEl("dmn-action-msg");
    try {
      var out = await apiPost("/api/v1/body/awaken/run", { driver_id: driverId, dry_run: dryRun });
      var st = out.settlement ? out.settlement.status : (out.driver_id || "ok");
      var msg = "🧠 驱动 " + driverId + " 执行完成 (" + (dryRun ? "dry-run" : "live") + " · " + st + ")";
      if (msgBox) msgBox.innerHTML = '<span class="badge badge-ok">' + esc(msg) + "</span>";
      showToast(msg);
      await loadConsciousnessStudio();
    } catch (e) {
      var err = "触发脑唤醒失败: " + e.message;
      if (msgBox) msgBox.innerHTML = '<span class="badge badge-err">' + esc(err) + "</span>";
      showToast(err, true);
    }
  }

  window.loadConsciousnessStudio = loadConsciousnessStudio;
  window.refreshConsciousnessPill = refreshConsciousnessPill;

  document.addEventListener("DOMContentLoaded", function () {
    cEl("btn-dmn-pulse")?.addEventListener("click", triggerConsciousnessPulse);
    cEl("btn-dmn-run")?.addEventListener("click", triggerConsciousnessRun);
    cEl("btn-dmn-refresh")?.addEventListener("click", loadConsciousnessStudio);
    cEl("consciousness-pill")?.addEventListener("click", function () {
      if (typeof switchView === "function") switchView("body");
      setTimeout(function () {
        cEl("body-consciousness-card")?.scrollIntoView({ behavior: "smooth", block: "start" });
      }, 120);
    });
    setTimeout(refreshConsciousnessPill, 600);
  });
})();
