(() => {
  const dialog = get("code-workspace");
  const tree = get("code-tree");
  const rootLabel = get("code-root");
  const pathLabel = get("code-path");
  const empty = get("code-empty");
  const host = get("code-editor");
  const saveButton = get("code-save");
  const reloadButton = get("code-reload");
  const status = get("code-status");
  const discardDialog = get("code-discard");

  const icons = {
    arrow: '<path d="m9 6 6 6-6 6"/>',
    folder: '<path d="M3 6h7l2 2h9v11H3z"/>',
    file: '<path d="M6 3h8l4 4v14H6zM14 3v5h4m-9 4h6m-6 4h6"/>',
    code: '<path d="M6 3h8l4 4v14H6zM14 3v5h4m-7 4-2 2 2 2m2-4 2 2-2 2"/>',
  };
  const documentFile = /\.(txt|md|rst|adoc|pdf|png|jpe?g|gif|webp)$/i;
  let workspace;
  let monaco;
  let editor;
  let loadingEditor;

  function icon(name) {
    const template = document.createElement("template");
    template.innerHTML = `<svg class="code-icon code-icon-${name}" width="16" height="16" viewBox="0 0 24 24" fill="none" stroke="currentColor" stroke-width="1.6" stroke-linecap="round" stroke-linejoin="round" aria-hidden="true">${icons[name]}</svg>`;
    return template.content.firstElementChild;
  }

  function loadMonaco() {
    if (loadingEditor) return loadingEditor;
    const assets = new URL("./monaco/", document.baseURI);
    const workers = {
      json: "json", css: "css", scss: "css", less: "css", html: "html",
      handlebars: "html", razor: "html", typescript: "ts", javascript: "ts",
    };
    window.MonacoEnvironment = {
      getWorker(_, label) {
        const url = new URL(`${workers[label] ?? "editor"}.worker.js`, assets);
        return new Worker(url, { name: label });
      },
    };
    const stylesheet = document.createElement("link");
    stylesheet.rel = "stylesheet";
    stylesheet.href = new URL("editor.css", assets).href;
    const styled = new Promise((resolve, reject) => {
      stylesheet.onload = resolve;
      stylesheet.onerror = () => reject(new Error("Could not load the editor stylesheet."));
    });
    document.head.append(stylesheet);
    loadingEditor = Promise.all([import(assets + "editor.js"), styled])
      .then(([api]) => { monaco = api; })
      .catch(error => {
        stylesheet.remove();
        loadingEditor = undefined;
        throw error;
      });
    return loadingEditor;
  }

  function applyTheme() {
    monaco?.editor.setTheme(document.documentElement.dataset.theme === "dark" ? "vs-dark" : "vs");
  }
  new MutationObserver(applyTheme).observe(document.documentElement, {
    attributes: true,
    attributeFilter: ["data-theme"],
  });

  function createEditor() {
    if (editor) return;
    editor = monaco.editor.create(host, {
      model: null,
      ariaLabel: "Project file editor",
      automaticLayout: true,
      minimap: { enabled: false },
      scrollBeyondLastLine: false,
      fontSize: 14,
      padding: { top: 12 },
      links: false,
      // This Monaco version can reject an occurrence request on model switches.
      occurrencesHighlight: "off",
    });
    editor.addCommand(monaco.KeyMod.CtrlCmd | monaco.KeyCode.KeyS, () => void saveFile());
    applyTheme();
  }

  function showStatus(message = "", error = false) {
    status.textContent = message;
    status.dataset.error = String(error);
  }

  function confirmDiscard(message, label) {
    get("code-discard-message").textContent = message;
    get("code-discard-confirm").textContent = label;
    discardDialog.returnValue = "";
    discardDialog.showModal();
    return new Promise(resolve => {
      discardDialog.addEventListener("close", () => resolve(discardDialog.returnValue === "discard"), { once: true });
    });
  }

  function dirty(buffer) {
    return buffer.savedVersion !== buffer.model.getAlternativeVersionId();
  }

  function updateRow(session, path) {
    const row = session.rows.get(path);
    if (!row) return;
    const selected = session.selection?.path === path;
    if (selected) row.setAttribute("aria-current", "true");
    else row.removeAttribute("aria-current");
    const buffer = session.buffers.get(path);
    row.dataset.dirty = String(Boolean(buffer && dirty(buffer)));
    row.title = buffer && dirty(buffer) ? `${path} (unsaved changes)` : path;
  }

  function updateControls(session) {
    const buffer = session.selection?.buffer;
    saveButton.disabled = !buffer || !dirty(buffer) || buffer.saving || Boolean(buffer.conflict);
    reloadButton.hidden = !buffer?.conflict;
    reloadButton.disabled = Boolean(buffer?.reloading);
    if (!buffer) return;
    if (buffer.saving) showStatus("Saving…");
    else if (buffer.conflict) showStatus(buffer.conflict, true);
    else if (buffer.error) showStatus(buffer.error, true);
    else if (dirty(buffer)) showStatus("Unsaved changes · Ctrl+S to save");
    else showStatus(buffer.notice || "Ctrl+S to save");
  }

  function makeFolder(path, list) {
    return { path, list, children: new Map(), open: true };
  }

  function removeRows(session, item) {
    session.rows.delete(item.path);
    if (item.folder) {
      for (const child of item.folder.children.values()) removeRows(session, child);
    }
  }

  function makeRow(session, folder, entry) {
    const path = folder.path ? `${folder.path}/${entry.name}` : entry.name;
    const item = document.createElement("li");
    const row = document.createElement("button");
    const label = document.createElement("span");
    row.type = "button";
    row.className = "code-row";
    label.textContent = entry.name;
    item.append(row);
    row.append(icon(entry.directory ? "folder" : documentFile.test(entry.name) ? "file" : "code"), label);
    session.rows.set(path, row);
    updateRow(session, path);
    if (!entry.directory) {
      row.addEventListener("click", () => void openFile(session, path));
      return { path, item };
    }

    const list = document.createElement("ul");
    const child = makeFolder(path, list);
    child.open = false;
    list.hidden = true;
    item.append(list);
    row.prepend(icon("arrow"));
    row.setAttribute("aria-expanded", "false");
    row.addEventListener("click", async () => {
      child.open = !child.open;
      list.hidden = !child.open;
      row.setAttribute("aria-expanded", String(child.open));
      if (child.open) await refreshFolder(session, child, true);
    });
    return { path, item, folder: child };
  }

  async function refreshFolder(session, folder, reportError = false) {
    if (folder.loading) return;
    folder.loading = true;
    try {
      const entries = await invoke("list_code_directory", { root: session.root, path: folder.path });
      if (session !== workspace || !folder.open) return;
      const keys = entries.map(entry => `${entry.directory}:${entry.name}`);
      const remaining = new Set(keys);
      for (const [key, child] of folder.children) {
        if (!remaining.has(key)) {
          child.item.remove();
          removeRows(session, child);
        }
      }
      const children = new Map();
      for (const [index, entry] of entries.entries()) {
        const key = keys[index];
        const child = folder.children.get(key) ?? makeRow(session, folder, entry);
        children.set(key, child);
        const next = folder.list.children[index];
        if (next !== child.item) folder.list.insertBefore(child.item, next ?? null);
      }
      folder.children = children;
      if (folder === session.tree && !session.selection) {
        empty.textContent = children.size ? "Select a file to start editing." : "This work folder has no files to edit.";
      }
    } catch (error) {
      if (reportError && session === workspace) showStatus(String(error), true);
    } finally {
      folder.loading = false;
    }
  }

  async function refreshTree(session, folder) {
    await refreshFolder(session, folder);
    if (session !== workspace || !folder.open) return;
    await Promise.all([...folder.children.values()]
      .filter(child => child.folder?.open)
      .map(child => refreshTree(session, child.folder)));
  }

  function value(model) {
    return model.getValue(undefined, true);
  }

  async function openFile(session, path) {
    const previous = session.selection;
    if (previous?.path === path && previous.buffer) {
      editor.focus();
      return;
    }
    if (previous?.buffer) previous.buffer.view = editor.saveViewState();
    const selection = { path };
    session.selection = selection;
    if (previous) updateRow(session, previous.path);
    updateRow(session, path);
    pathLabel.textContent = path;
    pathLabel.title = path;
    pathLabel.hidden = false;
    empty.hidden = false;
    empty.textContent = "Opening file…";
    host.hidden = true;
    editor?.setModel(null);
    showStatus();
    updateControls(session);
    try {
      let buffer = session.buffers.get(path);
      if (!buffer) {
        const [file] = await Promise.all([
          invoke("read_code_file", { root: session.root, path }),
          loadMonaco(),
        ]);
        if (session !== workspace || session.selection !== selection) return;
        const uri = monaco.Uri.file(`${session.root}/${path}`);
        const model = monaco.editor.createModel(file.text, undefined, uri);
        buffer = { model, revision: file.revision, savedVersion: model.getAlternativeVersionId() };
        session.buffers.set(path, buffer);
        model.onDidChangeContent(() => {
          buffer.notice = "";
          buffer.error = "";
          updateRow(session, path);
          if (session.selection?.buffer === buffer) updateControls(session);
        });
      }
      selection.buffer = buffer;
      empty.hidden = true;
      host.hidden = false;
      createEditor();
      editor.setModel(buffer.model);
      if (buffer.view) editor.restoreViewState(buffer.view);
      editor.layout();
      editor.focus();
      updateControls(session);
      void syncFile(session, selection);
    } catch (error) {
      if (session !== workspace || session.selection !== selection) return;
      empty.textContent = String(error);
      showStatus("Unable to open this file.", true);
    }
  }

  async function syncFile(session, selection) {
    const buffer = selection?.buffer;
    if (!buffer || buffer.saving || buffer.syncing || buffer.reloading) return;
    const revision = buffer.revision;
    buffer.syncing = true;
    try {
      const file = await invoke("read_code_file", {
        root: session.root, path: selection.path, knownRevision: revision,
      });
      if (session !== workspace || buffer.revision !== revision || buffer.saving || buffer.reloading) return;
      if (!file) buffer.conflict = "";
      else if (dirty(buffer)) buffer.conflict = "File changed on disk. Reload from disk to replace your draft.";
      else {
        updateFromDisk(buffer, file);
        updateRow(session, selection.path);
      }
    } catch (error) {
      if (session === workspace && buffer.revision === revision && !buffer.saving && !buffer.reloading) {
        buffer.conflict = `Could not read the current file. ${error}`;
      }
    } finally {
      buffer.syncing = false;
      if (session === workspace && session.selection?.buffer === buffer) updateControls(session);
    }
  }

  function updateFromDisk(buffer, file) {
    const view = editor?.getModel() === buffer.model ? editor.saveViewState() : null;
    buffer.model.setValue(file.text);
    if (view) editor.restoreViewState(view);
    buffer.revision = file.revision;
    buffer.savedVersion = buffer.model.getAlternativeVersionId();
    buffer.conflict = "";
    buffer.error = "";
    buffer.notice = "Updated from disk.";
  }

  async function refreshWorkspace(session) {
    if (session !== workspace || session.refreshing) return;
    session.refreshing = true;
    try {
      await Promise.all([refreshTree(session, session.tree), syncFile(session, session.selection)]);
    } finally {
      session.refreshing = false;
    }
  }

  async function saveFile() {
    const session = workspace;
    const selection = session?.selection;
    const buffer = selection?.buffer;
    if (!buffer || saveButton.disabled) return;
    const version = buffer.model.getAlternativeVersionId();
    buffer.saving = true;
    buffer.error = "";
    updateControls(session);
    try {
      const result = await invoke("save_code_file", {
        root: session.root, path: selection.path, text: value(buffer.model), revision: buffer.revision,
      });
      if (result.status === "changed") {
        buffer.conflict = "File changed on disk. Reload from disk to replace your draft.";
      } else {
        buffer.revision = result.revision;
        buffer.savedVersion = version;
        buffer.notice = "Saved to disk.";
        updateRow(session, selection.path);
      }
    } catch (error) {
      buffer.error = `Could not save. ${error}`;
    } finally {
      buffer.saving = false;
      if (session === workspace && session.selection?.buffer === buffer) updateControls(session);
    }
  }

  reloadButton.addEventListener("click", async () => {
    const session = workspace;
    const selection = session?.selection;
    const buffer = selection?.buffer;
    if (!buffer || buffer.reloading) return;
    if (dirty(buffer) && !await confirmDiscard("Reloading will replace your draft with the version on disk.", "Discard and reload")) return;
    const version = buffer.model.getAlternativeVersionId();
    buffer.reloading = true;
    updateControls(session);
    try {
      const file = await invoke("read_code_file", { root: session.root, path: selection.path });
      if (session !== workspace) return;
      if (buffer.model.getAlternativeVersionId() === version) {
        updateFromDisk(buffer, file);
        updateRow(session, selection.path);
      }
    } catch (error) {
      buffer.conflict = `Could not reload. ${error}`;
    } finally {
      buffer.reloading = false;
      if (session === workspace && session.selection?.buffer === buffer) updateControls(session);
    }
  });

  get("open-code").addEventListener("click", async () => {
    const session = {
      tree: makeFolder("", tree),
      rows: new Map(),
      buffers: new Map(),
    };
    workspace = session;
    dialog.showModal();
    rootLabel.textContent = "";
    rootLabel.title = "";
    tree.replaceChildren();
    pathLabel.hidden = true;
    host.hidden = true;
    empty.hidden = false;
    empty.textContent = "Opening work folder…";
    showStatus();
    updateControls(session);
    try {
      session.root = await invoke("open_code_project", { folder: get("folder").value });
      if (session !== workspace) return;
      rootLabel.textContent = session.root.split("/").at(-1);
      rootLabel.title = session.root;
      empty.textContent = "Select a file to start editing.";
      await refreshFolder(session, session.tree, true);
      if (session !== workspace) return;
      session.timer = setInterval(() => void refreshWorkspace(session), 2000);
    } catch (error) {
      if (session === workspace) empty.textContent = String(error);
    }
  });

  async function closeWorkspace() {
    const session = workspace;
    if (!session) return;
    const buffers = [...session.buffers.values()];
    if (buffers.some(buffer => buffer.saving)) return;
    if (buffers.some(dirty) && !await confirmDiscard("Closing the code workspace will discard unsaved edits to your open files.", "Discard and close")) return;
    clearInterval(session.timer);
    editor?.setModel(null);
    for (const buffer of buffers) buffer.model.dispose();
    workspace = undefined;
    dialog.close();
  }

  dialog.addEventListener("cancel", event => {
    event.preventDefault();
    closeWorkspace();
  });
  dialog.addEventListener("keydown", event => {
    if ((event.ctrlKey || event.metaKey) && event.key.toLowerCase() === "s") {
      event.preventDefault();
      void saveFile();
    }
  });
  get("close-code").addEventListener("click", closeWorkspace);
  saveButton.addEventListener("click", () => void saveFile());
})();
