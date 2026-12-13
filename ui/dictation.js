const dictateButton = document.getElementById("dictate");
const cancelDictation = document.getElementById("cancel-dictation");
const dictationMeter = document.getElementById("dictation-meter");
const dictationCanvas = document.getElementById("dictation-waveform");
const waveformContext = dictationCanvas.getContext("2d");
const waveformReducedMotion = window.matchMedia("(prefers-reduced-motion: reduce)");
const waveformFlowRate = 0.045; // Track widths per second.
const waveformLayers = [
  { color: "--waveform-blue", phase: 1.2, cycles: 1.85, height: 0.86 },
  { color: "--waveform-violet", phase: 2.8, cycles: 2.1, height: 1 },
  { color: "--waveform-pink", phase: 0.3, cycles: 1.65, height: 0.67 },
];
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
  if (!dictationMeter.hidden) drawDictationWaveform(session.waveform, phase);
}

function drawDictationWaveform(waveform, phase) {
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
  context.fillStyle = style.getPropertyValue("--waveform-guide").trim();
  context.fillRect(0, middle - 0.5, width, 1);
  if (phase === "opening") return;

  const steps = 64;
  const flow = waveform.time * waveformFlowRate;
  const heightFactor = 0.11 + waveform.level * 0.89;
  for (const layer of waveformLayers) {
    const color = style.getPropertyValue(layer.color).trim();
    const paint = context.createLinearGradient(0, 0, width, 0);
    paint.addColorStop(0, "transparent");
    paint.addColorStop(0.18, color);
    paint.addColorStop(0.82, color);
    paint.addColorStop(1, "transparent");

    const points = [];
    for (let i = 0; i <= steps; i++) {
      const u = i / steps;
      const edge = Math.sin(u * Math.PI) ** 0.75;
      const angle = (u + flow) * 2 * Math.PI * layer.cycles + layer.phase;
      const body = Math.sin(angle) * 0.8 + Math.sin(angle * 0.52 + layer.phase) * 0.2;
      const y = middle + body * edge * (middle - 8) * heightFactor * layer.height;
      const thickness = (1.2 + (1 + Math.sin(angle - 0.8)) * 3.8) * edge * heightFactor;
      points.push([u * width, y, thickness]);
    }

    context.fillStyle = paint;
    context.strokeStyle = paint;
    context.beginPath();
    context.moveTo(0, middle);
    for (const [x, y, thickness] of points) context.lineTo(x, y - thickness * 0.4);
    for (let i = steps; i >= 0; i--) {
      const [x, y, thickness] = points[i];
      context.lineTo(x, y + thickness);
    }
    context.closePath();
    context.globalAlpha = 0.18;
    context.fill();

    context.beginPath();
    context.moveTo(0, middle);
    for (const [x, y, thickness] of points) context.lineTo(x, y - thickness * 0.4);
    context.globalAlpha = 0.12 * heightFactor;
    context.lineWidth = 4.5;
    context.stroke();
    context.globalAlpha = 0.22 + waveform.level * 0.66;
    context.lineWidth = 1.1;
    context.stroke();
  }
  context.globalAlpha = 1;
}

function waveformNeedsFrame(waveform) {
  return !waveformReducedMotion.matches || Math.abs(waveform.target - waveform.level) > 0.002;
}

function animateDictationWaveform(session, timestamp) {
  const waveform = session.waveform;
  waveform.frame = null;
  if (dictationSession !== session || session.phase !== "recording") return;

  const seconds = Math.max(0, Math.min(0.064, (timestamp - waveform.lastFrame) / 1000));
  waveform.lastFrame = timestamp;
  // A short attack makes speech visible, while a longer release lets the ribbons settle.
  const response = waveform.target > waveform.level ? 0.145 : 0.65;
  waveform.level += (waveform.target - waveform.level) * (1 - Math.exp(-seconds / response));
  if (!waveformReducedMotion.matches) waveform.time += seconds;
  drawDictationWaveform(waveform, session.phase);
  if (waveformNeedsFrame(waveform)) {
    waveform.frame = requestAnimationFrame(next => animateDictationWaveform(session, next));
  }
}

function updateDictationWaveform(session, peaks, elapsedMs) {
  const seconds = Math.floor(elapsedMs / 1000);
  const time = `${Math.floor(seconds / 60)}:${String(seconds % 60).padStart(2, "0")}`;
  if (dictationTime.textContent !== time) dictationTime.textContent = time;

  const waveform = session.waveform;
  const power = peaks.reduce((sum, [low, high]) => sum + Math.max(-low, high) ** 2, 0);
  const loudness = Math.sqrt(power / Math.max(1, peaks.length));
  waveform.target = Math.min(1, Math.max(0, loudness - 90) / 8500) ** 0.68;
  if (waveform.frame === null && waveformNeedsFrame(waveform)) {
    waveform.lastFrame = performance.now();
    waveform.frame = requestAnimationFrame(next => animateDictationWaveform(session, next));
  }
}

new ResizeObserver(() => {
  if (dictationSession && !dictationMeter.hidden) {
    drawDictationWaveform(dictationSession.waveform, dictationSession.phase);
  }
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
    waveform: { level: 0, target: 0, time: 0, lastFrame: 0, frame: null },
  };
  dictationSession = session;
  dictationTime.textContent = "0:00";
  setDictationPhase(session, "opening", "Opening your default microphone…");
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
