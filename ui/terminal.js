// ANGI terminal palette, tuned for Pebble's fixed dark terminal surface.
const ansiPalette = [
  "#151820", "#f7768e", "#9ece6a", "#e0af68", "#7aa2f7", "#bb9af7", "#7dcfff", "#c0caf5",
  "#565f89", "#ff9eae", "#b9f27c", "#ffd98e", "#9dbaff", "#d5b5ff", "#a4e6ff", "#ffffff",
];

function ansiColor(index) {
  if (!Number.isInteger(index) || index < 0 || index > 255) return;
  if (index < ansiPalette.length) return ansiPalette[index];
  if (index >= 232) {
    const gray = 8 + (index - 232) * 10;
    return `rgb(${gray}, ${gray}, ${gray})`;
  }
  const cube = index - 16;
  const component = value => value === 0 ? 0 : 55 + value * 40;
  return `rgb(${component(Math.floor(cube / 36))}, ${component(Math.floor(cube / 6) % 6)}, ${component(cube % 6)})`;
}

function setAnsiStyle(state, sequence) {
  const fields = sequence.split(";");
  for (let index = 0; index < fields.length; index++) {
    const [value, ...subparameters] = fields[index].split(":");
    const code = Number(value);
    if (code === 0) {
      for (const property of Object.keys(state)) delete state[property];
    } else if (code === 1) state.bold = true;
    else if (code === 2) state.dim = true;
    else if (code === 3) state.italic = true;
    else if (code === 4) state.underline = true;
    else if (code === 7) state.inverse = true;
    else if (code === 22) {
      delete state.bold;
      delete state.dim;
    } else if (code === 23) delete state.italic;
    else if (code === 24) delete state.underline;
    else if (code === 27) delete state.inverse;
    else if (code === 39) delete state.color;
    else if (code === 49) delete state.background;
    else if ((code >= 30 && code <= 37) || (code >= 90 && code <= 97)) {
      state.color = ansiColor(code >= 90 ? code - 82 : code - 30);
    } else if ((code >= 40 && code <= 47) || (code >= 100 && code <= 107)) {
      state.background = ansiColor(code >= 100 ? code - 92 : code - 40);
    } else if (code === 38 || code === 48) {
      const mode = Number(subparameters.length ? subparameters[0] : fields[++index]);
      const attribute = code === 38 ? "color" : "background";
      if (mode === 5) {
        const color = ansiColor(Number(subparameters.length ? subparameters[1] : fields[++index]));
        if (color) state[attribute] = color;
      } else if (mode === 2) {
        const channels = (subparameters.length ? subparameters.slice(1).slice(-3) : fields.slice(index + 1, index + 4))
          .map(Number);
        if (!subparameters.length) index += 3;
        if (channels.length === 3 && channels.every(channel => Number.isInteger(channel) && channel >= 0 && channel <= 255)) {
          state[attribute] = `rgb(${channels.join(", ")})`;
        }
      }
    }
  }
}

function renderTerminal(output, snapshot) {
  const fragment = document.createDocumentFragment();
  const state = {};
  // Herdr provides a rendered snapshot. Ignore non-SGR commands and preserve actual text.
  const controls = /\x1b(?:\[[0-?]*[ -/]*[@-~]|\][^\x07\x1b]*(?:\x07|\x1b\\|$)|[PX^_][^\x1b]*(?:\x1b\\|$)|[ -/]*[@-_])/g;
  const text = snapshot.replace(/\r\n/g, "\n");
  function append(chunk) {
    const clean = chunk.replace(/[\x00-\x08\x0b-\x1f\x7f]/g, "");
    if (!clean) return;
    if (!Object.keys(state).length) {
      fragment.append(clean);
      return;
    }
    const span = document.createElement("span");
    span.textContent = clean;
    if (state.inverse) {
      span.style.color = state.background ?? "var(--terminal-ground)";
      span.style.backgroundColor = state.color ?? "var(--terminal-ink)";
    } else {
      if (state.color) span.style.color = state.color;
      if (state.background) span.style.backgroundColor = state.background;
    }
    span.classList.toggle("ansi-bold", Boolean(state.bold));
    span.classList.toggle("ansi-dim", Boolean(state.dim));
    span.classList.toggle("ansi-italic", Boolean(state.italic));
    span.classList.toggle("ansi-underline", Boolean(state.underline));
    fragment.append(span);
  }

  let cursor = 0;
  for (const match of text.matchAll(controls)) {
    append(text.slice(cursor, match.index));
    if (/^\x1b\[[\d;:]*m$/.test(match[0])) setAnsiStyle(state, match[0].slice(2, -1));
    cursor = match.index + match[0].length;
  }
  append(text.slice(cursor));
  output.replaceChildren(fragment);
}
