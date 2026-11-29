// Phase 87: 活跃会话实时视图 (pg_stat_activity 灵感) — SSE 增量渲染 + 父子会话树 + 折叠调用流

(function () {
  const sessionsState = {
    map: new Map(),
    es: null,
    ttlSecs: 60,
    statusFilter: "all",
    connected: false,
    expandedLogs: new Set(),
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
            <span class="mono" style="margin-left:auto;">${fmtTime(row.last_event_at)}</span>
          </div>

          <div class="session-current mono">
            <span class="muted">当前:</span> ${esc(row.current_action || "-")}
            ${row.current_tool ? ` → <strong>${esc(row.current_tool)}</strong>` : ""}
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

  function bindSessionControls() {
    const ttlSel = document.getElementById("sessions-ttl-select");
    const statusSel = document.getElementById("sessions-status-filter");
    const refreshBtn = document.getElementById("btn-sessions-refresh");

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
      });
    }
  }

  window.loadActiveSessionsView = function () {
    bindSessionControls();
    if (!sessionsState.es || sessionsState.es.readyState === 2) {
      connectSessionsSSE();
    } else {
      renderSessions();
    }
  };
})();
