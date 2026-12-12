const dictateButton = document.getElementById("dictate");
const cancelDictation = document.getElementById("cancel-dictation");
const dictationMeter = document.getElementById("dictation-meter");
const dictationCanvas = document.getElementById("dictation-waveform");
const waveformContext = dictationCanvas.getContext("2d");
const dictationTime = document.getElementById("dictation-time");
const dictationStatus = document.getElementById("dictation-status");
const dictationDialog = document.getElementById("dictation-dialog");
const dictationSettings = document.getElementById("open-dictation-settings");
const localDictation = document.getElementById("use-local-dictation");
const whisperModelSelect = document.getElementById("whisper-model");
const openaiDictation = document.getElementById("use-openai-dictation");
const whisperProgress = document.getElementById("whisper-download-progress");
let dictationProvider = localStorage.getItem("spiral-dictation-provider");
let activeWhisperModel = localStorage.getItem("spiral-whisper-model");
let dictationOptions = { whisper_models: [], openai_ready: false };
let dictationOptionsRequest;
let downloadingWhisper = false;
let savingDictationKey = false;
let nextDictationId = 0;
let dictationSession;

function renderDictationOptions() {
  const { whisper_models, openai_ready } = dictationOptions;
  if (!whisperModelSelect.options.length && whisper_models.length) {
    whisperModelSelect.replaceChildren(...whisper_models.map(model => new Option(model.name, model.id)));
    if (whisper_models.some(model => model.id === activeWhisperModel)) {
      whisperModelSelect.value = activeWhisperModel;
    }
  }
  const model = whisper_models.find(option => option.id === whisperModelSelect.value);
  const unavailable = Boolean(dictationOptionsRequest) || downloadingWhisper || savingDictationKey;
  const usingLocal = model?.ready && dictationProvider === "local" && model.id === activeWhisperModel;
  whisperModelSelect.disabled = unavailable || !model;
  get("whisper-model-details").textContent = model
    ? model.details + (model.ready ? "" : ` ${Math.round(model.bytes / 1_000_000)} MB download.`)
    : "";
  localDictation.hidden = usingLocal;
  localDictation.textContent = model?.ready ? "Use this model" : "Download model";
  localDictation.disabled = unavailable || !model;
  openaiDictation.disabled = unavailable;
  get("whisper-ready").hidden = !model?.ready;
  get("whisper-ready-text").textContent = usingLocal ? "Installed and active" : "Installed and ready";
  get("dictation-openai-ready").hidden = !openai_ready;
  get("dictation-openai-ready-text").textContent = dictationProvider === "openai" ? "Key available · Active" : "Key available";
  whisperProgress.hidden = !downloadingWhisper;
  renderDictationControls(busy);
}

function dictationOptionStatus(id, message, error = false) {
  const status = get(id);
  status.textContent = message;
  status.dataset.error = String(error);
}

function refreshDictationOptions() {
  if (dictationOptionsRequest) return dictationOptionsRequest;
  dictationOptionsRequest = Promise.resolve().then(() => invoke("dictation_options")).then(options => {
    dictationOptions = options;
    if ((!dictationProvider || dictationProvider === "local") && !activeWhisperModel) {
      const installed = options.whisper_models.find(model => model.ready);
      if (installed) rememberWhisperModel(installed);
    }
  }).finally(() => {
    dictationOptionsRequest = undefined;
    renderDictationOptions();
  });
  renderDictationOptions();
  return dictationOptionsRequest;
}

async function openDictationSettings() {
  if (!dictationDialog.open) dictationDialog.showModal();
  if (downloadingWhisper || savingDictationKey) return;
  try {
    await refreshDictationOptions();
  } catch (error) {
    dictationOptionStatus("whisper-download-status", String(error), true);
  }
}

function rememberDictationProvider(provider) {
  dictationProvider = provider;
  localStorage.setItem("spiral-dictation-provider", provider);
}

async function downloadOrSelectWhisper() {
  const model = dictationOptions.whisper_models.find(option => option.id === whisperModelSelect.value);
  if (!model) return;
  if (model.ready) {
    activateWhisper(model);
    return;
  }
  downloadingWhisper = true;
  whisperProgress.removeAttribute("value");
  renderDictationOptions();
  dictationOptionStatus("whisper-download-status", "Connecting to the model server…");
  try {
    const progress = new window.__TAURI__.core.Channel();
    progress.onmessage = ({ downloaded, total }) => {
      if (!downloadingWhisper) return;
      whisperProgress.value = (downloaded / total) * 100;
      const message = downloaded === total ? "Verifying the download…" : `Downloading ${model.name}…`;
      const status = get("whisper-download-status");
      if (status.textContent !== message) status.textContent = message;
    };
    await invoke("download_whisper", { model: model.id, progress });
    model.ready = true;
    activateWhisper(model);
  } catch (error) {
    dictationOptionStatus("whisper-download-status", String(error), true);
  } finally {
    downloadingWhisper = false;
    renderDictationOptions();
  }
}

function rememberWhisperModel(model) {
  activeWhisperModel = model.id;
  localStorage.setItem("spiral-whisper-model", model.id);
  rememberDictationProvider("local");
}

function activateWhisper(model) {
  rememberWhisperModel(model);
  dictationOptionStatus("whisper-download-status", "");
  renderDictationOptions();
  showDictationStatus(`${model.name} is installed and active.`);
  if (dictationDialog.open) get("close-dictation-settings").focus();
}

async function selectOpenaiDictation(event) {
  event.preventDefault();
  if (openaiDictation.disabled) return;
  savingDictationKey = true;
  renderDictationOptions();
  const input = get("dictation-openai-key");
  try {
    await invoke("set_dictation_openai_key", { apiKey: input.value });
    dictationOptions.openai_ready = true;
    rememberDictationProvider("openai");
    dictationOptionStatus("dictation-openai-status", "");
    showDictationStatus("OpenAI dictation is selected.");
  } catch (error) {
    dictationOptionStatus("dictation-openai-status", String(error), true);
  } finally {
    input.value = "";
    savingDictationKey = false;
    renderDictationOptions();
  }
}

function renderDictationControls(isBusy) {
  const phase = dictationSession?.phase;
  const localModel = dictationOptions.whisper_models.find(model => model.id === activeWhisperModel);
  const ready = dictationProvider === "local" ? localModel?.ready
    : dictationProvider === "openai" && dictationOptions.openai_ready;
  const stopIcon = Boolean(phase && phase !== "failed");
  const labels = {
    opening: "Cancel microphone setup",
    recording: "Stop recording and transcribe",
    ready: "Transcribe recording",
    transcribing: "Stop transcription",
    failed: "Retry transcription",
    canceling: "Canceling…",
  };
  const label = labels[phase] ?? "Dictate";
  dictateButton.setAttribute("aria-label", label);
  dictateButton.title = !phase && ready
    ? (dictationProvider === "local" ? `Dictate · ${localModel.name} ready` : "Dictate · OpenAI selected")
    : label;
  get("dictate-icon").toggleAttribute("hidden", stopIcon);
  get("dictate-stop-icon").toggleAttribute("hidden", !stopIcon);
  get("dictation-ready-dot").toggleAttribute("hidden", Boolean(phase) || !ready);
  dictateButton.dataset.active = String(stopIcon);
  dictateButton.disabled = isBusy || phase === "canceling" || (phase === "opening" && !dictationSession.canCancel);
  dictationSettings.disabled = isBusy || Boolean(dictationSession);
  cancelDictation.hidden = !dictationSession?.canCancel || !["recording", "ready", "failed"].includes(phase);
  dictationMeter.hidden = !["opening", "recording", "ready"].includes(phase);
  dictationMeter.dataset.phase = phase ?? "";
  const transcribing = phase === "transcribing";
  get("prompt").setAttribute("aria-busy", String(transcribing));
  get("prompt-skeleton").hidden = !transcribing;
  document.getElementById("submit-prompt").disabled = isBusy || Boolean(dictationSession);
}

function showDictationStatus(message, error = false) {
  dictationStatus.textContent = message;
  dictationStatus.dataset.error = String(error);
}

function setDictationPhase(session, phase, message, error = false) {
  session.phase = phase;
  renderDictationControls(busy);
  showDictationStatus(message, error);
}

function drawDictationWaveform(history) {
  const context = waveformContext;
  const width = dictationCanvas.clientWidth;
  const height = dictationCanvas.clientHeight;
  if (!context || !width || !height) return;
  const scale = Math.min(window.devicePixelRatio || 1, 3);
  const pixelWidth = Math.round(width * scale);
  const pixelHeight = Math.round(height * scale);
  if (dictationCanvas.width !== pixelWidth) dictationCanvas.width = pixelWidth;
  if (dictationCanvas.height !== pixelHeight) dictationCanvas.height = pixelHeight;
  context.setTransform(pixelWidth / width, 0, 0, pixelHeight / height, 0, 0);
  context.clearRect(0, 0, width, height);

  const style = getComputedStyle(dictationMeter);
  const middle = height / 2;
  const spacing = 4;
  const columns = Math.floor((width - 4) / spacing);
  const visible = Math.min(columns, history.length);
  const right = width - 3;
  context.fillStyle = style.getPropertyValue("--waveform-guide").trim();
  for (let i = visible; i < columns; i++) {
    context.fillRect(right - i * spacing, middle - 0.5, 1, 1);
  }
  if (visible <= 0) return;

  const gradient = context.createLinearGradient(0, 0, width, 0);
  gradient.addColorStop(0, style.getPropertyValue("--waveform-start").trim());
  gradient.addColorStop(0.62, style.getPropertyValue("--waveform-middle").trim());
  gradient.addColorStop(1, style.getPropertyValue("--waveform-end").trim());
  const amplitude = sample => Math.pow(Math.min(1, sample / 12500), 0.6) * (middle - 3);
  context.strokeStyle = gradient;
  context.lineWidth = 2;
  context.lineCap = "round";
  context.beginPath();
  for (let i = 0; i < visible; i++) {
    const [low, high] = history[history.length - 1 - i];
    const x = right - i * spacing;
    context.moveTo(x, middle - Math.max(0.25, amplitude(high)));
    context.lineTo(x, middle + Math.max(0.25, amplitude(-low)));
  }
  context.stroke();
}

function updateDictationWaveform(session, peaks, elapsedMs) {
  // One bar per 10 ms keeps the display consistent for short and full audio frames.
  const columns = Math.min(peaks.length, Math.max(1, Math.round((elapsedMs - session.waveformElapsed) / 10)));
  session.waveformElapsed = elapsedMs;
  for (let column = 0; column < columns; column++) {
    const start = Math.floor(column * peaks.length / columns);
    const end = Math.floor((column + 1) * peaks.length / columns);
    let low = 0;
    let high = 0;
    for (let i = start; i < end; i++) {
      low = Math.min(low, peaks[i][0]);
      high = Math.max(high, peaks[i][1]);
    }
    session.waveform.push([low, high]);
  }
  if (session.waveform.length > 240) session.waveform.splice(0, session.waveform.length - 240);

  const seconds = Math.floor(elapsedMs / 1000);
  const time = `${Math.floor(seconds / 60)}:${String(seconds % 60).padStart(2, "0")}`;
  if (dictationTime.textContent !== time) dictationTime.textContent = time;
  drawDictationWaveform(session.waveform);
}

new ResizeObserver(() => {
  if (dictationSession && !dictationMeter.hidden) drawDictationWaveform(dictationSession.waveform);
}).observe(dictationCanvas);

function insertDictation(session, text) {
  const prompt = get("prompt");
  const draft = prompt.value;
  const unchanged = draft === session.draft;
  const start = unchanged ? session.start : draft.length;
  const end = unchanged ? session.end : draft.length;
  const before = draft.slice(0, start);
  const after = draft.slice(end);
  const leading = before && !/\s$/.test(before) ? " " : "";
  const trailing = after && !/^[\s,.;:!?]/.test(after) ? " " : "";
  const available = prompt.maxLength - before.length - after.length;
  let insertion = leading + text + trailing;
  const truncated = insertion.length > available;
  if (available <= leading.length) return "The task field is full. Make room before dictating again.";
  if (truncated) insertion = insertion.slice(0, available).replace(/[\uD800-\uDBFF]$/, "");
  if (!insertion.trim()) return "The task field is full. Make room before dictating again.";

  prompt.setRangeText(insertion, start, end, "end");
  prompt.dispatchEvent(new Event("input", { bubbles: true }));
  if ([document.body, dictateButton, cancelDictation].includes(document.activeElement)) prompt.focus();
  return truncated ? "Transcript added up to the task field’s character limit." : "Transcript added.";
}

async function startDictation(provider) {
  const prompt = get("prompt");
  if (prompt.value.length >= prompt.maxLength && prompt.selectionStart === prompt.selectionEnd) {
    showDictationStatus("The task field is full. Make room or select text to replace.", true);
    return;
  }
  const session = {
    id: ++nextDictationId,
    provider,
    draft: prompt.value,
    start: prompt.selectionStart,
    end: prompt.selectionEnd,
    waveform: [],
    waveformElapsed: 0,
  };
  dictationSession = session;
  setDictationPhase(session, "opening", "Opening your default microphone…");
  dictationTime.textContent = "0:00";
  drawDictationWaveform(session.waveform);
  try {
    if (!window.__TAURI__) throw new Error("Open SPIRAL in the Tauri desktop window to dictate.");
    const events = new window.__TAURI__.core.Channel();
    events.onmessage = event => {
      if (dictationSession !== session || session.phase === "canceling") return;
      switch (event.type) {
        case "opening":
          session.canCancel = true;
          renderDictationControls(busy);
          break;
        case "waveform":
          if (session.phase === "opening") {
            setDictationPhase(session, "recording", provider === "local"
              ? "Recording. Click Stop to transcribe on this device."
              : "Recording. Click Stop to send audio to OpenAI for transcription.");
          }
          if (session.phase === "recording") updateDictationWaveform(session, event.peaks, event.elapsed_ms);
          break;
        case "limit_reached":
          if (session.phase !== "transcribing") {
            setDictationPhase(session, "ready", "Three-minute limit reached. Transcribe or discard the recording.");
          }
          break;
        case "transcribing":
          setDictationPhase(session, "transcribing", transcribingMessage(provider));
          break;
        case "failed":
          setDictationPhase(session, "failed", event.message, true);
          break;
      }
    };
    const text = await invoke("start_dictation", { id: session.id, provider, model: provider === "local" ? activeWhisperModel : null, events });
    if (session.phase === "canceling" || text == null) {
      showDictationStatus("Dictation canceled.");
    } else {
      const message = insertDictation(session, text);
      showDictationStatus(message, message.startsWith("The task field is full"));
    }
  } catch (error) {
    if (session.phase === "canceling") showDictationStatus("Dictation canceled.");
    else showDictationStatus(error instanceof Error ? error.message : String(error), true);
  } finally {
    const restoreFocus = cancelDictation === document.activeElement || document.body === document.activeElement;
    dictationSession = undefined;
    renderDictationControls(busy);
    if (restoreFocus) dictateButton.focus();
  }
}

function transcribingMessage(provider) {
  return provider === "local" ? "Transcribing on this device…" : "Transcribing with OpenAI…";
}

async function controlDictation(control) {
  const session = dictationSession;
  const previous = {
    phase: session.phase,
    message: dictationStatus.textContent,
    error: dictationStatus.dataset.error === "true",
  };
  if (control === "cancel") setDictationPhase(session, "canceling", "Canceling dictation…");
  else setDictationPhase(session, "transcribing", transcribingMessage(session.provider));
  try {
    await invoke("control_dictation", { id: session.id, control });
  } catch (error) {
    if (dictationSession === session) {
      setDictationPhase(session, previous.phase, previous.message, previous.error);
    }
  }
}

function dictationIsReady() {
  if (dictationProvider === "local") {
    return dictationOptions.whisper_models.some(model => model.id === activeWhisperModel && model.ready);
  }
  return dictationProvider === "openai" && dictationOptions.openai_ready;
}

dictateButton.addEventListener("click", async () => {
  if (dictationSession) {
    const phase = dictationSession.phase;
    await controlDictation(["opening", "transcribing"].includes(phase) ? "cancel" : "transcribe");
    return;
  }
  if (downloadingWhisper) {
    await openDictationSettings();
    return;
  }
  try {
    if (!dictationIsReady()) await refreshDictationOptions();
    if (!dictationIsReady()) {
      if (!dictationDialog.open) dictationDialog.showModal();
    } else if (!busy && !dictationDialog.open && !dictationSession) {
      await startDictation(dictationProvider);
    }
  } catch (error) {
    showDictationStatus(String(error), true);
  }
});
dictationSettings.addEventListener("click", () => void openDictationSettings());
localDictation.addEventListener("click", () => void downloadOrSelectWhisper());
whisperModelSelect.addEventListener("change", () => {
  dictationOptionStatus("whisper-download-status", "");
  renderDictationOptions();
});
document.getElementById("dictation-openai-form").addEventListener("submit", selectOpenaiDictation);
dictationDialog.addEventListener("close", () => { get("dictation-openai-key").value = ""; });
cancelDictation.addEventListener("click", () => void controlDictation("cancel"));
document.addEventListener("DOMContentLoaded", () => {
  if (window.__TAURI__) void refreshDictationOptions().catch(() => {});
});
window.addEventListener("pagehide", () => {
  if (dictationSession?.canCancel) {
    void invoke("control_dictation", { id: dictationSession.id, control: "cancel" }).catch(() => {});
  }
});
