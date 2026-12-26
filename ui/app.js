const get = id => document.getElementById(id);
const invoke = (command, args) => {
  if (!window.__TAURI__) throw new Error("Open SPIRAL in the Tauri desktop window.");
  return window.__TAURI__.core.invoke(command, args);
};
const theme = get("theme");
const systemTheme = matchMedia("(prefers-color-scheme: dark)");
const savedTheme = localStorage.getItem("spiral-theme");
theme.value = ["light", "dark"].includes(savedTheme) ? savedTheme : "system";
function applyTheme() {
  document.documentElement.dataset.theme = theme.value === "system"
    ? (systemTheme.matches ? "dark" : "light")
    : theme.value;
}
theme.addEventListener("change", () => {
  localStorage.setItem("spiral-theme", theme.value);
  applyTheme();
});
systemTheme.addEventListener("change", applyTheme);
applyTheme();

const roles = ["orchestrator", "builder", "tester"];
const tabs = [...document.querySelectorAll("[data-role]")];
let role = 0;
let active = false;
let busy = false;
let refreshing = false;
let actionVersion = 0;
let lastError;
const terminalPositions = roles.map(() => ({ top: 0, follow: true }));
let renderedTerminal;
let displayedRun;
get("folder").value = localStorage.getItem("spiral-work-folder") ?? "";
get("blender-mcp").checked = localStorage.getItem("spiral-blender-mcp") === "true";
let profiles = [];
let runProfiles = [];
let renderedProfiles;
let selectedProfiles = new Set();
const profileSummaryLabel = get("profile-summary-label");
const profileLegend = get("profile-legend");
const activeProfileSummary = get("active-profile-summary");
const profileSearch = get("filter-profiles");
const profileList = get("run-profiles");
const importProfilesButton = get("import-profiles");

function saveProfiles() {} // Selection belongs to this application session.
const skillsPageSize = 10;
let skillsPage = 0;
function filterProfiles() {
  const query = profileSearch.value.trim().toLowerCase();
  const rows = [...profileList.children];
  const filtered = rows.filter(row => row.textContent.toLowerCase().includes(query));
  const matches = filtered.length;
  const pages = Math.max(1, Math.ceil(matches / skillsPageSize));
  skillsPage = Math.min(skillsPage, pages - 1);
  const start = skillsPage * skillsPageSize;
  const visible = new Set(filtered.slice(start, start + skillsPageSize));
  for (const row of rows) row.hidden = !visible.has(row);
  const caption = matches ? `Page ${skillsPage + 1} of ${pages}` : "0 results";
  if (get("skills-page").textContent !== caption) get("skills-page").textContent = caption;
  get("skills-prev").disabled = skillsPage === 0;
  get("skills-next").disabled = skillsPage + 1 >= pages;
  get("profile-empty").hidden = matches > 0;
  get("profile-empty").textContent = query ? "No matching skills" : "No skills available";
}
function renderProfiles() {
  const key = JSON.stringify(profiles);
  if (renderedProfiles !== key) {
    renderedProfiles = key;
    profileList.replaceChildren(...profiles.filter(p => p.id !== "general-programming").map(({ id, name }) => {
      const row = document.createElement("div");
      row.className = "skill-row";
      const label = document.createElement("label");
      label.className = "run-option";
      const input = document.createElement("input");
      input.type = "radio";
      input.name = "skill";
      input.value = id;
      input.addEventListener("change", () => {
        selectedProfiles = new Set([id]);
        renderProfiles();
        packPromptDialog.close();
      });
      input.addEventListener("click", () => {
        if (selectedProfiles.has(id)) packPromptDialog.close();
      });
      label.append(input, document.createTextNode(name));
      const remove = document.createElement("button");
      remove.type = "button";
      remove.className = "skill-icon";
      remove.title = "Delete " + name;
      remove.innerHTML = '<svg aria-hidden="true" width="16" height="16" viewBox="0 0 24 24" fill="none" stroke="currentColor" stroke-width="1.7" stroke-linecap="round" stroke-linejoin="round"><path d="M4 6h16M9 6V3h6v3M7 6l1 15h8l1-15M10 10v7m4-7v7"/></svg>';
      remove.setAttribute("aria-label", `Delete ${name}`);
      remove.addEventListener("click", () => action(async () => {
        if (!confirm(`Delete ${name} from Skills?`)) return;
        await invoke("delete_profile", { id });
        profiles = profiles.filter(profile => profile.id !== id);
        selectedProfiles.delete(id);
        renderProfiles();
      }));
      row.append(label, remove);
      return row;
    }));
  }
  filterProfiles();
  for (const input of profileList.querySelectorAll("input")) {
    input.checked = selectedProfiles.has(input.value);
    input.disabled = busy;
  }
  const selected = profiles.find(({ id }) => selectedProfiles.has(id));
  profileSummaryLabel.textContent = selected?.name ?? "No skills selected";
  profileLegend.textContent = active ? "Next run profiles" : "Run profiles";
  activeProfileSummary.hidden = !active;
  if (active) activeProfileSummary.textContent = `Active run · ${runProfiles.map(p => p.name).join(", ") || "No skills selected"}`;
  get("clear-skill").disabled = busy || !selected;
  importProfilesButton.disabled = busy;
}
function showSkillsPage(page) {
  skillsPage = page;
  filterProfiles();
  profileList.parentElement.scrollTop = 0;
}
profileSearch.addEventListener("input", () => showSkillsPage(0));
get("skills-prev").addEventListener("click", () => showSkillsPage(skillsPage - 1));
get("skills-next").addEventListener("click", () => showSkillsPage(skillsPage + 1));
get("clear-skill").addEventListener("click", () => { selectedProfiles.clear(); renderProfiles(); });
for (const name of ["manage", "create"]) {
  get(`skills-${name}-tab`).addEventListener("click", () => {
    for (const tab of ["manage", "create"]) {
      get(`skills-${tab}-tab`).setAttribute("aria-selected", String(tab === name));
      get(`skills-${tab}`).hidden = tab !== name;
    }
  });
}

const packPromptDialog = get("pack-prompt-dialog");
const packPromptText = get("pack-prompt-text");
const packPromptStatus = get("pack-prompt-status");
const copyPackPrompt = get("copy-pack-prompt");

get("open-pack-prompt").addEventListener("click", async () => {
  packPromptStatus.textContent = "";
  packPromptStatus.dataset.error = "false";
  packPromptDialog.showModal();
  if (packPromptText.value) return;
  copyPackPrompt.disabled = true;
  try {
    packPromptText.value = await invoke("profile_pack_prompt");
  } catch (error) {
    packPromptStatus.textContent = String(error);
    packPromptStatus.dataset.error = "true";
  } finally {
    copyPackPrompt.disabled = !packPromptText.value;
  }
});

copyPackPrompt.addEventListener("click", async () => {
  packPromptStatus.dataset.error = "false";
  try {
    if (navigator.clipboard?.writeText) {
      await navigator.clipboard.writeText(packPromptText.value);
    } else {
      packPromptText.focus();
      packPromptText.select();
      if (!document.execCommand("copy")) throw new Error("Copy failed. Select the prompt and copy it manually.");
      packPromptText.setSelectionRange(0, 0);
      copyPackPrompt.focus();
    }
    packPromptStatus.textContent = "Prompt copied.";
  } catch (error) {
    packPromptStatus.textContent = String(error);
    packPromptStatus.dataset.error = "true";
  }
});

let lastCompletion;
let completionSeen = false;
let visibleCompletion;

function chime(event) {
  void invoke("play_chime", { event }).catch(() => {});
}

get("launch-project").addEventListener("click", () => action(() => invoke("launch_project", {
  folder: get("folder").value
})));
// Show the current run's frozen choice, or the selected folder's next-run choice.
// Folder changes can resolve out of order while a path is being typed.
const memoryButton = get("setup-memory");
const learnChange = get("learn-change");
let learningChange = false;
function updateLearnButton() {
  learnChange.disabled = learningChange || busy || !memorySettings || memorySettings.paused;
  learnChange.textContent = learningChange ? "Learning…" : "Learn from last change";
  learnChange.title = memorySettings?.paused ? "Resume memory to learn from changes."
    : "Save a private project note from source changes using a local model.";
}
learnChange.addEventListener("click", async () => {
  const folder = get("folder").value.trim();
  if (learnChange.disabled || folder !== memoryFolder) return;
  const model = config.selections.find(choice => choice.provider === "local")?.model;
  if (!model) return notice("Select a local agent in Models to learn from changes.", true);
  const endpoint = config.endpoint;
  if (!confirm(`Learn from changes in ${folder}?\n\nSend source diff excerpts to ${model} at ${endpoint} and save an unverified note in Project memory. Excerpts can contain private code.`)) return;
  learningChange = true;
  updateLearnButton();
  try {
    const message = await invoke("learn_last_change", { folder, endpoint, model });
    notice(`${message} · ${folder}`);
  } catch (error) {
    notice(String(error), true);
  } finally {
    learningChange = false;
    updateLearnButton();
  }
});
let memoryFolder, memorySettings, memoryRequest = 0, memoryTimer;
function showMemoryState(run) {
  updateLearnButton();
  const enabled = run ? Boolean(run.graph) : memorySettings ? !memorySettings.paused : null;
  memoryButton.disabled = !memorySettings || busy;
  if (enabled === null) {
    delete memoryButton.dataset.state;
    memoryButton.textContent = "Memory";
    memoryButton.title = "Choose a project folder to see its memory settings.";
    return;
  }
  memoryButton.dataset.state = enabled ? "on" : "paused";
  memoryButton.textContent = enabled ? "Memory on" : "Memory paused";
  memoryButton.title = run ? "Current run. Open settings to change the next run." : "Learning settings for this folder";
}

function refreshMemoryChoice(run, reload = false) {
  const folder = get("folder").value.trim();
  if (!reload && memoryFolder === folder) {
    showMemoryState(run);
    return;
  }
  memoryFolder = folder;
  memorySettings = null;
  showMemoryState(run);
  const request = ++memoryRequest;
  clearTimeout(memoryTimer);
  if (!folder || !window.__TAURI__) return;
  memoryTimer = setTimeout(async () => {
    try {
      const settings = await invoke("project_learning_settings", { folder });
      if (request !== memoryRequest || folder !== get("folder").value.trim()) return;
      memorySettings = settings;
      showMemoryState(run);
    } catch {
      if (request === memoryRequest) memoryButton.title = "Unable to read memory settings for this folder.";
    }
  }, 150);
}
memoryButton.addEventListener("click", () => {
  if (memorySettings && memoryFolder === get("folder").value.trim()) {
    window.openLearningSettings(memoryFolder, memorySettings);
  }
});
window.addEventListener("spiral-settings-saved", () => refreshMemoryChoice(null, true));
get("folder").addEventListener("input", () => refreshMemoryChoice(null));

let launcherRequest = 0;
async function refreshLauncher() {
  const request = ++launcherRequest;
  const folder = get("folder").value.trim();
  if (!folder || !window.__TAURI__) {
    get("launch-project").hidden = true;
    return;
  }
  try {
    const kind = await invoke("project_launcher", { folder });
    if (request !== launcherRequest || folder !== get("folder").value.trim()) return;
    const button = get("launch-project");
    button.hidden = !kind;
    button.querySelector("span").textContent = ({
      live: "Open live site", starting: "Starting website…", website: "Launch website", app: "Launch app"
    })[kind] ?? "Launch project";
    button.title = kind === "live" ? "Open the running website without restarting its development server"
      : kind === "starting" ? "Waiting for the development server URL" : "Run start.sh in the project folder";
  } catch {
    if (request === launcherRequest) get("launch-project").hidden = true;
  }
}
get("folder").addEventListener("input", () => {
  get("launch-project").hidden = true;
  void refreshLauncher();
});
get("folder").addEventListener("change", refreshLauncher);
function showCompletion(completion) {
  get("run-complete").hidden = !completion;
  get("outcome-feedback").hidden = !completion;
  if (completionSeen && completion && completion !== lastCompletion) {
    chime("complete");
  }
  completionSeen = true;
  if (completion) lastCompletion = completion;
  if (visibleCompletion === completion) return;
  visibleCompletion = completion;
  get("completion-metrics").hidden = true;
  if (completion) void showMetrics(completion);
}

for (const [id, accepted] of [["accept-outcome", true], ["reject-outcome", false]]) {
  get(id).addEventListener("click", () => action(async () => {
    await invoke("rate_outcome", { completion: visibleCompletion, accepted });
    notice("Outcome feedback saved for future prompts in this project.");
  }));
}

async function showMetrics(completion) {
  try {
    const metrics = await invoke("completion_metrics", { completion });
    if (visibleCompletion !== completion) return;
    const seconds = Math.round(metrics.elapsed_ms / 100) / 10;
    const minutes = Math.floor(seconds / 60);
    const remaining = (seconds % 60).toFixed(1);
    const elapsed = minutes ? `${minutes}m ${remaining}s` : `${remaining}s`;
    get("elapsed-time").textContent = `${elapsed} elapsed`;
    const rate = metrics.output_tokens_per_second;
    get("token-rate").textContent = Number.isFinite(rate) ? `${rate.toFixed(1)} tok/s` : "Token rate unavailable";
    get("completion-metrics").hidden = false;
  } catch (error) {
    if (visibleCompletion === completion) {
      get("elapsed-time").textContent = "Run metrics unavailable";
      get("token-rate").textContent = "";
      get("completion-metrics").hidden = false;
    }
  }
}

function notice(message, error = false) {
  get("notice").textContent = message;
  get("notice").dataset.error = String(error);
}

function controls() {
  updateLearnButton();
  for (const id of ["folder", "choose-folder", "blender-mcp"]) get(id).disabled = busy || active;
  for (const id of ["open-models", "prompt", "attach-images", "launch-project"]) get(id).disabled = busy;
  renderDictationControls(busy);
  for (const id of ["stop", "attach"]) get(id).disabled = busy || !active;
  get("prompt-label").textContent = active ? "Follow-up to" : "Task";
  get("followup-recipient").hidden = !active;
  get("followup-recipient").disabled = busy || !active;
  if (!active) get("followup-recipient").value = "orchestrator";
  get("prompt").placeholder = active ? "Write a follow-up…" : "Describe the task for the agents…";
  get("submit-prompt").textContent = active ? "Queue message" : "Start run";
  for (const button of get("attachment-list").querySelectorAll("button")) button.disabled = busy;
  renderProfiles();
}

const defaults = {
  endpoint: "http://127.0.0.1:1234/v1",
  selections: roles.map(() => ({ provider: "local", model: "qwen/qwen4-35b-a3b" })),
};
get("endpoint").placeholder = defaults.endpoint;
let config = defaults;
try {
  const saved = JSON.parse(localStorage.getItem("spiral-models"));
  if (saved?.selections.length === roles.length) {
    config = saved;
  }
} catch {
  // A malformed saved selection can be replaced in Models.
}
const catalogs = { local: null, openai: null, chatgpt: [] };
const guidance = get("guidance-model");
let automaticGuidance = null;
const guidanceValue = choice => choice ? JSON.stringify({ provider: choice.provider, model: choice.model }) : "";
function fillGuidance(selected = guidance.value) {
  const options = new Map();
  for (const [provider, label] of [["chatgpt", "ChatGPT"], ["openai", "OpenAI API"], ["local", "Local"]]) {
    for (const entry of catalogs[provider] || []) {
      const model = provider === "local" ? entry.id : entry;
      options.set(guidanceValue({provider, model}), label + " · " + model);
    }
  }
  if (selected && selected !== "auto" && !options.has(selected)) options.set(selected, "Reconnect · " + JSON.parse(selected).model);
  guidance.replaceChildren(new Option("Automatic · " + (automaticGuidance || "prefer Astra 6.3"), "auto"), new Option("Off · keep repairs with the team", ""),
    ...Array.from(options, ([value, label]) => new Option(label, value)));
  guidance.value = selected;
}

let authBusy = false;
async function chatgptAuth(action) {
  if (authBusy) return;
  authBusy = true;
  const login = get("chatgpt-login"), logout = get("chatgpt-logout");
  const update = get("chatgpt-refresh");
  update.disabled = login.disabled = logout.disabled = true;
  providerStatus("chatgpt", action === "login" ? "Complete sign-in in your browser…" : action === "logout" ? "Signing out…" : "Refreshing ChatGPT models…");
  try {
    const catalog = await invoke("chatgpt_guidance", { action });
    catalogs.chatgpt = catalog.ids;
    automaticGuidance = catalog.automatic;
    const connected = catalogs.chatgpt.length > 0;
    update.hidden = logout.hidden = !connected;
    login.textContent = connected ? "Reconnect" : "Sign in with ChatGPT";
    const checkedAt = new Date().toLocaleTimeString([], {hour:"numeric",minute:"2-digit"});
    providerStatus("chatgpt", !connected ? "Signed out" : catalog.refreshed
      ? catalogs.chatgpt.length + " models · Updated " + checkedAt
      : "Couldn’t refresh. Showing saved models.", connected && !catalog.refreshed);
    if (action === "logout" && config.advisor?.provider === "chatgpt") {
      config = { ...config, advisor: null };
      localStorage.setItem("spiral-models", JSON.stringify(config));
    }
    fillGuidance(action === "logout" && guidance.value !== "auto" && JSON.parse(guidance.value || "null")?.provider === "chatgpt" ? "auto" : guidance.value);
  } catch (error) {
    providerStatus("chatgpt", String(error), true);
  } finally {
    authBusy = false;
    update.disabled = login.disabled = logout.disabled = false;
  }
}
get("chatgpt-refresh").addEventListener("click", () => chatgptAuth("status"));
get("chatgpt-login").addEventListener("click", () => chatgptAuth("login"));
get("chatgpt-logout").addEventListener("click", () => chatgptAuth("logout"));
const contextFormat = new Intl.NumberFormat();
let localCatalogEndpoint;
const dialog = get("model-dialog");
const modelRows = roles.map((name, index) => {
  const row = get("role-model").content.firstElementChild.cloneNode(true);
  const [provider, model] = row.querySelectorAll("select");
  const context = row.querySelector(".model-context");
  const label = name[0].toUpperCase() + name.slice(1);
  row.querySelector(".role-provider span").textContent = label;
  provider.setAttribute("aria-label", label + " provider");
  model.setAttribute("aria-label", label + " model");
  context.id = name + "-context";
  model.setAttribute("aria-describedby", context.id);
  get("role-models").append(row);
  provider.addEventListener("change", () => fillModels(index));
  model.addEventListener("change", () => showContext(index));
  return { provider, model, context };
});

function showContext(index) {
  const { provider, model, context } = modelRows[index];
  const tokens = provider.value === "local"
    ? catalogs.local?.find(choice => choice.id === model.value)?.contextWindow
    : null;
  context.textContent = tokens ? `${contextFormat.format(tokens)}-token context window` : "";
  context.hidden = !tokens;
}

function fillModels(index, desired = "") {
  const { provider, model } = modelRows[index];
  const available = catalogs[provider.value];
  const ids = provider.value === "local" ? available?.map(choice => choice.id) : available;
  const choices = ids ?? (desired ? [desired] : []);
  model.replaceChildren(new Option("Choose model", ""), ...choices.map(id => new Option(id, id)));
  model.value = choices.includes(desired) ? desired : choices.length === 1 ? choices[0] : "";
  showContext(index);
}

function providerStatus(provider, message, error = false) {
  const element = get(provider + "-status");
  element.textContent = message;
  element.dataset.error = String(error);
}

async function loadModels(provider) {
  const button = get("connect-" + provider);
  const endpoint = get("endpoint").value;
  button.disabled = true;
  providerStatus(provider, "Connecting…");
  try {
    const found = provider === "local"
      ? await invoke("models", { endpoint })
      : await invoke("connect_openai", { apiKey: get("openai-key").value });
    if (provider === "local") {
      if (endpoint !== get("endpoint").value) return;
      localCatalogEndpoint = endpoint;
    }
    catalogs[provider] = found;
    fillGuidance();
    providerStatus(provider, catalogs[provider].length ? "Connected" : "No models found", !catalogs[provider].length);
    for (const [index, row] of modelRows.entries()) {
      if (row.provider.value === provider) fillModels(index, row.model.value);
    }
  } catch (error) {
    providerStatus(provider, String(error), true);
  } finally {
    if (provider === "openai") get("openai-key").value = "";
    button.disabled = false;
  }
}

get("open-models").addEventListener("click", async () => {
  get("endpoint").value = config.endpoint;
  if (localCatalogEndpoint !== config.endpoint) {
    catalogs.local = null;
    providerStatus("local", "");
  }
  for (const [index, choice] of config.selections.entries()) {
    modelRows[index].provider.value = choice.provider;
    fillModels(index, choice.model);
  }
  fillGuidance(config.guidance_off ? "" : config.advisor ? guidanceValue(config.advisor) : "auto");
  dialog.showModal();
  if (window.__TAURI__) {
    void chatgptAuth("status");
    const connected = await invoke("openai_models").catch(() => []);
    if (connected.length && !catalogs.openai) {
      catalogs.openai = connected;
      fillGuidance();
      providerStatus("openai", "Connected");
      modelRows.forEach((row, index) => {
        if (row.provider.value === "openai") fillModels(index, row.model.value);
      });
    }
  }
});
get("connect-local").addEventListener("click", () => loadModels("local"));
get("connect-openai").addEventListener("click", () => loadModels("openai"));
get("endpoint").addEventListener("input", () => {
  catalogs.local = null;
  fillGuidance();
  providerStatus("local", "");
  for (const [index, row] of modelRows.entries()) {
    if (row.provider.value === "local") fillModels(index, row.model.value);
  }
});
get("cancel-models").addEventListener("click", () => dialog.close());
dialog.addEventListener("close", () => { get("openai-key").value = ""; });
get("model-form").addEventListener("submit", event => {
  event.preventDefault();
  const selections = modelRows.map(({ provider, model }) => ({ provider: provider.value, model: model.value }));
  const endpoint = get("endpoint").value.trim();
  if (selections.some(choice => choice.provider === "local") && !endpoint) {
    providerStatus("local", "Enter a model endpoint.", true);
    get("endpoint").focus();
    return;
  }
  config = { endpoint, selections, guidance_off: guidance.value === "", advisor: guidance.value === "auto" ? null : JSON.parse(guidance.value || "null") };
  localStorage.setItem("spiral-models", JSON.stringify(config));
  dialog.close();
  notice(active ? "Model choices saved for the next run." : "Model choices saved.");
});

function updateRoleActivity(snapshot) {
  for (const [index, tab] of tabs.entries()) {
    const agent = snapshot?.agents?.find(item => item.pane_id === snapshot.run.panes[index]);
    const working = (agent?.state ?? agent?.agent_status) === "working";
    tab.toggleAttribute("data-working", working);
    tab.setAttribute("aria-label", working ? tab.textContent + ", working" : tab.textContent);
  }
}

async function refresh() {
  if (refreshing || busy || !window.__TAURI__) return;
  refreshing = true;
  const selected = role;
  const requestedVersion = actionVersion;
  try {
    const dashboard = !get("workspace-dashboard").hidden;
    const snapshot = await invoke("snapshot", { role: selected, dashboard });
    if (requestedVersion !== actionVersion) return;
    get("workspace-dashboard").dataset.runtime = snapshot && !snapshot.agents ? "stale" : "ready";
    updateRoleActivity(snapshot);
    active = Boolean(snapshot);
    runProfiles = snapshot?.run.profiles ?? [];
    controls();
    if (selected !== role) return;
    void restoreSentImages(snapshot?.images);
    showCompletion(snapshot?.completion);
    for (const [id, accepted] of [["accept-outcome", true], ["reject-outcome", false]]) {
      get(id).setAttribute("aria-pressed", String(snapshot?.feedback === accepted));
      get(id).disabled = snapshot?.feedback === accepted;
    }
    if (displayedRun !== snapshot?.run.id) {
      displayedRun = snapshot?.run.id;
      for (const position of terminalPositions) Object.assign(position, { top: 0, follow: true });
      renderedTerminal = undefined;
    }
    const agent = snapshot?.agents?.find(item => item.pane_id === snapshot.run.panes[selected]);
    get("role-status").textContent = !active ? "No active run" : snapshot.error && !snapshot.agents
      ? "Herdr unavailable" : agent?.state ?? agent?.agent_status ?? "Waiting for assignment";
    if (snapshot) {
      get("folder").value = snapshot.run.folder;
      get("blender-mcp").checked = Boolean(snapshot.run.blender_mcp);
    }
    refreshMemoryChoice(snapshot?.run);
    get("project").textContent = snapshot?.run.folder ?? "";
    void refreshLauncher();
    get("empty").hidden = active;
    const output = get("output");
    output.hidden = !active;
    const terminal = agent ? snapshot.terminal : "";
    if (!dashboard && (renderedTerminal?.role !== selected || renderedTerminal.text !== terminal)) {
      const position = terminalPositions[selected];
      renderTerminal(output, terminal);
      renderedTerminal = { role: selected, text: terminal };
      output.scrollTop = position.follow ? output.scrollHeight : position.top;
    }
    if (snapshot?.error && snapshot.error !== lastError) {
      notice(snapshot.error, true);
    } else if (!snapshot?.error && lastError && get("notice").textContent === lastError) {
      notice("");
    }
    lastError = snapshot?.error;
  } catch (error) {
    if (requestedVersion === actionVersion) {
      get("workspace-dashboard").dataset.runtime = "stale";
      updateRoleActivity(null);
      notice(String(error), true);
    }
  } finally {
    refreshing = false;
  }
}

async function action(callback) {
  if (busy) return;
  actionVersion++;
  busy = true;
  controls();
  try {
    await callback();
  } catch (error) {
    notice(String(error), true);
  } finally {
    busy = false;
    controls();
    await refresh();
  }
}

get("output").addEventListener("scroll", event => {
  const output = event.currentTarget;
  if (get("workspace-run").hidden || renderedTerminal?.role !== role) return;
  terminalPositions[role] = {
    top: output.scrollTop,
    follow: output.scrollHeight - output.scrollTop - output.clientHeight < 25,
  };
});

document.addEventListener("spiral-workspace-tab", event => {
  if (event.detail.dashboard) return;
  requestAnimationFrame(() => {
    const output = get("output");
    const position = terminalPositions[role];
    if (!get("workspace-run").hidden && renderedTerminal?.role === role) {
      output.scrollTop = position.follow ? output.scrollHeight : position.top;
    }
  });
  void refresh();
});

tabs.forEach((tab, index) => tab.addEventListener("click", () => {
  role = index;
  controls();
  for (const [i, button] of tabs.entries()) button.setAttribute("aria-pressed", String(i === index));
  if (renderedTerminal?.role !== role) {
    renderedTerminal = undefined;
    get("output").replaceChildren();
  }
  refresh();
}));

get("choose-folder").addEventListener("click", () => action(async () => {
  const folder = await invoke("choose_work_folder", { current: get("folder").value });
  if (folder !== null) {
    get("folder").value = folder;
    refreshMemoryChoice(null);
    get("launch-project").hidden = true;
    localStorage.setItem("spiral-work-folder", folder);
    void refreshLauncher();
  }
}));

async function importProfiles() {
  let imported;
  try {
    imported = await invoke("import_profiles");
  } catch (error) {
    if (!packPromptDialog.open) throw error;
    packPromptStatus.textContent = String(error);
    packPromptStatus.dataset.error = "true";
    return;
  }
  if (!imported.length) return;
  for (const profile of imported) {
    const index = profiles.findIndex(item => item.id === profile.id);
    if (index === -1) profiles.push(profile);
    else profiles[index] = profile;
    selectedProfiles = new Set([profile.id]);
  }
  saveProfiles();
  renderProfiles();
  notice("Skills imported; the last imported pack is selected.");
}

importProfilesButton.addEventListener("click", () => action(importProfiles));

get("setup").addEventListener("submit", event => {
  event.preventDefault();
  if (dictationSession || busy) return;
  const prompt = get("prompt");
  const text = prompt.value.trim();
  if (!text) {
    notice("Enter a message.", true);
    prompt.focus();
    return;
  }

  const recipient = get("followup-recipient").value;
  action(async () => {
    const message = withVideoNotes(text);
    const images = await readUploads();
    if (active) {
      const roleName = tabs[roles.indexOf(recipient)].textContent;
      await invoke("queue", { recipient, message, images });
      notice(`Message queued for ${roleName}.`);
    } else {
      notice("Starting Herdr…");
      const request = {
        ...config, folder: get("folder").value, brief: message, blender_mcp: get("blender-mcp").checked, images,
        profile_ids: [...selectedProfiles],
      };
      await invoke("start", { request });
      runProfiles = profiles.filter(profile => selectedProfiles.has(profile.id));
      active = true;
      chime("start");
      localStorage.setItem("spiral-work-folder", request.folder);
      localStorage.setItem("spiral-blender-mcp", String(request.blender_mcp));
      tabs[0].click();
      notice("Task queued for Orchestrator.");
    }
    prompt.value = "";
    showDictationStatus("");
    clearDraftImages();
    showCompletion(null);
  });
});
get("attach").addEventListener("click", () => action(() => invoke("attach")));
get("stop").addEventListener("click", () => {
  action(async () => {
    await invoke("stop");
    active = false;
    showCompletion(null);
    chime("stop");
    notice("Run stopped.");
  });
});

document.addEventListener("DOMContentLoaded", () => {
  if (window.__TAURI__) {
    void invoke("host_platform").then(os => {
      const name = { macos: "macOS", linux: "Linux" }[os];
      if (!name) return;
      const badge = get("host-platform");
      badge.dataset.os = os;
      badge.dataset.tooltip = `${name} · Supported`;
      badge.setAttribute("aria-label", `Running on ${name}, supported by SPIRAL`);
      badge.hidden = false;
    }).catch(() => {});
    invoke("list_profiles").then(available => {
      const known = new Set(profiles.map(profile => profile.id));
      profiles = [...available.filter(profile => !known.has(profile.id)), ...profiles];
      renderProfiles();
    }).catch(error => notice(String(error), true));
    refresh();
    setInterval(refresh, 850);
  }
});

const historyDialog = get("history-dialog");
get("open-history").addEventListener("click", async () => {
  historyDialog.showModal();
  const list = get("history-list");
  const status = get("history-status");
  list.replaceChildren();
  status.textContent = "Loading history…";
  try {
    const folder = get("folder").value;
    const entries = await invoke("history", { folder });
    status.textContent = entries.length ? "" : "No history found for this work folder.";
    for (const entry of entries) {
      const item = document.createElement("details");
      const heading = document.createElement("summary");
      const title = document.createElement("strong");
      title.textContent = entry.prompt.length > 120 ? entry.prompt.slice(0, 120) + "…" : entry.prompt;
      const date = document.createElement("span");
      date.textContent = `${new Date(Number(entry.timestamp)).toLocaleString()} · ${entry.recipient}`;
      const label = document.createElement("span");
      label.className = "history-label";
      label.append(title, date);
      const chevron = document.createElement("span");
      chevron.className = "history-chevron";
      chevron.setAttribute("aria-hidden", "true");
      heading.append(label, chevron);
      const prompt = document.createElement("p");
      prompt.textContent = entry.prompt;
      const outcome = document.createElement("p");
      outcome.textContent = entry.outcome ? `Later tester report (assignment may differ): ${entry.outcome}` : `No tester report · ${entry.status === "sent" ? "sent" : entry.status}`;
      item.append(heading, prompt, outcome);
      const revert = document.createElement("button");
      revert.type = "button";
      revert.textContent = entry.checkpoint ? "Revert to this point" : "No saved checkpoint";
      revert.disabled = !entry.checkpoint;
      revert.addEventListener("click", async () => {
        if (!confirm("Restore the project files saved at this point? This stops the active run and removes later file changes.")) return;
        list.inert = true;
        status.textContent = "Restoring project…";
        try {
          await invoke("revert_history", { folder, checkpoint: entry.checkpoint });
          status.textContent = "Project restored.";
          await refresh();
        } catch (error) { status.textContent = String(error); }
        finally { list.inert = false; }
      });
      item.append(revert);
      list.append(item);
    }
  } catch (error) { status.textContent = String(error); }
});
get("close-history").addEventListener("click", () => historyDialog.close());

const knowledgeDrawer = get("knowledge-drawer");
const knowledgeFolder = get("knowledge-folder");
const knowledgeStatus = get("knowledge-status");
const knowledgeList = get("knowledge-list");
const knowledgeOutcomes = {
  change: "Learned change · Unverified",
  verified: "Verified",
  repair_requested: "Repair requested",
  user_confirmed: "User confirmed",
  user_rejected: "User rejected",
};
let knowledgeSession = 0;
let knowledgeTimer;
let renderedKnowledge;

function renderKnowledge(project) {
  const previousFolder = knowledgeFolder.textContent;
  knowledgeFolder.textContent = project?.folder ?? "";
  knowledgeFolder.hidden = !project;
  const entries = [
    ...(project?.changes ?? []).map(note => ({
      outcome: "change", run: "change", report: note.id, timestamp: note.created,
      approach: note.body, task: note.source,
    })),
    ...(project?.entries ?? []),
  ].sort((a, b) => (b.timestamp ?? 0) - (a.timestamp ?? 0));
  knowledgeStatus.textContent = !project ? "Choose a work folder to see its memory."
    : entries.length ? "" : "No memories recorded for this work folder yet.";

  const openEntries = new Set(previousFolder === project?.folder
    ? [...knowledgeList.querySelectorAll("details[open]")].map(entry => entry.dataset.id)
    : []);
  const focusedEntry = document.activeElement?.closest("#knowledge-list details");
  let nextFocus;
  const rows = entries.map(entry => {
    const row = document.createElement("li");
    const details = document.createElement("details");
    details.dataset.id = `${entry.run}/${entry.report}`;
    details.open = openEntries.has(details.dataset.id);
    const summary = document.createElement("summary");
    if (previousFolder === project.folder && focusedEntry?.dataset.id === details.dataset.id) {
      nextFocus = summary;
    }
    const label = document.createElement("span");
    label.className = "knowledge-outcome";
    label.dataset.outcome = entry.outcome;
    label.textContent = knowledgeOutcomes[entry.outcome];
    const meta = document.createElement("span");
    meta.className = "knowledge-meta";
    meta.append(label);
    if (entry.timestamp != null) {
      const date = new Date(entry.timestamp);
      if (!Number.isNaN(date.getTime())) {
        const time = document.createElement("time");
        time.dateTime = date.toISOString();
        time.textContent = date.toLocaleString();
        meta.append(time);
      }
    }
    const approach = document.createElement("strong");
    approach.textContent = entry.approach;
    summary.append(meta, approach);
    const context = document.createElement("dl");
    for (const [name, value] of [[entry.outcome === "change" ? "Source" : "Task", entry.task], ["Tester evidence", entry.evidence]]) {
      if (!value) continue;
      const term = document.createElement("dt");
      term.textContent = name;
      const description = document.createElement("dd");
      description.textContent = value;
      context.append(term, description);
    }
    details.append(summary, context);
    row.append(details);
    return row;
  });
  knowledgeList.replaceChildren(...rows);
  nextFocus?.focus({ preventScroll: true });
}

async function refreshKnowledge(session) {
  try {
    const project = await invoke("knowledge_activity", { folder: get("folder").value });
    if (!knowledgeDrawer.open || session !== knowledgeSession) return;
    const key = JSON.stringify(project);
    if (key !== renderedKnowledge) {
      renderKnowledge(project);
      renderedKnowledge = key;
    }
  } catch (error) {
    if (!knowledgeDrawer.open || session !== knowledgeSession) return;
    renderKnowledge(null);
    renderedKnowledge = undefined;
    knowledgeStatus.textContent = String(error);
  }
  if (knowledgeDrawer.open && session === knowledgeSession) {
    knowledgeTimer = setTimeout(() => refreshKnowledge(session), 3000);
  }
}

window.addEventListener("spiral-memory-cleared", () => {
  knowledgeSession++;
  renderKnowledge(null);
  renderedKnowledge = undefined;
});
get("open-knowledge").addEventListener("click", () => {
  renderKnowledge(null);
  renderedKnowledge = undefined;
  knowledgeStatus.textContent = "Loading project memory…";
  knowledgeDrawer.showModal();
  refreshKnowledge(++knowledgeSession);
});
get("close-knowledge").addEventListener("click", () => knowledgeDrawer.close());
knowledgeDrawer.addEventListener("close", () => {
  if (knowledgeDrawer.open) return;
  clearTimeout(knowledgeTimer);
  knowledgeSession++;
});
