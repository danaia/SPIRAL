(() => {
  const get = id => document.getElementById(id);
  const panel = get("workspace-dashboard");
  const timeline = get("dashboard-timeline");
  const graph = get("dashboard-graph");
  const nodes = get("dashboard-nodes");
  const canvas = get("dashboard-edges");
  const replay = get("dashboard-replay");
  const scrubber = get("dashboard-scrubber");
  const live = get("dashboard-live");
  const roleLabels = { orchestrator: "Orchestrator", builder: "Builder", tester: "Tester" };
  const lanes = { orchestrator: 2, builder: 3, tester: 4 };
  const clock = new Intl.DateTimeFormat(undefined, { hour: "2-digit", minute: "2-digit", second: "2-digit", hourCycle: "h23" });
  const runDate = new Intl.DateTimeFormat(undefined, { month: "short", day: "numeric", hour: "2-digit", minute: "2-digit" });
  const invoke = (name, args) => window.__TAURI__.core.invoke(name, args);
  let folder = "";
  let run = null;
  let requested = null;
  let events = [];
  let settings = null;
  let following = true;
  let selected = -1;
  let revision = 0;
  let refreshing = false;
  let pendingRefresh = false;
  let graphNodes = new Map();
  let reviewId = null;
  let timer;

  function element(tag, className, content) {
    const node = document.createElement(tag);
    if (className) node.className = className;
    if (content != null) node.textContent = content;
    return node;
  }

  function setTab(dashboard, focus = false) {
    for (const [isDashboard, tab, section] of [
      [false, get("workspace-run-tab"), get("workspace-run")],
      [true, get("workspace-dashboard-tab"), panel],
    ]) {
      const visible = isDashboard === dashboard;
      tab.setAttribute("aria-selected", String(visible));
      tab.tabIndex = visible ? 0 : -1;
      section.hidden = !visible;
      if (visible && focus) tab.focus();
    }
    document.dispatchEvent(new CustomEvent("spiral-workspace-tab", { detail: { dashboard } }));
    clearInterval(timer);
    if (dashboard) {
      void refresh(true);
      timer = setInterval(refresh, 650);
    }
  }

  for (const [id, isDashboard] of [["workspace-run-tab", false], ["workspace-dashboard-tab", true]]) {
    const tab = get(id);
    tab.addEventListener("click", () => setTab(isDashboard));
    tab.addEventListener("keydown", event => {
      if (!["ArrowLeft", "ArrowRight", "Home", "End"].includes(event.key)) return;
      event.preventDefault();
      setTab(event.key === "End" || (event.key !== "Home" && !isDashboard), true);
    });
  }

  function reset() {
    revision++;
    run = null;
    events = [];
    selected = -1;
    settings = null;
    get("learning").hidden = true;
    get("learning-stats").replaceChildren();
    get("dashboard-settings-open").disabled = true;
    render();
  }

  function inspect(index, scroll = true, focus = false) {
    if (index < 0 || index >= events.length) return;
    following = false;
    selected = index;
    render(scroll);
    if (focus) timeline.querySelector('[aria-pressed="true"]')?.focus({ preventScroll: true });
  }

  live.addEventListener("click", () => {
    if (following && requested === null && run) {
      following = false;
      render();
      return;
    }
    requested = null;
    following = true;
    replay.value = "";
    reset();
    void refresh(true);
  });

  replay.addEventListener("change", () => {
    requested = replay.value || null;
    following = !requested;
    reset();
    void refresh(true);
  });

  scrubber.addEventListener("input", () => inspect(Number(scrubber.value)));
  get("dashboard-previous").addEventListener("click", () => inspect(selected - 1));
  get("dashboard-next").addEventListener("click", () => inspect(selected + 1));
  get("folder").addEventListener("change", () => { if (!panel.hidden) void refresh(true); });

  function updateReplay(recent) {
    const key = JSON.stringify(recent);
    if (replay.dataset.options !== key) {
      replay.dataset.options = key;
      replay.replaceChildren(new Option("Recent runs", ""), ...recent.map(item => (
        new Option(runDate.format(item.started), item.id)
      )));
    }
    replay.value = requested ?? "";
  }

  async function refresh(full = false) {
    if (panel.hidden || !window.__TAURI__) return;
    const nextFolder = get("folder").value.trim();
    if (folder !== nextFolder) {
      folder = nextFolder;
      requested = null;
      following = true;
      updateReplay([]);
      reset();
    }
    if (refreshing) {
      pendingRefresh ||= full;
      return;
    }
    refreshing = true;
    const epoch = revision;
    const status = get("dashboard-status");
    try {
      let cursor = full ? 0 : events.at(-1)?.cursor ?? 0;
      let received = [];
      let snapshot;
      do {
        snapshot = await invoke("dashboard_snapshot", { folder, selected: requested, after: cursor });
        if (epoch !== revision || panel.hidden) return;
        if (!snapshot) break;
        if (snapshot.selected !== run && cursor !== 0 && received.length === 0) {
          cursor = 0;
          full = true;
          continue;
        }
        received.push(...snapshot.events);
        cursor = snapshot.events.at(-1)?.cursor ?? cursor;
      } while (snapshot.more);
      if (!snapshot) {
        status.textContent = "Choose a work folder to view its activity.";
        return;
      }
      const differentRun = run !== snapshot.selected;
      const focusedCursor = events[selected]?.cursor;
      if (differentRun || full) events = [];
      run = snapshot.selected;
      const previousCount = events.length;
      events.push(...received);
      settings = snapshot.settings;
      showLearning(snapshot.learning);
      updateReplay(snapshot.recent);
      get("dashboard-settings-open").disabled = false;
      status.textContent = requested || (!snapshot.active && run) ? "Recorded run"
        : snapshot.active && panel.dataset.runtime === "stale" ? "Agent connection interrupted · showing recorded activity"
        : snapshot.active ? "Following the current run." : "Ready for the next run.";
      live.disabled = !snapshot.active && !run;
      if (following) selected = events.length - 1;
      else if (focusedCursor && !differentRun) selected = Math.max(0, events.findIndex(event => event.cursor === focusedCursor));
      else if (selected < 0 && events.length) selected = 0;
      if (differentRun || full || previousCount !== events.length) render(following);
    } catch {
      status.textContent = events.length ? "Updates interrupted · showing last received events" : "Activity unavailable";
    } finally {
      refreshing = false;
      if (pendingRefresh) {
        pendingRefresh = false;
        void refresh(true);
      }
    }
  }

  function renderTimeline(scroll) {
    const activeElement = document.activeElement;
    const focusCursor = timeline.contains(activeElement) ? activeElement.dataset.cursor : null;
    const scroller = timeline.parentElement;
    const top = scroller.scrollTop;
    const first = Math.max(0, Math.min(selected - 60, events.length - 100));
    const visible = events.slice(first, first + 100);
    timeline.replaceChildren(...visible.map((event, position) => {
      const index = first + position;
      const row = element("li", "dashboard-row");
      const time = element("time", "", clock.format(event.at));
      time.dateTime = new Date(event.at).toISOString();
      const button = element("button", "dashboard-event", event.title);
      button.type = "button";
      button.style.setProperty("--lane", lanes[event.role] || 2);
      button.dataset.kind = event.kind;
      button.dataset.cursor = String(event.cursor);
      button.setAttribute("aria-pressed", String(index === selected));
      button.setAttribute("aria-label", `${roleLabels[event.role] || "Runtime"} · ${event.title} · ${time.textContent}`);
      button.addEventListener("click", () => inspect(index, false, true));
      button.addEventListener("keydown", e => {
        if (!["ArrowDown", "ArrowUp"].includes(e.key)) return;
        e.preventDefault();
        inspect(index + (e.key === "ArrowDown" ? 1 : -1), true, true);
      });
      row.append(time, button);
      return row;
    }));
    const active = timeline.querySelector('[aria-pressed="true"]');
    const focused = focusCursor && [...timeline.querySelectorAll("button")].find(button => button.dataset.cursor === focusCursor);
    if (focused) focused.focus({ preventScroll: true });
    scroller.scrollTop = top;
    if (scroll && active) {
      const row = active.parentElement;
      const container = scroller.getBoundingClientRect();
      const box = row.getBoundingClientRect();
      if (box.bottom > container.bottom) scroller.scrollTop += box.bottom - container.bottom;
      if (box.top < container.top) scroller.scrollTop -= container.top - box.top;
    }
    get("dashboard-empty").hidden = events.length > 0;
  }

  function showLearning(summary) {
    get("learning").hidden = !summary;
    if (!summary) return;
    const mode = get("learning-mode");
    mode.textContent = !settings.enabled ? "Next run · graph off" :
      "Next run · " + (config.advisor ? "advisor " + config.advisor.model : "advisor off");
    const counts = [
      [summary.available, "Verified lessons", summary.shared + " shared"],
      [summary.excluded, "Excluded", "Rejected or archived"],
      [summary.first_pass, "First pass", "Of " + summary.completed + " verified tasks"],
      [summary.repaired, "After repair", "Verified tasks"],
    ];
    get("learning-stats").replaceChildren(...counts.map(([value, label, hint]) => {
      const stat = element("div");
      stat.append(element("strong", "", String(value)), element("span", "", label), element("small", "", hint));
      return stat;
    }));
  }

  function showPath(recorded, task) {
    const path = get("learning-path");
    const stages = [
      ["Recalled", ["retrieval"]], ["Failed checks", ["check_failed"]], ["Repairs", ["repair"]],
      ["Advisor", ["advisor"]], ["Passed checks", ["check_passed"]], ["Verified", ["lesson"]], ["Paused", ["paused"]],
    ];
    const activity = recorded.filter(item => task && item.task === task);
    const links = [];
    for (const [label, kinds] of stages) {
      const matches = activity.filter(item => kinds.includes(item.kind) &&
        (item.kind !== "retrieval" || item.node) && (!item.kind.startsWith("check_") || item.node));
      if (!matches.length) continue;
      const last = matches.at(-1);
      const button = element("button", "", label + (["advisor","paused"].includes(last.kind) ? "" : " · " + matches.length));
      button.type = "button";
      button.title = last.title;
      button.dataset.kind = last.kind;
      button.setAttribute("aria-label", label + " — inspect " + last.title);
      button.addEventListener("click", () => inspect(events.indexOf(last)));
      links.push(button);
    }
    path.replaceChildren(element("span", "", links.length ? "Task so far" :
      !settings ? "" : !settings.enabled ? "Enable graph mode and approve checks in Settings to learn from verified work." :
      "A lesson is saved when the Tester’s assignment passes every approved check."), ...links);
  }

  function renderGraph() {
    const focus = nodes.contains(document.activeElement) ? document.activeElement.dataset.node : null;
    const event = events[selected];
    const recorded = events.slice(0, selected + 1);
    const linked = event?.node && recorded.findLast(item => item.task && item.node === event.node);
    const task = event?.task || linked?.task || recorded.findLast(item => item.task)?.task;
    showPath(recorded, task);
    const eligible = recorded.filter(item => item.task === task &&
      item.node && ["task", "retrieval", "handoff", "repair", "advisor", "paused", "check_passed", "check_failed", "lesson"].includes(item.kind));
    const root = eligible.find(item => item.kind === "task");
    const results = eligible.filter(item => item.kind !== "task").slice(-14);
    const byId = new Map((root ? [root, ...results] : results).map(item => [item.node, item]));
    const indexByCursor = new Map(events.map((item, index) => [item.cursor, index]));
    graphNodes = new Map();
    nodes.replaceChildren(...[...byId.values()].map(item => {
      const button = element("button", "dashboard-node");
      button.type = "button";
      button.dataset.kind = item.kind;
      button.dataset.node = item.node;
      button.setAttribute("aria-pressed", String(item.node === event?.node));
      const label = item.kind === "task" ? "Task" : item.kind === "retrieval" ? "Recalled lesson"
        : item.kind === "advisor" ? "Guidance" : item.kind === "paused" ? "Needs input" : item.kind === "lesson" ? "Project learning" : item.kind.startsWith("check") ? "Verification" : item.kind === "repair" ? "Repair" : "Handoff";
      button.append(element("small", "", label), element("span", "", item.kind === "task"
        ? item.detail.slice(0, 90) || item.title : item.title));
      button.addEventListener("click", () => inspect(indexByCursor.get(item.cursor)));
      graphNodes.set(item.node, { item, button });
      return button;
    }));
    get("dashboard-graph-empty").hidden = byId.size > 0;
    if (focus) graphNodes.get(focus)?.button.focus({ preventScroll: true });
    drawEdges();
  }

  function drawEdges() {
    const width = nodes.offsetWidth;
    const height = nodes.offsetHeight;
    if (!width || !height) return;
    const scale = window.devicePixelRatio || 1;
    canvas.width = width * scale;
    canvas.height = height * scale;
    canvas.style.width = `${width}px`;
    canvas.style.height = `${height}px`;
    const context = canvas.getContext("2d");
    if (!context) return;
    context.scale(scale, scale);
    const style = getComputedStyle(graph);
    const selectedNode = events[selected]?.node;
    for (const { item, button } of graphNodes.values()) {
      const parent = graphNodes.get(item.parent)?.button || (item.kind !== "task" && graphNodes.get(item.task)?.button);
      if (!parent || parent === button) continue;
      const x1 = parent.offsetLeft + parent.offsetWidth / 2;
      const y1 = parent.offsetTop + parent.offsetHeight;
      const x2 = button.offsetLeft + button.offsetWidth / 2;
      const y2 = button.offsetTop;
      const middle = (y1 + y2) / 2;
      context.strokeStyle = style.getPropertyValue(item.node === selectedNode ? "--success" : "--line-strong").trim();
      context.lineWidth = item.node === selectedNode ? 2 : 1;
      context.beginPath();
      context.moveTo(x1, y1);
      context.bezierCurveTo(x1, middle, x2, middle, x2, y2);
      context.moveTo(x2 - 3, y2 - 4);
      context.lineTo(x2, y2);
      context.lineTo(x2 + 3, y2 - 4);
      context.stroke();
    }
  }

  function render(scroll = false) {
    renderTimeline(scroll);
    renderGraph();
    const event = events[selected];
    live.setAttribute("aria-pressed", String(following));
    live.textContent = following ? "Live" : "Resume live";
    get("dashboard-playback").hidden = following || !events.length;
    scrubber.max = String(Math.max(0, events.length - 1));
    scrubber.value = String(Math.max(0, selected));
    scrubber.setAttribute("aria-valuetext", event ? `Event ${selected + 1} of ${events.length}: ${event.title}` : "No events");
    get("dashboard-previous").disabled = selected <= 0;
    get("dashboard-next").disabled = selected >= events.length - 1;
    get("dashboard-detail-title").textContent = event?.title || "Event details";
    const meta = get("dashboard-detail-meta");
    meta.hidden = !event;
    meta.textContent = event ? `${roleLabels[event.role] || "Runtime"} · ${clock.format(event.at)}` : "";
    get("dashboard-detail").textContent = event ? event.detail : "Select an event or a graph node to inspect it.";
    const review = get("dashboard-review-open");
    review.hidden = !["lesson", "review"].includes(event?.kind) || !event?.node;
  }

  new ResizeObserver(drawEdges).observe(nodes);
  new MutationObserver(drawEdges).observe(document.documentElement, { attributes: true, attributeFilter: ["data-theme"] });
  window.__TAURI__?.event?.listen("spiral-dashboard-update", () => { void refresh(); }).catch(() => {});

  for (const button of document.querySelectorAll("[data-dashboard-close]")) {
    button.addEventListener("click", () => get(button.dataset.dashboardClose).close());
  }

  get("dashboard-settings-open").addEventListener("click", () => {
    if (!settings) return;
    get("dashboard-enabled").checked = settings.enabled;
    get("dashboard-launcher").checked = settings.launcher_required;
    get("dashboard-checks").value = JSON.stringify(settings.checks, null, 2);
    get("dashboard-inputs").value = (settings.inputs || []).join("\n");
    get("dashboard-sdk").value = settings.vulkan_sdk ?? "";
    get("dashboard-model").value = settings.tokenizer_model;
    get("dashboard-tokenizer").value = settings.tokenizer_path;
    get("dashboard-settings-error").textContent = "";
    get("dashboard-settings-dialog").showModal();
  });

  get("dashboard-settings-form").addEventListener("submit", async event => {
    event.preventDefault();
    try {
      const checks = JSON.parse(get("dashboard-checks").value || "[]");
      if (!Array.isArray(checks)) throw new Error("Enter a JSON array of approved checks.");
      await invoke("dashboard_settings", { folder, settings: {
        enabled: get("dashboard-enabled").checked,
        launcher_required: get("dashboard-launcher").checked,
        checks,
        inputs: get("dashboard-inputs").value.split("\n").map(path => path.trim()).filter(Boolean),
        vulkan_sdk: get("dashboard-sdk").value.trim() || null,
        tokenizer_model: get("dashboard-model").value.trim(),
        tokenizer_path: get("dashboard-tokenizer").value.trim(),
      } });
      get("dashboard-settings-dialog").close();
      void refresh(true);
    } catch (error) {
      get("dashboard-settings-error").textContent = String(error);
    }
  });

  get("dashboard-review-open").addEventListener("click", () => {
    reviewId = events[selected]?.node;
    get("dashboard-review-form").reset();
    const latest = events.findLast(event => event.kind === "review" && event.node === reviewId);
    const archived = latest?.title === "Lesson archived";
    get("dashboard-archive").hidden = archived;
    get("dashboard-restore").hidden = !archived;
    get("dashboard-approve").disabled = archived;
    get("dashboard-revoke").disabled = archived;
    get("dashboard-review-error").textContent = "";
    get("dashboard-review-dialog").showModal();
  });

  async function review(publication, archived = null) {
    if (!reviewId) return;
    try {
      await invoke("dashboard_review", { folder, id: reviewId, publication, archived });
      get("dashboard-review-dialog").close();
      void refresh(true);
    } catch (error) {
      get("dashboard-review-error").textContent = String(error);
    }
  }

  get("dashboard-review-form").addEventListener("submit", event => {
    event.preventDefault();
    void review([get("dashboard-problem").value.trim(), get("dashboard-approach").value.trim()]);
  });
  get("dashboard-revoke").addEventListener("click", () => { void review(null); });
  get("dashboard-archive").addEventListener("click", () => { void review(null, true); });
  get("dashboard-restore").addEventListener("click", () => { void review(null, false); });
})();
