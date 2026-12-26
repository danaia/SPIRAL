const draftImages = [];
let sentImages = [];
let sentKey = "";
const MAX_ATTACHMENTS = 4;
const MAX_IMAGE_BYTES = 5 * 1024 * 1024;
const mimeTypes = new Set(["image/png", "image/jpeg", "image/webp"]);

function renderAttachments() {
  const list = get("attachment-list");
  const editing = draftImages.length > 0;
  const images = editing ? draftImages : sentImages;
  get("attachment-strip").hidden = images.length === 0;
  get("attachment-label").textContent = editing ? "Attached media" : "Last sent media";
  list.replaceChildren(...images.map((entry, index) => {
    const item = document.createElement("li");
    item.className = "attachment-thumbnail";
    item.title = [entry.name, entry.notes].filter(Boolean).join("\n");
    const thumbnail = new Image();
    thumbnail.alt = entry.name;
    thumbnail.src = entry.url;
    item.append(thumbnail);
    if (editing) {
      const remove = document.createElement("button");
      remove.type = "button";
      remove.textContent = "×";
      remove.setAttribute("aria-label", `Remove ${entry.name}`);
      remove.disabled = busy;
      remove.addEventListener("click", () => {
        URL.revokeObjectURL(draftImages.splice(index, 1)[0].url);
        renderAttachments();
        (list.querySelector("button") ?? get("attach-images")).focus();
      });
      item.append(remove);
    }
    return item;
  }));
}

function addImages(files) {
  if (busy) return;
  const errors = new Set();
  for (const file of files) {
    if (!mimeTypes.has(file.type)) {
      errors.add("Attach PNG, JPEG, or WebP images.");
    } else if (file.size > MAX_IMAGE_BYTES || !file.size) {
      errors.add("Choose images between 1 byte and 5 MB.");
    } else if (draftImages.length === MAX_ATTACHMENTS) {
      errors.add("Attach up to four images or videos per message.");
    } else {
      draftImages.push({ file, name: file.name || "Pasted image", url: URL.createObjectURL(file) });
    }
  }
  renderAttachments();
  if (errors.size) notice([...errors].join(" "), true);
}

function readUploads() {
  return Promise.all(draftImages.map(({file, name, data}) => data ? {name, data} : new Promise((resolve, reject) => {
    const reader = new FileReader();
    reader.onload = () => resolve({ name, data: reader.result.split(",")[1] });
    reader.onerror = () => reject(new Error(`Could not read ${name}.`));
    reader.readAsDataURL(file);
  })));
}

function clearDraftImages() {
  for (const item of draftImages.splice(0)) URL.revokeObjectURL(item.url);
  renderAttachments();
}

async function restoreSentImages(images = []) {
  const key = images.map(image => image.id).join(",");
  if (key === sentKey) return;
  sentKey = key;
  sentImages = [];
  renderAttachments();
  const previews = await Promise.all(images.map(async image => {
    try {
      return { name: image.name, url: await invoke("attachment_preview", { id: image.id }) };
    } catch {
      return null;
    }
  }));
  if (sentKey !== key) return;
  sentImages = previews.filter(Boolean);
  renderAttachments();
}

get("attach-images").addEventListener("click", () => action(async () => {
  const remaining = MAX_ATTACHMENTS - draftImages.length;
  if (!remaining) throw new Error("Attach up to four images or videos per message.");
  const model = dictationProvider === "local" ? activeWhisperModel : null;
  notice("Preparing attachments…");
  const media = await invoke("pick_media", { remaining, model });
  for (const item of media) {
    draftImages.push({ ...item, url: `data:${item.mime};base64,${item.data}` });
  }
  renderAttachments();
  notice(media.some(item => item.notes) ? "Video sampled. Hover over the preview to review timestamps and any transcript before sending." : "");
}));

function withVideoNotes(message) {
  return draftImages.reduce((text, item, index) =>
    item.notes ? `${text}\n\nAttachment ${index + 1} — ${item.notes}` : text, message);
}

get("prompt").addEventListener("paste", event => {
  const images = [...(event.clipboardData?.files ?? [])].filter(file => file.type.startsWith("image/"));
  if (images.length) {
    addImages(images);
    if (!event.clipboardData.getData("text/plain")) event.preventDefault();
  }
});
