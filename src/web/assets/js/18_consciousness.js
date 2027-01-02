/* ─── RFC 42 v3.0: 第七涌现中枢 · 连续内观线程 × 主动推断假设 × 全通道逆熵工作台 ─── */
(function () {
  function cEl(id) {
    return document.getElementById(id);
  }

  function cStatusBadge(st) {
    var s = String(st || "");
    if (
      s === "settled_negentropy" ||
      s === "interoceptive_auto" ||
      s === "ready" ||
      s === "ok" ||
      s === "resting" ||
      s === "dmn_resting" ||
      s === "no_spark_resting" ||
      s === "tier0_resolved" ||
      s === "already_staged" ||
      s === "recently_delivered_suppressed" ||
      s === "confirmed" ||
      s === "hypothesis_confirmed"
    ) {
      return "badge-ok";
    }
    if (
      s === "quarantined_rumination" ||
      s === "refractory_quarantine" ||
      s === "tampered" ||
      s === "rejected" ||
      s === "error" ||
      s === "falsified" ||
      s === "hypothesis_falsified"
    ) {
      return "badge-err";
    }
    return "badge-warn";
  }

  function cChannelLabel(ch) {
    var map = {
      homeostatic_calm: "稳态静息 (Homeostatic Calm)",
      somatic_repair: "躯体自愈反射 (Somatic Repair)",
      conflict_reconciliation: "记忆冲突对账 (Conflict Reconciliation)",
      friction_retrospective: "摩擦复盘提取 (Friction Retrospective)",
      episodic_synthesis: "跨域情景涌现 (Episodic Synthesis)"
    };
    return map[String(ch || "")] || String(ch || "homeostatic_calm");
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

  function renderTripleNetworkStrip(rep) {
    var net = String(rep.network_state || (rep.free_energy && rep.free_energy.network_state) || "dmn_resting");
    var ch = String(rep.dominant_channel || (rep.free_energy && rep.free_energy.dominant_channel) || "homeostatic_calm");
    var th = rep.thermodynamics || {};
    var dmnActive = net === "dmn_resting" || net === "autonomic_reflex";
    var snActive = net === "salience_switching" || net === "refractory_quarantine";
    var cenActive = net === "cen_engaged";

    function nodeCard(step, title, sub, active, accent) {
      var border = active ? ("2px solid " + accent) : "1px solid var(--border)";
      var bg = active ? "var(--panel)" : "var(--panel-2)";
      return (
        '<div style="padding:8px 10px;border-radius:8px;border:' + border + ";background:" + bg + ';min-width:0;">' +
          '<div style="display:flex;justify-content:space-between;align-items:center;gap:6px;">' +
            '<strong style="font-size:12px;">' + esc(step + " · " + title) + "</strong>" +
            '<span class="badge ' + (active ? "badge-warn" : "badge-ok") + '" style="font-size:10px;">' + (active ? "ACTIVE" : "STANDBY") + "</span>" +
          "</div>" +
          '<div class="muted-text" style="font-size:11px;margin-top:4px;word-break:break-word;">' + esc(sub) + "</div>" +
        "</div>"
      );
    }

    return (
      nodeCard(
        "DMN",
        "默认模式静息传感",
        net === "autonomic_reflex" ? "Tier-0 躯体反射自愈就绪 (0-Token)" : "SQLite 本地自由能 F(t) 零成本扫描",
        dmnActive,
        "var(--green)"
      ) +
      nodeCard(
        "SN",
        "突显网络误差分诊",
        "主导通道: " + cChannelLabel(ch),
        snActive || cenActive,
        "var(--orange)"
      ) +
      nodeCard(
        "CEN",
        "执行网络 / 双闭环验真",
        "结晶 " + Number(th.settled_crystals_total || 0) + " (内感受0-tok闭环 " + Number(th.auto_settled_crystals_total || 0) + ")",
        cenActive,
        "var(--cyan)"
      )
    );
  }

  function renderTrajectorySparkline(pts, theta) {
    if (!Array.isArray(pts) || pts.length === 0) return "";
    var w = 360;
    var h = 54;
    var padX = 8;
    var padY = 6;
    var n = pts.length;
    var coords = pts.map(function (p, idx) {
      var x = n === 1 ? (w / 2) : (padX + (idx / (n - 1)) * (w - padX * 2));
      var score = Math.max(0, Math.min(100, Number(p.free_energy_score || 0)));
      var y = h - padY - (score / 100) * (h - padY * 2);
      return { x: x, y: y, score: score };
    });
    var poly = coords.map(function (c) { return c.x.toFixed(1) + "," + c.y.toFixed(1); }).join(" ");
    var thetaClamped = Math.max(0, Math.min(100, Number(theta || 72)));
    var thetaY = (h - padY - (thetaClamped / 100) * (h - padY * 2)).toFixed(1);
    var last = coords[coords.length - 1];
    return (
      '<div style="margin-top:8px;">' +
        '<div style="display:flex;justify-content:space-between;font-size:11px;" class="muted-text">' +
          '<span>F(t) 自由能轨迹 (' + n + ' 采样点)</span>' +
          '<span>虚线 = 变构阈值 θ_eff (' + thetaClamped.toFixed(1) + ')</span>' +
        '</div>' +
        '<svg id="dmn-sparkline-svg" viewBox="0 0 ' + w + " " + h + '" style="width:100%;height:54px;display:block;margin-top:2px;background:var(--panel);border:1px solid var(--border);border-radius:6px;">' +
          '<line x1="' + padX + '" y1="' + thetaY + '" x2="' + (w - padX) + '" y2="' + thetaY + '" stroke="#dc2626" stroke-width="1" stroke-dasharray="4,3" />' +
          (n > 1 ? '<polyline fill="none" stroke="#0891b2" stroke-width="2" points="' + poly + '" />' : "") +
          '<circle cx="' + last.x.toFixed(1) + '" cy="' + last.y.toFixed(1) + '" r="3.5" fill="' + (last.score >= thetaClamped ? "#ea580c" : "#16a34a") + '" />' +
        "</svg>" +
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
    var thetaEff = Number(rep.effective_ignition_threshold || rep.ignition_threshold || 72).toFixed(1);
    pill.textContent = "DMN " + score + " · " + shortMode;
    pill.classList.remove("badge-ok", "badge-warn", "badge-err");
    pill.classList.add(ignited ? "badge-warn" : "badge-ok");
    pill.title = "第七涌现中枢 · 三网状态=" + String(rep.network_state || "dmn_resting") + " · F(t)=" + score + " / θ_eff=" + thetaEff;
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
      var theta = Number(rep.effective_ignition_threshold || fe.ignition_threshold || rep.ignition_threshold || 72);
      var baseTheta = Number(rep.base_ignition_threshold || fe.base_ignition_threshold || rep.ignition_threshold || theta);
      var offset = Number(rep.allostasis_offset || fe.allostasis_offset || 0);
      var allostasisReason = String(rep.allostasis_reason || fe.allostasis_reason || "");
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

      var netBadge = cEl("dmn-network-badge");
      if (netBadge) {
        var netState = String(rep.network_state || fe.network_state || "dmn_resting");
        netBadge.textContent = netState;
        netBadge.className = "badge " + cStatusBadge(netState);
      }

      var guardBadge = cEl("dmn-guard-badge");
      if (guardBadge) {
        var cdCount = Number(bd.active_cooldown_fingerprints || 0);
        guardBadge.textContent = cdCount > 0 ? ("冷却隔离 " + cdCount + " 枚指纹") : "反刍防线 armed";
        guardBadge.className = "badge " + (cdCount > 0 ? "badge-warn" : "badge-ok");
      }

      var strip = cEl("dmn-triple-net-strip");
      if (strip) {
        strip.innerHTML = renderTripleNetworkStrip(rep);
      }

      var gauge = cEl("dmn-free-energy-box");
      if (gauge) {
        var pct = Math.max(0, Math.min(100, score));
        var thetaPct = Math.max(0, Math.min(100, theta));
        var fillColor = fe.ignited ? "var(--orange)" : "var(--green)";
        var offsetSign = offset >= 0 ? ("+" + offset.toFixed(1)) : offset.toFixed(1);
        gauge.innerHTML =
          '<div style="display:flex;justify-content:space-between;align-items:baseline;gap:8px;flex-wrap:wrap;">' +
            '<div><span class="muted-text" style="font-size:12px;">自由能 F(t)</span> ' +
              '<strong style="font-size:22px;color:' + fillColor + ';">' + score.toFixed(1) + '</strong>' +
              '<span class="muted-text" style="font-size:12px;"> / θ_eff=' + theta.toFixed(1) + " (base=" + baseTheta.toFixed(1) + ", Δθ=" + offsetSign + ") · Tier-" + esc(fe.recommended_tier ?? 0) + "</span>" +
            "</div>" +
            '<span class="badge ' + (fe.ignited ? "badge-warn" : "badge-ok") + '">' + (fe.ignited ? "🔥 突显切换已点火" : "🧘 DMN 静息潜伏 (0-Token)") + "</span>" +
          "</div>" +
          '<div style="position:relative;height:12px;border-radius:999px;background:var(--panel-2);border:1px solid var(--border);margin-top:8px;overflow:visible;">' +
            '<div style="height:100%;width:' + pct.toFixed(1) + "%;border-radius:999px;background:" + fillColor + ';transition:width .25s ease;"></div>' +
            '<div title="变构稳态阈值 θ_eff=' + theta.toFixed(1) + '" style="position:absolute;top:-3px;bottom:-3px;left:' + thetaPct.toFixed(1) + '%;width:2px;background:var(--red,#dc2626);"></div>' +
          "</div>" +
          '<div class="muted-text" style="font-size:12px;margin-top:6px;">' +
            esc(fe.summary || "当前宿主机稳态平稳，无需唤醒慢思考大脑。") +
            (allostasisReason ? (" · 变构标定: " + esc(allostasisReason)) : "") +
          "</div>" +
          renderTrajectorySparkline(rep.f_trajectory || [], theta);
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
        var tier0Df = Number(th.tier0_negentropy_delta || 0).toFixed(1);
        var crystalDf = Number(th.crystal_negentropy_delta || 0).toFixed(1);
        var hPend = Number(th.hypotheses_pending || 0);
        var hConf = Number(th.hypotheses_confirmed || 0);
        var hFals = Number(th.hypotheses_falsified || 0);
        var hAcc = Number(th.prediction_accuracy_pct || 0).toFixed(0);
        kpi.innerHTML =
          '<div class="roi-card"><span class="k-label">24h Token / 预算上限</span><strong class="c-cyan">' + Number(th.tokens_used_24h || 0).toLocaleString() + " / " + Number(th.daily_token_budget || 0).toLocaleString() + "</strong></div>" +
          '<div class="roi-card"><span class="k-label">诚实 ΔF (Tier-0 / 结晶)</span><strong class="c-green">' + tier0Df + " / " + crystalDf + "</strong></div>" +
          '<div class="roi-card"><span class="k-label">假设 (待验/证实/证伪 · 命中率)</span><strong class="c-orange">' + hPend + " / " + hConf + " / " + hFals + " · " + hAcc + "%</strong></div>" +
          '<div class="roi-card"><span class="k-label">结晶 (内感受闭环) / 反刍隔离</span><strong class="c-purple">' + Number(th.settled_crystals_total || 0) + " (" + Number(th.auto_settled_crystals_total || 0) + ") / " + Number(th.rumination_quarantined_total || 0) + "</strong></div>";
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

      var cardsBox = cEl("dmn-context-cards-box");
      var cards = rep.context_preview || [];
      if (cardsBox) {
        cardsBox.innerHTML = cards.length
          ? cards.map(function (c) {
              var peers = Array.isArray(c.conflict_peers) && c.conflict_peers.length
                ? (' · 对端: ' + c.conflict_peers.join(", "))
                : "";
              var tagHtml = Array.isArray(c.tags) && c.tags.length
                ? ('<div style="display:flex;gap:4px;flex-wrap:wrap;margin-top:3px;">' +
                    c.tags.map(function (t) {
                      var ts = String(t || "");
                      var cls = ts.indexOf("conflict:") === 0 ? "badge-err"
                        : (ts.indexOf("spark:") === 0 ? "badge-warn"
                          : (ts.indexOf("hypothesis:") === 0 ? "badge-ok" : "badge-ok"));
                      return '<span class="badge ' + cls + '" style="font-size:10px;padding:1px 5px;">' + esc(ts) + "</span>";
                    }).join("") +
                  "</div>")
                : "";
              return (
                '<div class="list-item" style="padding:6px 8px;">' +
                  '<div class="item-top" style="gap:6px;flex-wrap:wrap;">' +
                    '<span class="badge badge-warn" style="font-size:10px;">' + esc(c.kind || "evidence") + "</span>" +
                    '<strong style="font-size:11px;word-break:break-word;">' + esc(c.title || c.ref_id) + "</strong>" +
                  "</div>" +
                  tagHtml +
                  '<div class="muted-text" style="font-size:11px;margin-top:2px;word-break:break-word;">' + esc(c.excerpt || "") + "</div>" +
                  '<div class="muted-text mono" style="font-size:10px;margin-top:2px;word-break:break-all;">' + esc((c.ref_id || "") + peers) + "</div>" +
                "</div>"
              );
            }).join("")
          : '<div class="empty">当前静息无活跃失调证据卡片（0 字节水合负载）</div>';
      }

      var threadBox = cEl("dmn-thread-box");
      if (threadBox) {
        var thr = rep.introspection_thread || {};
        var tid = String(thr.thread_continuity_id || "");
        var priors = Array.isArray(thr.prior_crystals) ? thr.prior_crystals : [];
        var openH = Array.isArray(thr.open_hypotheses) ? thr.open_hypotheses : [];
        var recF = Array.isArray(thr.recent_falsifications) ? thr.recent_falsifications : [];
        if (tid || priors.length || openH.length || recF.length) {
          threadBox.innerHTML =
            '<div class="item-top" style="gap:6px;flex-wrap:wrap;">' +
              '<span class="mono" style="font-size:11px;"><strong>continuity:</strong> ' + esc(tid || "-") + "</span>" +
              '<span class="badge badge-ok" style="font-size:10px;">结晶 ' + priors.length + " · 待验 " + openH.length + " · 惊奇 " + recF.length + "</span>" +
            "</div>" +
            (priors.length
              ? ('<div class="muted-text" style="font-size:11px;margin-top:4px;">最近结晶: ' +
                  priors.map(function (p) {
                    return '<span class="mono">' + esc(p.channel || "-") + "(ΔF=" + Number(p.delta_f || 0).toFixed(1) + ")</span> " + esc(String(p.summary || "").slice(0, 48));
                  }).join(" ｜ ") + "</div>")
              : '<div class="muted-text" style="font-size:11px;margin-top:4px;">尚无前置结晶摘要</div>') +
            (recF.length
              ? ('<div style="font-size:11px;margin-top:4px;color:var(--red,#dc2626);">⚠ 近期证伪惊奇: ' +
                  recF.map(function (h) { return esc(h.predicate || h.hypothesis_id); }).join(", ") + "</div>")
              : "");
        } else {
          threadBox.innerHTML = '<div class="empty">尚无连续内观线程记录（首次结晶后自动锚定）</div>';
        }
      }

      var hypBox = cEl("dmn-hypotheses-box");
      if (hypBox) {
        var hyps = Array.isArray(rep.hypotheses) ? rep.hypotheses : [];
        hypBox.innerHTML = hyps.length
          ? hyps.map(function (h) {
              var stBadge = h.status === "confirmed" ? "badge-ok"
                : (h.status === "falsified" ? "badge-err" : "badge-warn");
              return (
                '<div class="list-item" style="padding:6px 8px;">' +
                  '<div class="item-top" style="gap:6px;flex-wrap:wrap;">' +
                    '<span class="badge ' + stBadge + '" style="font-size:10px;">' + esc(h.status || "pending") + "</span>" +
                    '<code style="font-size:11px;word-break:break-all;">' + esc(h.predicate || "-") + "</code>" +
                    '<span class="muted-text mono" style="font-size:10px;margin-left:auto;">' + esc(h.hypothesis_id || "") + "</span>" +
                  "</div>" +
                  '<div style="font-size:11px;margin-top:2px;word-break:break-word;">' + esc(h.claim || "") + "</div>" +
                  (h.verification_note
                    ? '<div class="muted-text" style="font-size:10px;margin-top:2px;word-break:break-word;">核验: ' + esc(h.verification_note) + "</div>"
                    : "") +
                "</div>"
              );
            }).join("")
          : '<div class="empty">暂无主动推断可证伪假设（完成一次逆熵结晶后自动签发）</div>';
      }

      // 自动预填结算工作台（不覆盖用户正在编辑的输入）
      lastConsciousnessCards = cards;
      var impInput = cEl("dmn-settle-impulse-id");
      var refsInput = cEl("dmn-settle-refs");
      var epiSt = rep.staged_epiphany;
      if (impInput && !impInput.value.trim() && epiSt && epiSt.impulse_id) {
        impInput.value = epiSt.impulse_id;
      }
      if (refsInput && !refsInput.value.trim() && epiSt && Array.isArray(epiSt.evidence_refs) && epiSt.evidence_refs.length) {
        refsInput.value = epiSt.evidence_refs.slice(0, 6).join(",");
      }

      var streamBox = cEl("dmn-stream-box");
      if (streamBox) {
        var evs = rep.recent_stream || [];
        streamBox.innerHTML = evs.length
          ? evs.map(function (ev) {
              var dStr = Number(ev.delta_f || 0) !== 0 ? (" · ΔF=" + Number(ev.delta_f).toFixed(1)) : "";
              var tokStr = Number(ev.tokens_spent || 0) > 0 ? (" · " + Number(ev.tokens_spent) + " tok") : " · 0 tok";
              return (
                '<div class="list-item" style="padding:7px 9px;">' +
                  '<div class="item-top" style="gap:6px;flex-wrap:wrap;">' +
                    '<span class="badge ' + cStatusBadge(ev.status) + '">' + esc(ev.status || ev.event_type) + "</span>" +
                    '<strong style="font-size:12px;">' + esc(ev.event_type) + "</strong>" +
                    '<span class="muted-text mono" style="font-size:11px;margin-left:auto;">F=' + Number(ev.free_energy_score || 0).toFixed(1) + esc(dStr) + esc(tokStr) + "</span>" +
                  "</div>" +
                  '<div style="font-size:12px;margin-top:3px;word-break:break-word;">' + esc(ev.summary || "") + "</div>" +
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
      var autoCnt = Number(out.auto_settled_impulses || 0);
      var msg = out.impulse
        ? ("🔥 三网突显点火 " + out.impulse.impulse_id + " (F=" + fScore + " · " + (out.after && out.after.dominant_channel || "") + ")")
        : ("🧘 0-Token 脉动完成 (F=" + fScore + (autoCnt > 0 ? (" · 内感受自动闭环 " + autoCnt + " 项") : "，后台 0 LLM 调用") + ")");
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
      var cardsCnt = Number(out.context_cards_hydrated || 0);
      var msg = "🧠 驱动 " + driverId + " 执行完成 (" + (dryRun ? "dry-run" : "live") + " · 水合 " + cardsCnt + " 卡 · " + st + ")";
      if (msgBox) msgBox.innerHTML = '<span class="badge badge-ok">' + esc(msg) + "</span>";
      showToast(msg);
      await loadConsciousnessStudio();
    } catch (e) {
      var err = "触发脑唤醒失败: " + e.message;
      if (msgBox) msgBox.innerHTML = '<span class="badge badge-err">' + esc(err) + "</span>";
      showToast(err, true);
    }
  }

  var lastConsciousnessCards = [];

  function quickFillConflicts(mode) {
    var box = cEl("dmn-settle-conflicts");
    var pred = cEl("dmn-settle-prediction");
    if (!box || !Array.isArray(lastConsciousnessCards)) return;
    var items = [];
    if (mode === "conflict") {
      var seenKeys = {};
      lastConsciousnessCards.forEach(function (c) {
        (Array.isArray(c.tags) ? c.tags : []).forEach(function (t) {
          if (String(t).indexOf("conflict:") === 0 && !seenKeys[t]) {
            seenKeys[t] = true;
            items.push(t);
          }
        });
      });
      if (items.length && pred && !pred.value.trim()) {
        pred.value = "zero_conflicts:" + items[0].slice("conflict:".length);
      }
    } else {
      var seenPairs = {};
      lastConsciousnessCards.forEach(function (c) {
        var idA = String(c.ref_id || "").replace(/^mem:/, "");
        if (!idA || !Array.isArray(c.conflict_peers)) return;
        c.conflict_peers.forEach(function (p) {
          var idB = String(p || "").replace(/^mem:/, "");
          if (!idB || idA === idB) return;
          var pair = [idA, idB].sort().join(":");
          if (!seenPairs[pair]) {
            seenPairs[pair] = true;
            items.push("coexist:" + pair);
          }
        });
      });
      if (items.length && pred && !pred.value.trim()) {
        pred.value = "memory_pair_unlinked:" + items[0].slice("coexist:".length);
      }
    }
    if (items.length) {
      box.value = items.slice(0, 4).join(",");
      showToast("已自动填入 " + items.slice(0, 4).join(", "));
    } else {
      showToast("当前水合卡片未发现匹配的 " + mode + " 锚点", true);
    }
  }

  async function triggerConsciousnessSettle() {
    var impId = ((cEl("dmn-settle-impulse-id") || {}).value || "").trim();
    var summary = ((cEl("dmn-settle-summary") || {}).value || "").trim();
    var refsRaw = ((cEl("dmn-settle-refs") || {}).value || "").trim();
    var conflictsRaw = ((cEl("dmn-settle-conflicts") || {}).value || "").trim();
    var prediction = ((cEl("dmn-settle-prediction") || {}).value || "").trim();
    var dryRun = !!(cEl("dmn-dry-run") || {}).checked;
    var msgBox = cEl("dmn-action-msg");
    if (!impId || !summary) {
      var warn = "请先填写 Impulse ID（或指纹）与内观结论摘要。";
      if (msgBox) msgBox.innerHTML = '<span class="badge badge-warn">' + esc(warn) + "</span>";
      showToast(warn, true);
      return;
    }
    var evidenceRefs = refsRaw ? refsRaw.split(",").map(function (s) { return s.trim(); }).filter(Boolean) : [];
    var resolvedConflicts = conflictsRaw ? conflictsRaw.split(",").map(function (s) { return s.trim(); }).filter(Boolean) : [];
    var payload = {
      impulse_id: impId,
      monologue_summary: summary,
      evidence_refs: evidenceRefs,
      resolved_conflicts: resolvedConflicts,
      expected_prediction: prediction || null,
      tokens_spent: 0,
      driver_id: "webui_manual",
      dry_run: dryRun
    };
    mirrorBlackScreen(
      "agent-body body awaken settle --impulse-id " + impId + (prediction ? (" --prediction " + prediction) : "") + (dryRun ? " --dry-run" : ""),
      "body_ops_state",
      payload
    );
    try {
      var out = await apiPost("/api/v1/body/awaken/settle", payload);
      var msg = out.accepted
        ? ("💎 结算成功 (" + (dryRun ? "dry-run" : "live") + " · ΔF=" + Number(out.delta_f || 0).toFixed(1) + (out.hypothesis_predicate ? (" · 谓词=" + out.hypothesis_predicate) : "") + ")")
        : ("⛔ 结算被拦截 (" + (out.status || "rejected") + "): " + (out.reason || ""));
      if (msgBox) msgBox.innerHTML = '<span class="badge ' + (out.accepted ? "badge-ok" : "badge-err") + '">' + esc(msg) + "</span>";
      showToast(msg, !out.accepted);
      await loadConsciousnessStudio();
    } catch (e) {
      var err = "提交逆熵结算失败: " + e.message;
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
    cEl("btn-dmn-fill-coexist")?.addEventListener("click", function () { quickFillConflicts("coexist"); });
    cEl("btn-dmn-fill-conflict")?.addEventListener("click", function () { quickFillConflicts("conflict"); });
    cEl("btn-dmn-settle")?.addEventListener("click", triggerConsciousnessSettle);
    cEl("consciousness-pill")?.addEventListener("click", function () {
      if (typeof switchView === "function") switchView("body");
      setTimeout(function () {
        cEl("body-consciousness-card")?.scrollIntoView({ behavior: "smooth", block: "start" });
      }, 120);
    });
    setTimeout(refreshConsciousnessPill, 600);
  });
})();
