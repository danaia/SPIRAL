(() => {
  const get = id => document.getElementById(id);
  const invoke = (name, args) => window.__TAURI__.core.invoke(name, args);
  const dialog = get("dashboard-settings-dialog");
  const confirmDialog = get("confirm-memory");
  const confirmation = get("memory-confirmation");
  const confirmButton = confirmDialog.querySelector("button[type=submit]");
  const list = get("dashboard-checks");
  const tabs = [...dialog.querySelectorAll("[data-page]")];
  let project, clearing = false, request = 0;

  function show(page) {
    for (const tab of tabs) {
      const selected = tab.dataset.page === page;
      tab.setAttribute("aria-pressed", String(selected));
      get("settings-" + tab.dataset.page).hidden = !selected;
    }
    get("settings-folder").hidden = get("settings-save").hidden = page === "memory";
    get("settings-close").textContent = page === "memory" ? "Close" : "Cancel";
    get("dashboard-settings-error").textContent = "";
    dialog.querySelector(".settings-body").scrollTop = 0;
  }
  for (const tab of tabs) tab.onclick = () => show(tab.dataset.page);

  function describe() {
    const learning = get("learn-project").checked;
    const testing = learning && get("dashboard-enabled").checked;
    get("test-choice").hidden = !learning;
    get("test-options").hidden = !testing;
    get("settings-mode").textContent = !learning
      ? "SPIRAL will skip past lessons and won’t learn from this run. You can still find it in History."
      : testing ? "SPIRAL saves lessons when all your tests pass. Choose how to use them in AI help."
      : "SPIRAL checks test results before saving a lesson. Local agents can use these lessons on similar tasks. Git starts automatically.";
    const glyph = get("dashboard-glyph").checked;
    const model = get("dashboard-model").value.trim();
    const tokenizer = get("dashboard-tokenizer").value.trim();
    get("settings-recall-status").textContent = !learning ? "Turn on learning to use tested solutions."
      : !model ? "All local agents can use up to three matching lessons. Cloud agents don’t receive these lessons."
      : !config.selections.some(c => c.provider === "local" && c.model === model) ? "No agent uses this model yet. Choose it in Models."
      : tokenizer || glyph ? model + " can use up to three relevant lessons per task."
      : "Add the model’s tokenizer file below or choose the shorter G1 format to use past lessons.";
    get("settings-guidance").textContent = !learning ? "Learning is paused." : config.guidance_off ? "Off. You can turn this on in Models." :
      (config.advisor ? "Selected model · " + config.advisor.model + ". " : "Automatic prefers Astra 6.3 when you’re signed in to ChatGPT. ") +
      "After two failed attempts, SPIRAL can share part of the task and test results to ask for help once.";
    get("add-check").disabled = list.children.length >= 12;
  }
  dialog.addEventListener("input", describe);

  function hasCheckContent(check) {
    return check.id || check.program || check.args?.length || check.launcher;
  }

  function addCheck(check) {
    const row = get("check-template").content.firstElementChild.cloneNode(true);
    const find = selector => row.querySelector(selector);
    const args = find(".check-args");
    const id = find(".check-id");
    const title = () => { find("summary").textContent = id.value || "New test"; };
    function addArg(value) {
      const group = document.createElement("div");
      const label = document.createElement("label");
      label.textContent = "Program input";
      const input = document.createElement("textarea");
      input.rows = value.includes("\n") ? 4 : 1;
      input.spellcheck = false;
      input.value = value;
      // Preserve untouched multi-line scripts, including original line endings.
      input.readArg = () => input.value === value.replace(/\r\n?/g,"\n") ? value : input.value;
      const remove = document.createElement("button");
      remove.type = "button";
      remove.textContent = "−";
      remove.setAttribute("aria-label", "Remove input");
      remove.onclick = () => { group.remove(); find(".add-arg").disabled = false; };
      label.append(input);
      group.append(label, remove);
      args.append(group);
      find(".add-arg").disabled = args.children.length >= 32;
      return input;
    }
    id.value = check?.id || "";
    id.oninput = title;
    title();
    find(".check-program").value = check?.program || "";
    find(".check-launcher").checked = !!check?.launcher;
    for (const arg of check?.args || []) addArg(arg);
    find(".add-arg").onclick = () => addArg("").focus();
    find(".remove-check").onclick = () => { row.remove(); describe(); };
    row.open = !check;
    list.append(row);
    if (!check) id.focus();
    describe();
  }
  get("add-check").onclick = () => addCheck();

  window.openLearningSettings = (folder, settings) => {
    project = folder;
    for (const tab of tabs) tab.disabled = !settings && tab.dataset.page !== "memory";
    list.replaceChildren();
    get("settings-folder").textContent = folder;
    get("settings-no-folder").hidden = !!settings;
    get("learn-project").checked = !settings?.paused;
    get("model-options").open = false;
    get("dashboard-enabled").checked = !!settings?.enabled;
    get("dashboard-launcher").checked = !!settings?.launcher_required;
    get("dashboard-inputs").value = (settings?.inputs || []).join("\n");
    get("dashboard-sdk").value = settings?.vulkan_sdk || "";
    get("dashboard-glyph").checked = !!settings?.glyph_recall;
    get("dashboard-model").value = settings?.tokenizer_model || "";
    get("dashboard-tokenizer").value = settings?.tokenizer_path || "";
    get("settings-advanced").open = false;
    const models = new Set(config.selections.filter(c => c.provider === "local").map(c => c.model));
    get("settings-models").replaceChildren(...[...models].map(m => new Option(m,m)));
    for (const check of settings?.checks || []) if (hasCheckContent(check)) addCheck(check);
    describe();
    show(settings ? "project" : "memory");
    const epoch = ++request;
    const counts = get("settings-counts");
    counts.textContent = "Reading memory…";
    invoke("global_learning").then(data => {
      if (epoch === request) counts.textContent = data.lessons.length + " lessons · " + data.observations + " past reports · " + (data.summary ? "AI summary available" : "No current AI summary");
    }).catch(() => { if (epoch === request) counts.textContent = "Memory totals unavailable."; });
    dialog.showModal();
  };

  get("dashboard-settings-form").onsubmit = async event => {
    event.preventDefault();
    if (get("settings-save").hidden) return;
    try {
      const checks = [...list.children].map(row => ({
        id: row.querySelector(".check-id").value.trim(),
        program: row.querySelector(".check-program").value,
        args: [...row.querySelectorAll("textarea")].map(input => input.readArg()),
        launcher: row.querySelector(".check-launcher").checked,
      })).filter(hasCheckContent);
      const paused = !get("learn-project").checked;
      const enabled = get("dashboard-enabled").checked;
      const launcher_required = get("dashboard-launcher").checked;
      if (!paused && enabled && !checks.length) throw Error("Add a test in Learning or let SPIRAL use automatic tests.");
      if (!paused && enabled && launcher_required && !checks.some(c => c.launcher)) throw Error("In Learning, choose which test opens the app.");
      if (!paused && (!get("dashboard-glyph").checked || get("dashboard-tokenizer").value.trim()) && (!get("dashboard-tokenizer").value.trim() || !get("dashboard-model").value.trim())) throw Error("In AI help, enter a model name and its tokenizer file, or use G1 with the file field blank.");
      await invoke("dashboard_settings", { folder: project, settings: {
        paused, enabled, checks, launcher_required,
        inputs: get("dashboard-inputs").value.split("\n").map(path => path.trim()).filter(Boolean),
        vulkan_sdk: get("dashboard-sdk").value.trim() || null,
        glyph_recall: get("dashboard-glyph").checked,
        tokenizer_model: get("dashboard-model").value.trim(),
        tokenizer_path: get("dashboard-tokenizer").value.trim(),
      } });
      dialog.close();
      window.dispatchEvent(new Event("spiral-settings-saved"));
    } catch (error) { get("dashboard-settings-error").textContent = String(error); }
  };

  get("clear-memory").onclick = () => {
    confirmation.value = get("memory-error").textContent = "";
    confirmButton.disabled = true;
    confirmDialog.showModal();
  };
  confirmation.oninput = () => { confirmButton.disabled = clearing || confirmation.value !== "CLEAR"; };
  confirmDialog.oncancel = event => { if (clearing) event.preventDefault(); };
  confirmDialog.querySelector("form").onsubmit = async event => {
    event.preventDefault();
    if (clearing || confirmation.value !== "CLEAR") return;
    const cancel = confirmDialog.querySelector("[data-dashboard-close]");
    clearing = cancel.disabled = confirmButton.disabled = confirmation.disabled = true;
    try {
      await invoke("clear_all_memory", { confirmation: confirmation.value });
      request++;
      confirmDialog.close();
      get("settings-counts").textContent = "Memory cleared. Learning starts fresh with your next run.";
      window.dispatchEvent(new Event("spiral-memory-cleared"));
    } catch (error) {
      get("memory-error").textContent = String(error);
      confirmButton.disabled = false;
    } finally {
      clearing = cancel.disabled = confirmation.disabled = false;
    }
  };
})();
