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
let lastError;
const terminalPositions = roles.map(() => ({ top: 0, follow: true }));
let renderedTerminal;
let displayedRun;
get("folder").value = localStorage.getItem("spiral-work-folder") ?? "";

const chimeNotes = {
  start: [440, 587.33],
  stop: [587.33, 440],
  complete: [523.25, 659.25, 783.99],
};
let audio;
let lastCompletion;
let completionSeen = false;

function enableChimes() {
  try {
    const Context = window.AudioContext ?? window.webkitAudioContext;
    if (!Context) return;
    audio ??= new Context();
    if (audio.state === "suspended") void audio.resume().catch(() => {});
  } catch {
    // Playback support varies by desktop audio configuration.
  }
}

function chime(event) {
  if (!audio || audio.state !== "running") return;
  const start = audio.currentTime + 0.02;
  for (const [index, pitch] of chimeNotes[event].entries()) {
    const time = start + index * 0.10;
    const oscillator = audio.createOscillator();
    const envelope = audio.createGain();
    oscillator.type = "sine";
    oscillator.frequency.value = pitch;
    envelope.gain.setValueAtTime(0.001, time);
    envelope.gain.exponentialRampToValueAtTime(0.045, time + 0.02);
    envelope.gain.exponentialRampToValueAtTime(0.001, time + 0.26);
    oscillator.connect(envelope).connect(audio.destination);
    oscillator.start(time);
    oscillator.stop(time + 0.27);
  }
}

window.addEventListener("pointerdown", enableChimes, { once: true });
window.addEventListener("keydown", enableChimes, { once: true });

function showCompletion(completion) {
  get("run-complete").hidden = !completion;
  if (completionSeen && completion && completion !== lastCompletion) {
    chime("complete");
  }
  completionSeen = true;
  if (completion) lastCompletion = completion;
}

function notice(message, error = false) {
  get("notice").textContent = message;
  get("notice").dataset.error = String(error);
}

function controls() {
  for (const id of ["folder", "choose-folder", "brief", "start"]) get(id).disabled = busy || active;
  get("open-models").disabled = busy;
  for (const id of ["stop", "attach", "followup", "send"]) get(id).disabled = busy || !active;
  get("start").classList.toggle("primary", !active);
  get("send").classList.toggle("primary", active);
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
let localCatalogEndpoint;
const dialog = get("model-dialog");
const modelRows = roles.map((name, index) => {
  const row = get("role-model").content.firstElementChild.cloneNode(true);
  const [provider, model] = row.querySelectorAll("select");
  const label = name[0].toUpperCase() + name.slice(1);
  row.querySelector(".role-provider span").textContent = label;
  provider.setAttribute("aria-label", label + " provider");
  model.setAttribute("aria-label", label + " model");
  get("role-models").append(row);
  provider.addEventListener("change", () => fillModels(index));
  return { provider, model };
});

function fillModels(index, desired = "") {
  const { provider, model } = modelRows[index];
  const available = catalogs[provider.value];
  const choices = available ?? (desired ? [desired] : []);
  model.replaceChildren(new Option("Choose model", ""), ...choices.map(id => new Option(id, id)));
  model.value = choices.includes(desired) ? desired : choices.length === 1 ? choices[0] : "";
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
  try {
    const snapshot = await invoke("snapshot", { role: selected });
    active = Boolean(snapshot);
    controls();
    if (selected !== role) return;
    showCompletion(snapshot?.completion);
    if (displayedRun !== snapshot?.run.id) {
      displayedRun = snapshot?.run.id;
      for (const position of terminalPositions) Object.assign(position, { top: 0, follow: true });
      renderedTerminal = undefined;
    }
    const agent = snapshot?.agents?.find(item => item.pane_id === snapshot.run.panes[selected]);
    get("role-status").textContent = !active ? "No active run" : snapshot.error && !snapshot.agents
      ? "Herdr unavailable" : agent?.state ?? agent?.agent_status ?? "Waiting for assignment";
    if (snapshot) get("folder").value = snapshot.run.folder;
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
    if (snapshot?.error && snapshot.error !== lastError) notice(snapshot.error, true);
    lastError = snapshot?.error;
  } catch (error) {
    notice(String(error), true);
  } finally {
    refreshing = false;
  }
}

async function action(callback) {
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

get("setup").addEventListener("submit", event => {
  event.preventDefault();
  enableChimes();
  action(async () => {
    notice("Starting Herdr…");
    const request = { ...config, folder: get("folder").value, brief: get("brief").value };
    await invoke("start", { request });
    showCompletion(null);
    chime("start");
    localStorage.setItem("spiral-work-folder", request.folder);
    tabs[0].click();
    notice("Task queued for Orchestrator.");
  });
});
get("message").addEventListener("submit", event => {
  event.preventDefault();
  action(async () => {
    await invoke("queue", { recipient: roles[role], message: get("followup").value });
    showCompletion(null);
    get("followup").value = "";
    notice("Message queued.");
  });
});
get("attach").addEventListener("click", () => action(() => invoke("attach")));
get("stop").addEventListener("click", () => {
  enableChimes();
  action(async () => {
    await invoke("stop");
    showCompletion(null);
    chime("stop");
    notice("Run stopped.");
  });
});
if (window.__TAURI__) {
  refresh();
  setInterval(refresh, 850);
}
