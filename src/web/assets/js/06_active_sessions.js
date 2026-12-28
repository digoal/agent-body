// Phase 87: 实时会话活动视图 — SSE 增量渲染 + 父子会话树 + 折叠调用流

(function () {
  // RFC 29：服务端返回「旧顶层字段 + 标准信封 {code,message,data}」双形态。
  // 优先读 data（v1.7 起仅保留此形态）；旧服务端无 data 时回退顶层，前后端可独立升级。
  function unwrapEnvelope(j) {
    return j && typeof j === "object" && j.data && typeof j.data === "object" ? j.data : j;
  }

  const sessionsState = {
    map: new Map(),
    es: null,
    ttlSecs: 60,
    statusFilter: "all",
    connected: false,
    expandedLogs: new Set(),
    stmtWindowSecs: 3600,
    stmtSortBy: "p95",
    dash: null,
    dashDim: "slowest",
    dashTopN: 5,
  };

  function esc(str) {
    if (str === null || str === undefined) return "";
    return String(str)
      .replace(/&/g, "&amp;")
      .replace(/</g, "&lt;")
      .replace(/>/g, "&gt;")
      .replace(/"/g, "&quot;")
      .replace(/'/g, "&#39;");
  }

  function fmtTime(iso) {
    if (!iso) return "-";
    const d = new Date(iso);
    if (isNaN(d.getTime())) return esc(iso);
    return d.toLocaleTimeString("zh-CN", { hour12: false });
  }

  function fmtElapsed(secs) {
    const s = Number(secs || 0);
    if (s < 60) return `${s}s`;
    const m = Math.floor(s / 60);
    const rem = s % 60;
    if (m < 60) return `${m}m${rem}s`;
    const h = Math.floor(m / 60);
    return `${h}h${m % 60}m`;
  }

  function updateConnBadge(ok, label) {
    const el = document.getElementById("sessions-sse-status");
    if (!el) return;
    el.textContent = label || (ok ? "SSE 实时连接" : "轮询降级 / 重连中");
    el.className = "sse-pill " + (ok ? "connected" : "connecting");
  }

  function statusMeta(status) {
    switch (status) {
      case "active":
        return { cls: "session-active", dot: "dot-active", text: "ACTIVE" };
      case "error":
        return { cls: "session-error", dot: "dot-error", text: "ERROR" };
      default:
        return { cls: "session-idle", dot: "dot-idle", text: "IDLE" };
    }
  }

  function watermarkBadge(wm) {
    switch (wm) {
      case "emergency":
        return `<span class="badge badge-danger" title="上下文水位紧急">WM: EMERGENCY</span>`;
      case "compact":
        return `<span class="badge badge-warn" title="建议压缩上下文">WM: COMPACT</span>`;
      case "normal":
        return `<span class="badge badge-ok" title="上下文水位正常">WM: NORMAL</span>`;
      default:
        return `<span class="badge" title="未检测到水位文件">WM: UNKNOWN</span>`;
    }
  }

  function eventIcon(ev) {
    if (ev.outcome === "failed" || ev.outcome === "blocked") return "❌";
    if (ev.category === "mcp_call") return "🔧";
    if (ev.category === "hook") return "🪝";
    return "⚡";
  }

  function buildOrderedList() {
    const all = Array.from(sessionsState.map.values());
    const filtered = all.filter((s) => {
      if (sessionsState.statusFilter === "all") return true;
      return s.status === sessionsState.statusFilter;
    });

    const byId = new Map(filtered.map((s) => [s.session_id, s]));
    const childrenMap = new Map();
    const roots = [];

    for (const s of filtered) {
      if (s.parent_session_id && byId.has(s.parent_session_id)) {
        if (!childrenMap.has(s.parent_session_id)) {
          childrenMap.set(s.parent_session_id, []);
        }
        childrenMap.get(s.parent_session_id).push(s);
      } else {
        roots.push(s);
      }
    }

    const sortFn = (a, b) => (b.last_event_at || "").localeCompare(a.last_event_at || "");
    roots.sort(sortFn);

    const ordered = [];
    for (const r of roots) {
      ordered.push({ row: r, isSub: false });
      const kids = childrenMap.get(r.session_id) || [];
      kids.sort(sortFn);
      for (const k of kids) {
        ordered.push({ row: k, isSub: true });
      }
    }
    return ordered;
  }

  function renderSessions() {
    const grid = document.getElementById("sessions-grid");
    const countEl = document.getElementById("sessions-count-badge");
    if (!grid) return;

    const ordered = buildOrderedList();
    if (countEl) {
      countEl.textContent = `${sessionsState.map.size} 活跃会话`;
    }

    if (ordered.length === 0) {
      grid.innerHTML = `<div class="card empty" style="grid-column:1/-1;padding:32px;text-align:center;">
        当前最近 ${sessionsState.ttlSecs}s 窗口内暂无活跃 Agent 会话。触发任意 MCP 工具调用或 Hook 即可实时观测。
      </div>`;
      return;
    }

    grid.innerHTML = ordered
      .map(({ row, isSub }) => {
        const sm = statusMeta(row.status);
        const sidShort = esc((row.session_id || "").slice(0, 12));
        const sidFull = esc(row.session_id || "");
        const events = Array.isArray(row.recent_events) ? row.recent_events : [];
        const isExpanded = sessionsState.expandedLogs.has(row.session_id);
        const visibleEvents = isExpanded ? events : events.slice(0, 5);

        const logsHtml =
          visibleEvents.length === 0
            ? `<div class="session-log-empty">暂无最近事件</div>`
            : visibleEvents
                .map((ev) => {
                  const errCls = ev.outcome === "failed" || ev.outcome === "blocked" ? " is-err" : "";
                  const durMs = ev.elapsed_us ? Math.round(ev.elapsed_us / 1000) : 0;
                  const dur = durMs > 0 ? ` <span class="ev-dur">${durMs}ms</span>` : "";
                  return `<div class="session-log-line${errCls}">
                    <span class="ev-ico">${eventIcon(ev)}</span>
                    <span class="ev-t mono">${fmtTime(ev.ts)}</span>
                    <span class="ev-act mono">${esc(ev.action)}</span>
                    <span class="ev-tgt mono" title="${esc(ev.category)}">${esc(ev.category)}</span>
                    ${dur}
                  </div>`;
                })
                .join("");

        const subBanner = row.parent_session_id
          ? `<div class="subagent-tag mono" title="Parent: ${esc(row.parent_session_id)}">↳ subagent of ${esc(
              row.parent_session_id.slice(0, 12)
            )}</div>`
          : "";

        const toggleBtn =
          events.length > 5
            ? `<button type="button" class="btn btn-ghost btn-xs session-log-toggle" data-sid="${sidFull}">${
                isExpanded ? `收起 (${events.length})` : `展开全部 (${events.length})`
              }</button>`
            : "";

        return `<article class="card session-card ${sm.cls}${isSub ? " is-subagent" : ""}" data-sid="${sidFull}">
          ${subBanner}
          <div class="session-card-head">
            <div class="session-identity">
              <span class="status-dot ${sm.dot}" title="${sm.text}"></span>
              <strong class="session-agent">${esc(row.agent_id || "legacy")}</strong>
              <span class="badge mono" title="${sidFull}">${sidShort}</span>
              <span class="badge">${esc(row.client || "-")}</span>
            </div>
            <div class="session-badges">
              ${watermarkBadge(row.watermark)}
              <span class="badge mono">${fmtElapsed(row.elapsed_secs)}</span>
            </div>
          </div>

          <div class="session-metrics">
            <span>事件 <strong>${row.event_count || 0}</strong></span>
            <span>MCP <strong>${row.mcp_calls || 0}</strong></span>
            <span>Hook <strong>${row.hook_calls || 0}</strong></span>
            <span class="${(row.error_count || 0) > 0 ? "c-red" : ""}">异常 <strong>${row.error_count || 0}</strong></span>
            <span>~Tokens <strong>${row.est_tokens || 0}</strong></span>
            <span>P95 <strong class="mono">${Number(row.p95_elapsed_ms || 0).toFixed(1)}ms</strong></span>
            <span class="mono" style="margin-left:auto;">${fmtTime(row.last_event_at)}</span>
          </div>

          <div class="session-current mono">
            <span class="muted">当前:</span> ${esc(row.current_action || "-")}
            ${row.current_tool ? ` → <strong>${esc(row.current_tool)}</strong>` : ""}
            ${row.slowest_tool ? ` <span class="muted">| 最慢:</span> <span title="单次最大耗时">${esc(row.slowest_tool)} (${Number(row.slowest_tool_ms || 0).toFixed(1)}ms)</span>` : ""}
          </div>

          <div class="session-stream-log">
            <div class="session-log-header">
              <span>实时调用流 (${events.length})</span>
              ${toggleBtn}
            </div>
            ${logsHtml}
          </div>
        </article>`;
      })
      .join("");

    grid.querySelectorAll(".session-log-toggle").forEach((btn) => {
      btn.addEventListener("click", () => {
        const sid = btn.dataset.sid;
        if (!sid) return;
        if (sessionsState.expandedLogs.has(sid)) {
          sessionsState.expandedLogs.delete(sid);
        } else {
          sessionsState.expandedLogs.add(sid);
        }
        renderSessions();
      });
    });
  }

  async function fetchSnapshotFallback() {
    try {
      const resp = await fetch(`/api/v1/sessions/active?ttl_secs=${sessionsState.ttlSecs}&limit=50`, {
        headers: buildAuthHeaders(),
      });
      if (!resp.ok) return;
      const data = unwrapEnvelope(await resp.json());
      sessionsState.map.clear();
      for (const row of data.active_sessions || []) {
        sessionsState.map.set(row.session_id, row);
      }
      renderSessions();
    } catch (e) {
      console.warn("[Sessions] fallback fetch failed:", e);
    }
  }

  function connectSessionsSSE() {
    if (sessionsState.es) {
      try {
        sessionsState.es.close();
      } catch (_) {}
      sessionsState.es = null;
    }

    if (typeof ReadableStream === "undefined") {
      updateConnBadge(false, "浏览器不支持流式 SSE");
      fetchSnapshotFallback();
      return;
    }

    const url = `/api/v1/sessions/stream?ttl_secs=${sessionsState.ttlSecs}&limit=50`;
    const es = createAuthSSE(url, {
      onOpen() {
        sessionsState.connected = true;
        updateConnBadge(true, "SSE 实时连接");
      },
      onMessage(ev) {
        if (!ev.data) return;
        try {
          const msg = JSON.parse(ev.data);
          if (msg.type === "snapshot") {
            sessionsState.map.clear();
            for (const row of msg.sessions || []) {
              sessionsState.map.set(row.session_id, row);
            }
            renderSessions();
            if (msg.dashboard) applyDashboard(msg.dashboard);
          } else if (msg.type === "delta" && msg.session) {
            sessionsState.map.set(msg.session.session_id, msg.session);
            renderSessions();
          } else if (msg.type === "gone" && msg.session_id) {
            sessionsState.map.delete(msg.session_id);
            renderSessions();
          } else if (msg.type === "dashboard" && msg.dashboard) {
            applyDashboard(msg.dashboard);
          }
        } catch (e) {
          console.warn("[Sessions] SSE parse error:", e);
        }
      },
      onAuthError(status) {
        sessionsState.connected = false;
        updateConnBadge(false, `SSE 需 Token (${status})`);
      },
      onError() {
        sessionsState.connected = false;
        updateConnBadge(false, "SSE 重连中...");
      },
    });
    sessionsState.es = es;
  }

  // ─── Phase 88: 工具耗时画像 Top-N & 跨 Agent P95 趋势 ────────

  function buildSparklineSvg(buckets) {
    const vals = (buckets || []).map((b) => Number(b.p95_ms || 0));
    if (vals.length === 0) return "";
    const w = 150;
    const h = 34;
    const pad = 3;
    const maxV = Math.max(...vals, 1);
    const pts = vals.map((v, i) => {
      const x = vals.length === 1 ? w / 2 : pad + (i * (w - pad * 2)) / (vals.length - 1);
      const y = h - pad - (v / maxV) * (h - pad * 2);
      return `${x.toFixed(1)},${y.toFixed(1)}`;
    });
    const lastPt = pts[pts.length - 1].split(",");
    return `<svg class="p95-sparkline" viewBox="0 0 ${w} ${h}" width="${w}" height="${h}" aria-label="P95 trend">
      <polyline fill="none" stroke="currentColor" stroke-width="1.8" stroke-linecap="round" stroke-linejoin="round" points="${pts.join(" ")}" />
      <circle cx="${lastPt[0]}" cy="${lastPt[1]}" r="2.5" fill="currentColor" />
    </svg>`;
  }

  function trendBadge(dir, deltaPct) {
    const pctStr = `${deltaPct > 0 ? "+" : ""}${Number(deltaPct || 0).toFixed(1)}%`;
    switch (dir) {
      case "degrading":
        return `<span class="trend-badge trend-degrading" title="后半段 P95 上升">📈 恶化 ${pctStr}</span>`;
      case "improving":
        return `<span class="trend-badge trend-improving" title="后半段 P95 下降">📉 改善 ${pctStr}</span>`;
      case "stable":
        return `<span class="trend-badge trend-stable" title="波动在 ±15% 内">➖ 平稳 ${pctStr}</span>`;
      default:
        return `<span class="trend-badge trend-insuff">样本不足</span>`;
    }
  }

  function renderStatementsTools(rows) {
    const box = document.getElementById("statements-tools-box");
    if (!box) return;
    if (!rows || rows.length === 0) {
      box.innerHTML = `<div class="empty">当前窗口内暂无工具调用记录</div>`;
      return;
    }
    const trs = rows
      .map((r) => {
        const errCls = (r.error_count || 0) > 0 ? "c-red" : "";
        return `<tr>
          <td class="mono"><strong>${esc(r.tool_name)}</strong><div class="muted" style="font-size:10px;">${esc(r.category)} · ${esc((r.agents_used || []).join(", "))}</div></td>
          <td class="mono num">${r.calls}</td>
          <td class="mono num ${errCls}">${r.error_count} <span class="muted">(${Number(r.error_rate_pct || 0).toFixed(0)}%)</span></td>
          <td class="mono num">${Number(r.mean_time_ms || 0).toFixed(1)}</td>
          <td class="mono num"><strong>${Number(r.p95_time_ms || 0).toFixed(1)}</strong></td>
          <td class="mono num">${Number(r.max_time_ms || 0).toFixed(1)}</td>
          <td class="mono num">${Number(r.stddev_time_ms || 0).toFixed(1)}</td>
          <td class="mono num">${Number(r.total_time_ms || 0).toFixed(1)}</td>
        </tr>`;
      })
      .join("");

    box.innerHTML = `<table class="statements-table">
      <thead>
        <tr>
          <th>工具 / 类别</th>
          <th class="num">Calls</th>
          <th class="num">Errors</th>
          <th class="num">Mean(ms)</th>
          <th class="num">P95(ms)</th>
          <th class="num">Max(ms)</th>
          <th class="num">Stddev</th>
          <th class="num">Total(ms)</th>
        </tr>
      </thead>
      <tbody>${trs}</tbody>
    </table>`;
  }

  function renderAgentTrends(trends) {
    const box = document.getElementById("statements-agents-box");
    if (!box) return;
    if (!trends || trends.length === 0) {
      box.innerHTML = `<div class="empty">当前窗口内暂无跨 Agent 采样</div>`;
      return;
    }
    box.innerHTML = trends
      .map((a) => {
        const spark = buildSparklineSvg(a.buckets);
        return `<div class="agent-trend-card">
          <div class="agent-trend-head">
            <div>
              <strong>${esc(a.agent_id)}</strong>
              <span class="badge mono">${esc(a.client || "-")}</span>
            </div>
            ${trendBadge(a.trend_direction, a.delta_pct)}
          </div>
          <div class="agent-trend-body">
            <div class="agent-trend-stats mono">
              <span>Calls: <strong>${a.total_calls}</strong></span>
              <span>Err: <strong class="${a.error_count > 0 ? "c-red" : ""}">${a.error_count}</strong></span>
              <span>P50: <strong>${Number(a.p50_time_ms || 0).toFixed(1)}ms</strong></span>
              <span>P95: <strong>${Number(a.p95_time_ms || 0).toFixed(1)}ms</strong></span>
              <span>Max: <strong>${Number(a.max_time_ms || 0).toFixed(1)}ms</strong></span>
            </div>
            <div class="agent-trend-spark ${a.trend_direction === "degrading" ? "c-red" : a.trend_direction === "improving" ? "c-green" : ""}">
              ${spark}
            </div>
          </div>
        </div>`;
      })
      .join("");
  }

  async function loadStatementsReport() {
    try {
      const url = `/api/v1/sessions/tool-stats?window_secs=${sessionsState.stmtWindowSecs}&top_n=10&buckets=8&sort_by=${encodeURIComponent(sessionsState.stmtSortBy)}`;
      const resp = await fetch(url, { headers: buildAuthHeaders() });
      if (!resp.ok) return;
      const rep = unwrapEnvelope(await resp.json());
      const badge = document.getElementById("statements-summary-badge");
      if (badge) {
        badge.textContent = `${rep.total_events || 0} 事件 · ${(rep.agent_p95_trends || []).length} Agent`;
      }
      renderStatementsTools(rep.top_slow_tools || []);
      renderAgentTrends(rep.agent_p95_trends || []);
    } catch (e) {
      console.warn("[Statements] fetch failed:", e);
    }
  }

  // ─── Phase 89: 会话维度 Top-N 排行 + 实时洞察 + 健康分 ────────────────

  function healthTone(score) {
    if (score >= 80) return "c-green";
    if (score >= 60) return "c-orange";
    return "c-red";
  }

  function fmtMetric(value, unit) {
    const v = Number(value || 0);
    if (unit === "ms") return `${v.toFixed(1)}ms`;
    if (unit === "秒") return `${Math.round(v)}s`;
    return `${Math.round(v)}`;
  }

  function renderDashboardKpis(dash) {
    const box = document.getElementById("dashboard-kpi-row");
    if (!box) return;
    const score = dash.health ? Number(dash.health.score || 0) : 0;
    const deductions = (dash.health && dash.health.deductions) || [];
    const healthTitle = [dash.health ? dash.health.formula : ""]
      .concat(deductions.map((d) => `· ${d}`))
      .filter(Boolean)
      .join("\n");
    const items = [
      { label: "会话总数", value: dash.total_sessions || 0, cls: "", title: "" },
      { label: "活跃", value: dash.active_sessions || 0, cls: "c-green", title: "" },
      {
        label: "错误会话",
        value: dash.error_sessions || 0,
        cls: (dash.error_sessions || 0) > 0 ? "c-red" : "",
        title: "",
      },
      {
        label: "停滞会话",
        value: dash.stalled_sessions || 0,
        cls: (dash.stalled_sessions || 0) > 0 ? "c-orange" : "",
        title: "",
      },
      { label: "健康分", value: `${score}/100`, cls: healthTone(score), title: healthTitle },
      {
        label: "洞察",
        value: (dash.insights || []).length,
        cls: (dash.insights || []).length > 0 ? "c-orange" : "",
        title: "",
      },
    ];
    box.innerHTML = items
      .map(
        (it) => `<div class="summary-kpi" title="${esc(it.title)}">
          <span class="sk-label">${esc(it.label)}</span>
          <span class="sk-val ${it.cls}">${esc(String(it.value))}</span>
        </div>`
      )
      .join("");
  }

  function renderDashboardRankTabs(dash) {
    const box = document.getElementById("dashboard-rank-tabs");
    if (!box) return;
    const boards = dash.rankings || [];
    box.innerHTML = boards
      .map(
        (b) =>
          `<button type="button" class="rank-tab ${b.dim === sessionsState.dashDim ? "active" : ""}" data-dim="${esc(
            b.dim
          )}">${esc(b.label)}</button>`
      )
      .join("");
    box.querySelectorAll(".rank-tab").forEach((btn) => {
      btn.addEventListener("click", () => {
        sessionsState.dashDim = btn.dataset.dim || "slowest";
        renderDashboard();
      });
    });
  }

  function renderDashboardRank(dash) {
    const box = document.getElementById("dashboard-rank-box");
    if (!box) return;
    const boards = dash.rankings || [];
    const board = boards.find((b) => b.dim === sessionsState.dashDim) || boards[0];
    if (!board) {
      box.innerHTML = `<div class="empty">暂无排行数据</div>`;
      return;
    }
    if (!board.entries || board.entries.length === 0) {
      box.innerHTML = `<div class="empty">当前窗口内暂无会话数据</div>`;
      return;
    }
    const trs = board.entries
      .map(
        (e) => `<tr>
          <td class="mono num">${e.rank}</td>
          <td class="mono">${esc(String(e.session_id).slice(0, 12))}<div class="muted" style="font-size:10px;">${esc(
            e.agent_id
          )}</div></td>
          <td>${esc(e.client || "-")}</td>
          <td class="mono num"><strong>${esc(fmtMetric(e.metric_value, board.metric_unit))}</strong><div class="muted" style="font-size:10px;">${esc(
            e.metric_label
          )}</div></td>
          <td class="mono num">${e.event_count || 0}</td>
          <td class="mono num ${(e.error_count || 0) > 0 ? "c-red" : ""}">${e.error_count || 0}</td>
          <td class="mono num">${Number(e.p95_elapsed_ms || 0).toFixed(1)}</td>
          <td class="mono num">${e.idle_secs || 0}s</td>
          <td>${esc(e.watermark || "-")}</td>
        </tr>`
      )
      .join("");
    box.innerHTML = `<table class="statements-table">
      <thead>
        <tr>
          <th class="num">#</th>
          <th>会话 / Agent</th>
          <th>客户端</th>
          <th class="num">${esc(board.metric_label)}</th>
          <th class="num">事件</th>
          <th class="num">失败</th>
          <th class="num">P95(ms)</th>
          <th class="num">静默</th>
          <th>水位</th>
        </tr>
      </thead>
      <tbody>${trs}</tbody>
    </table>`;
  }

  function renderDashboardInsights(dash) {
    const box = document.getElementById("dashboard-insights-box");
    if (!box) return;
    const list = dash.insights || [];
    if (list.length === 0) {
      box.innerHTML = `<div class="empty">当前窗口无异常洞察</div>`;
      return;
    }
    box.innerHTML = list
      .map((i) => {
        const sev = i.severity || "info";
        const badge = sev === "critical" ? "badge-err" : sev === "warn" ? "badge-warn" : "badge-ok";
        const refs = (i.refs || [])
          .slice(0, 4)
          .map((r) => `<span class="badge mono">${esc(String(r).slice(0, 12))}</span>`)
          .join(" ");
        return `<div class="insight-item sev-${esc(sev)}">
          <div class="insight-head">
            <span class="badge ${badge}">${esc(i.rule_id)}</span>
            <strong class="insight-title">${esc(i.title)}</strong>
            <span class="muted">${esc(i.scope || "")}</span>
          </div>
          <div class="insight-evidence"><span class="muted">证据</span> ${esc(i.evidence)}</div>
          <div class="insight-prescription"><span class="muted">处方</span> ${esc(i.prescription)}</div>
          ${refs ? `<div class="insight-refs">${refs}</div>` : ""}
        </div>`;
      })
      .join("");
  }

  function renderDashboard() {
    const dash = sessionsState.dash;
    if (!dash) return;
    const badge = document.getElementById("dashboard-summary-badge");
    if (badge) {
      badge.textContent = `${dash.total_sessions || 0} 会话 · ${(dash.rankings || []).length} 榜 · ${
        (dash.insights || []).length
      } 洞察`;
    }
    renderDashboardKpis(dash);
    renderDashboardRankTabs(dash);
    renderDashboardRank(dash);
    renderDashboardInsights(dash);
    const raw = document.getElementById("dashboard-raw-box");
    if (raw) {
      raw.innerHTML = `<pre class="md-pre">${esc(JSON.stringify(dash, null, 2))}</pre>`;
    }
  }

  function applyDashboard(dash) {
    if (!dash) return;
    sessionsState.dash = dash;
    renderDashboard();
  }

  async function fetchDashboard() {
    try {
      const url = `/api/v1/sessions/dashboard?ttl_secs=${sessionsState.ttlSecs}&limit=50&top_n=${sessionsState.dashTopN}`;
      const resp = await fetch(url, { headers: buildAuthHeaders() });
      if (!resp.ok) return;
      applyDashboard(unwrapEnvelope(await resp.json()));
    } catch (e) {
      console.warn("[Dashboard] fetch failed:", e);
    }
  }

  // SSE 不可用时的降级轮询（视图守卫 + 连接守卫，避免空转）
  let dashboardFallbackTimer = null;
  function ensureDashboardFallback() {
    if (dashboardFallbackTimer) return;
    dashboardFallbackTimer = setInterval(() => {
      if (sessionsState.connected) return;
      const active = document.querySelector(".view.active");
      if (!active || active.id !== "view-sessions") return;
      fetchDashboard();
    }, 5000);
  }

  function bindSessionControls() {
    const ttlSel = document.getElementById("sessions-ttl-select");
    const statusSel = document.getElementById("sessions-status-filter");
    const refreshBtn = document.getElementById("btn-sessions-refresh");
    const stmtWinSel = document.getElementById("statements-window-select");
    const stmtSortSel = document.getElementById("statements-sort-select");
    const stmtRefreshBtn = document.getElementById("btn-statements-refresh");
    const dashTopSel = document.getElementById("dashboard-topn-select");
    const dashRefreshBtn = document.getElementById("btn-dashboard-refresh");

    if (ttlSel && !ttlSel.dataset.bound) {
      ttlSel.dataset.bound = "1";
      ttlSel.addEventListener("change", () => {
        sessionsState.ttlSecs = Number(ttlSel.value || 60);
        connectSessionsSSE();
        fetchDashboard();
      });
    }
    if (statusSel && !statusSel.dataset.bound) {
      statusSel.dataset.bound = "1";
      statusSel.addEventListener("change", () => {
        sessionsState.statusFilter = statusSel.value || "all";
        renderSessions();
      });
    }
    if (refreshBtn && !refreshBtn.dataset.bound) {
      refreshBtn.dataset.bound = "1";
      refreshBtn.addEventListener("click", () => {
        fetchSnapshotFallback();
        connectSessionsSSE();
        loadStatementsReport();
        fetchDashboard();
      });
    }
    if (stmtWinSel && !stmtWinSel.dataset.bound) {
      stmtWinSel.dataset.bound = "1";
      stmtWinSel.addEventListener("change", () => {
        sessionsState.stmtWindowSecs = Number(stmtWinSel.value || 3600);
        loadStatementsReport();
      });
    }
    if (stmtSortSel && !stmtSortSel.dataset.bound) {
      stmtSortSel.dataset.bound = "1";
      stmtSortSel.addEventListener("change", () => {
        sessionsState.stmtSortBy = stmtSortSel.value || "p95";
        loadStatementsReport();
      });
    }
    if (stmtRefreshBtn && !stmtRefreshBtn.dataset.bound) {
      stmtRefreshBtn.dataset.bound = "1";
      stmtRefreshBtn.addEventListener("click", () => {
        loadStatementsReport();
      });
    }
    if (dashTopSel && !dashTopSel.dataset.bound) {
      dashTopSel.dataset.bound = "1";
      dashTopSel.addEventListener("change", () => {
        sessionsState.dashTopN = Number(dashTopSel.value || 5);
        fetchDashboard();
      });
    }
    if (dashRefreshBtn && !dashRefreshBtn.dataset.bound) {
      dashRefreshBtn.dataset.bound = "1";
      dashRefreshBtn.addEventListener("click", () => {
        fetchDashboard();
      });
    }
  }

  window.reconnectSessionsSSE = function () {
    connectSessionsSSE();
    loadStatementsReport();
    fetchDashboard();
  };

  window.loadActiveSessionsView = function () {
    bindSessionControls();
    loadStatementsReport();
    fetchDashboard();
    ensureDashboardFallback();
    if (!sessionsState.es || sessionsState.es.readyState === 2) {
      connectSessionsSSE();
    } else {
      renderSessions();
    }
  };
})();
