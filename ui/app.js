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
const profileDropdown = get("profile-dropdown");
const profileSummary = get("profile-summary");
const profileSummaryLabel = get("profile-summary-label");
const profileSearch = get("filter-profiles");
const profileList = get("run-profiles");
try {
  const saved = JSON.parse(localStorage.getItem("spiral-run-profiles"));
  if (Array.isArray(saved)) selectedProfiles = new Set(saved.filter(id => typeof id === "string"));
} catch {
  // An invalid stored selection can be set again in Run profiles.
}

function saveProfiles() {
  localStorage.setItem("spiral-run-profiles", JSON.stringify([...selectedProfiles]));
}

function filterProfiles() {
  const query = profileSearch.value.trim().toLowerCase();
  let matches = 0;
  for (const label of profileList.children) {
    const match = label.textContent.toLowerCase().includes(query);
    label.hidden = !match;
    if (match) matches++;
  }
  const empty = get("profile-empty");
  empty.hidden = matches > 0;
  empty.textContent = query ? "No matching profiles" : active ? "No profiles selected" : "No profiles available";
}

function renderProfiles() {
  const visible = active ? runProfiles : profiles;
  const key = JSON.stringify([active, visible]);
  if (renderedProfiles !== key) {
    renderedProfiles = key;
    profileList.replaceChildren(...visible.map(({ id, name }) => {
      const label = document.createElement("label");
      const input = document.createElement("input");
      input.type = "checkbox";
      input.value = id;
      label.className = "run-option";
      label.append(input, name);
      input.addEventListener("change", () => {
        if (input.checked) selectedProfiles.add(id);
        else selectedProfiles.delete(id);
        saveProfiles();
        renderProfiles();
      });
      return label;
    }));
    filterProfiles();
  }
  for (const input of profileList.querySelectorAll("input")) {
    input.checked = active || selectedProfiles.has(input.value);
    input.disabled = busy || active;
  }
  const selected = visible.filter(({ id }) => active || selectedProfiles.has(id));
  let summary = active ? "No profiles selected" : "Select profiles";
  if (selected.length === 1) summary = selected[0].name;
  else if (selected.length > 1) summary = `${selected.length} selected`;
  if (profileSummaryLabel.textContent !== summary) profileSummaryLabel.textContent = summary;
  profileSummaryLabel.title = selected.length === 1 ? summary : "";
  get("import-profiles").hidden = active;
  get("import-profiles").disabled = busy;
}

profileSearch.addEventListener("input", filterProfiles);
profileDropdown.addEventListener("toggle", () => {
  if (profileDropdown.open) profileSearch.focus();
  else if (profileSearch.value) {
    profileSearch.value = "";
    filterProfiles();
  }
});
profileDropdown.addEventListener("keydown", event => {
  if (event.key === "Enter" && event.target === profileSearch) event.preventDefault();
  if (event.key === "Escape" && profileDropdown.open) {
    profileDropdown.open = false;
    profileSummary.focus();
  }
});
document.addEventListener("click", event => {
  if (profileDropdown.open && !profileDropdown.contains(event.target)) profileDropdown.open = false;
});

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
  for (const id of ["folder", "choose-folder", "blender-mcp"]) get(id).disabled = busy || active;
  for (const id of ["open-models", "prompt", "attach-images"]) get(id).disabled = busy;
  renderDictationControls(busy);
  for (const id of ["stop", "attach"]) get(id).disabled = busy || !active;
  get("prompt-label").textContent = active ? `Message to ${tabs[role].textContent}` : "Task";
  get("prompt").placeholder = active ? "Write a follow-up…" : "Describe the task for the agents…";
  get("submit-prompt").textContent = active ? "Queue message" : "Start run";
  for (const button of get("attachment-list").querySelectorAll("button")) button.disabled = busy;
  renderProfiles();
}

const defaults = {
  endpoint: "http://100.102.192.7:1234/v1",
  selections: roles.map(() => ({ provider: "local", model: "qwen/qwen4-35b-a3b" })),
};
let config = defaults;
try {
  const saved = JSON.parse(localStorage.getItem("spiral-models"));
  if (saved?.selections.length === roles.length) config = saved;
} catch {
  // A malformed saved selection can be replaced in Models.
}
const catalogs = { local: null, openai: null };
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
  dialog.showModal();
  if (window.__TAURI__) {
    const connected = await invoke("openai_models").catch(() => []);
    if (connected.length && !catalogs.openai) {
      catalogs.openai = connected;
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
  config = { endpoint, selections };
  localStorage.setItem("spiral-models", JSON.stringify(config));
  dialog.close();
  notice(active ? "Model choices saved for the next run." : "Model choices saved.");
});

async function refresh() {
  if (refreshing || busy || !window.__TAURI__) return;
  refreshing = true;
  const selected = role;
  const requestedVersion = actionVersion;
  try {
    const snapshot = await invoke("snapshot", { role: selected });
    if (requestedVersion !== actionVersion) return;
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
    get("project").textContent = snapshot?.run.folder ?? "";
    get("empty").hidden = active;
    const output = get("output");
    output.hidden = !active;
    const terminal = agent ? snapshot.terminal : "";
    if (renderedTerminal?.role !== selected || renderedTerminal.text !== terminal) {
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
    if (requestedVersion === actionVersion) notice(String(error), true);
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
  if (renderedTerminal?.role !== role) return;
  terminalPositions[role] = {
    top: output.scrollTop,
    follow: output.scrollHeight - output.scrollTop - output.clientHeight < 25,
  };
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
    localStorage.setItem("spiral-work-folder", folder);
  }
}));

get("import-profiles").addEventListener("click", () => action(async () => {
  const imported = await invoke("import_profiles");
  if (!imported.length) return;
  packPromptDialog.close();
  for (const profile of imported) {
    const index = profiles.findIndex(item => item.id === profile.id);
    if (index === -1) profiles.push(profile);
    else profiles[index] = profile;
    selectedProfiles.add(profile.id);
  }
  saveProfiles();
  notice("Profiles imported and selected.");
}));

get("setup").addEventListener("submit", event => {
  event.preventDefault();
  if (dictationSession || busy) return;
  const prompt = get("prompt");
  const message = prompt.value.trim();
  if (!message) {
    notice("Enter a message.", true);
    prompt.focus();
    return;
  }

  const target = role;
  action(async () => {
    const images = await readUploads();
    if (active) {
      const recipient = roles[target];
      const roleName = tabs[target].textContent;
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
    const entries = await invoke("history", { folder: get("folder").value });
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
      list.append(item);
    }
  } catch (error) { status.textContent = String(error); }
});
get("close-history").addEventListener("click", () => historyDialog.close());
