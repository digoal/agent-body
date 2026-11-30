// Phase 87: 活跃会话实时视图 (pg_stat_activity 灵感) — SSE 增量渲染 + 父子会话树 + 折叠调用流

(function () {
  const sessionsState = {
    map: new Map(),
    es: null,
    ttlSecs: 60,
    statusFilter: "all",
    connected: false,
    expandedLogs: new Set(),
    stmtWindowSecs: 3600,
    stmtSortBy: "p95",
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
      const resp = await fetch(`/api/v1/sessions/active?ttl_secs=${sessionsState.ttlSecs}&limit=50`);
      if (!resp.ok) return;
      const data = await resp.json();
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

    if (typeof EventSource === "undefined") {
      updateConnBadge(false, "浏览器不支持 SSE");
      fetchSnapshotFallback();
      return;
    }

    const url = `/api/v1/sessions/stream?ttl_secs=${sessionsState.ttlSecs}&limit=50`;
    const es = new EventSource(url);
    sessionsState.es = es;

    es.onopen = () => {
      sessionsState.connected = true;
      updateConnBadge(true, "SSE 实时连接");
    };

    es.onmessage = (ev) => {
      if (!ev.data) return;
      try {
        const msg = JSON.parse(ev.data);
        if (msg.type === "snapshot") {
          sessionsState.map.clear();
          for (const row of msg.sessions || []) {
            sessionsState.map.set(row.session_id, row);
          }
          renderSessions();
        } else if (msg.type === "delta" && msg.session) {
          sessionsState.map.set(msg.session.session_id, msg.session);
          renderSessions();
        } else if (msg.type === "gone" && msg.session_id) {
          sessionsState.map.delete(msg.session_id);
          renderSessions();
        }
      } catch (e) {
        console.warn("[Sessions] SSE parse error:", e);
      }
    };

    es.onerror = () => {
      sessionsState.connected = false;
      updateConnBadge(false, "SSE 重连中...");
    };
  }

  // ─── Phase 88: pg_stat_statements 慢工具 Top-N & 跨 Agent P95 趋势 ────────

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
      const url = `/api/v1/sessions/statements?window_secs=${sessionsState.stmtWindowSecs}&top_n=10&buckets=8&sort_by=${encodeURIComponent(sessionsState.stmtSortBy)}`;
      const resp = await fetch(url);
      if (!resp.ok) return;
      const rep = await resp.json();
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

  function bindSessionControls() {
    const ttlSel = document.getElementById("sessions-ttl-select");
    const statusSel = document.getElementById("sessions-status-filter");
    const refreshBtn = document.getElementById("btn-sessions-refresh");
    const stmtWinSel = document.getElementById("statements-window-select");
    const stmtSortSel = document.getElementById("statements-sort-select");
    const stmtRefreshBtn = document.getElementById("btn-statements-refresh");

    if (ttlSel && !ttlSel.dataset.bound) {
      ttlSel.dataset.bound = "1";
      ttlSel.addEventListener("change", () => {
        sessionsState.ttlSecs = Number(ttlSel.value || 60);
        connectSessionsSSE();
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
  }

  window.loadActiveSessionsView = function () {
    bindSessionControls();
    loadStatementsReport();
    if (!sessionsState.es || sessionsState.es.readyState === 2) {
      connectSessionsSSE();
    } else {
      renderSessions();
    }
  };
})();
