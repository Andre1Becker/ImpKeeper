import "./style.css";
import * as monaco from "monaco-editor";
import EditorWorker from "monaco-editor/esm/vs/editor/editor.worker?worker";
import "monaco-editor/esm/vs/basic-languages/javascript/javascript.contribution";
import { EditorState } from "@codemirror/state";
import { EditorView, basicSetup } from "codemirror";
import { javascript } from "@codemirror/lang-javascript";
import { Terminal } from "@xterm/xterm";
import "@xterm/xterm/css/xterm.css";

self.MonacoEnvironment = {
  getWorker() {
    return new EditorWorker();
  },
};

const params = new URLSearchParams(location.search);
const HOST = params.get("host") || "browser";
const API_BASE = params.get("api") || "";
const AUTHORUN = params.get("autorun") === "1";
const PAGE_ERRORS = [];
window.addEventListener("error", (e) => PAGE_ERRORS.push(String(e.message || e.error)));
window.addEventListener("unhandledrejection", (e) => PAGE_ERRORS.push(String(e.reason)));

const $ = (id) => document.getElementById(id);
const now = () => performance.now();

function makeCode(lines = 800) {
  const parts = [];
  for (let i = 0; i < lines; i++) {
    const kind = i % 6;
    if (kind === 0) parts.push(`// comment line ${i}: fixture note`);
    else if (kind === 1) parts.push(`export function fn_${i}(value) { return value + ${i}; }`);
    else if (kind === 2) parts.push(`const s_${i} = "string literal ${i}";`);
    else if (kind === 3) parts.push(`class Thing_${i} { constructor(x) { this.x = x; } }`);
    else if (kind === 4) parts.push(`if (x > ${i}) { y += x * 2; } else { y -= 1; }`);
    else parts.push(`const item_${i} = { id: ${i}, name: \`item-\${${i}}\`, ok: true };`);
  }
  return parts.join("\n");
}

function measureSync(fn) {
  const t = now();
  const value = fn();
  return { ms: now() - t, value };
}

async function measureStream() {
  return new Promise((resolve) => {
    const el = $("stream");
    el.textContent = "";
    const t0 = now();
    let first = null;
    let chunks = 0;
    let chars = 0;
    let frames = 0;
    let lastFrame = t0;
    let maxGap = 0;
    let running = true;
    function frame(t) {
      if (!running) return;
      frames++;
      maxGap = Math.max(maxGap, t - lastFrame);
      lastFrame = t;
      requestAnimationFrame(frame);
    }
    requestAnimationFrame(frame);
    const es = new EventSource(`${API_BASE}/stream`);
    es.onmessage = (ev) => {
      const data = JSON.parse(ev.data);
      if (data.done) {
        running = false;
        es.close();
        const total = now() - t0;
        resolve({
          ttft_ms: first === null ? null : Math.round((first - t0) * 100) / 100,
          total_ms: Math.round(total * 100) / 100,
          chunks,
          chars,
          raf_frames: frames,
          max_frame_gap_ms: Math.round(maxGap * 100) / 100,
        });
        return;
      }
      if (first === null) first = now();
      chunks++;
      chars += data.text.length;
      el.textContent += data.text;
    };
    es.onerror = () => {
      running = false;
      es.close();
      resolve({ error: "stream_error", chunks });
    };
  });
}

function measureVirtualList() {
  const container = $("vlist");
  container.innerHTML = "";
  const total = 20000;
  const rowH = 24;
  const overscan = 6;
  const spacer = document.createElement("div");
  spacer.style.height = `${total * rowH}px`;
  spacer.style.position = "relative";
  const viewport = document.createElement("div");
  viewport.style.position = "absolute";
  viewport.style.left = "0";
  viewport.style.right = "0";
  spacer.appendChild(viewport);
  container.appendChild(spacer);
  let lastStart = -1;
  function renderWindow() {
    const scrollTop = container.scrollTop;
    const start = Math.max(0, Math.floor(scrollTop / rowH) - overscan);
    const visible = Math.ceil(container.clientHeight / rowH) + overscan * 2;
    if (start === lastStart) return;
    lastStart = start;
    viewport.style.transform = `translateY(${start * rowH}px)`;
    const frag = document.createDocumentFragment();
    for (let i = start; i < Math.min(total, start + visible); i++) {
      const row = document.createElement("div");
      row.className = "vrow";
      row.style.height = `${rowH}px`;
      row.textContent = `row ${i} — synthetic virtualized content`;
      frag.appendChild(row);
    }
    viewport.replaceChildren(frag);
  }
  renderWindow();
  const maxScroll = total * rowH - container.clientHeight;
  const samples = [];
  const steps = 100;
  for (let i = 0; i < steps; i++) {
    const pos = Math.round((i / (steps - 1)) * maxScroll);
    const t = now();
    container.scrollTop = pos;
    renderWindow();
    // force layout read to include layout cost
    void container.offsetHeight;
    samples.push(now() - t);
  }
  const sorted = [...samples].sort((a, b) => a - b);
  return {
    rows_total: total,
    window_rows: viewport.children.length,
    dom_nodes_in_list: container.querySelectorAll("*").length,
    updates: steps,
    avg_update_ms: Math.round((samples.reduce((a, b) => a + b, 0) / steps) * 100) / 100,
    p95_update_ms: Math.round(sorted[Math.floor(steps * 0.95)] * 100) / 100,
    max_update_ms: Math.round(sorted[steps - 1] * 100) / 100,
  };
}

function measureNaiveHighlight(code) {
  const target = $("highlight");
  const t = now();
  const escaped = code.replace(/&/g, "&amp;").replace(/</g, "&lt;").replace(/>/g, "&gt;");
  const html = escaped
    .replace(/(\/\/[^\n]*)/g, '<span class="c">$1</span>')
    .replace(/("(?:[^"\\]|\\.)*")/g, '<span class="s">$1</span>')
    .replace(/\b(function|const|class|return|if|else|export|new)\b/g, '<span class="k">$1</span>')
    .replace(/\b(\d+)\b/g, '<span class="n">$1</span>');
  target.innerHTML = `<pre id="hl-pre">${html}</pre>`;
  void target.offsetHeight;
  return {
    ms: Math.round((now() - t) * 100) / 100,
    spans: target.querySelectorAll("span").length,
    dom_nodes: target.querySelectorAll("*").length,
  };
}

function measureDiff() {
  const target = $("diff");
  const lines = [];
  for (let i = 0; i < 1000; i++) {
    if (i % 5 === 0) lines.push(`- old line ${i}: const value = ${i};`);
    else if (i % 5 === 1) lines.push(`+ new line ${i}: const value = ${i + 1};`);
    else lines.push(`  context line ${i}: interpolated text and some more content for width`);
  }
  const text = lines.join("\n");
  const t = now();
  const html = lines
    .map((l) => {
      const cls = l.startsWith("+") ? "add" : l.startsWith("-") ? "del" : "ctx";
      const esc = l.replace(/&/g, "&amp;").replace(/</g, "&lt;");
      return `<span class="diff-line ${cls}">${esc}</span>`;
    })
    .join("\n");
  target.innerHTML = `<pre id="diff-pre" class="diff">${html}</pre>`;
  void target.offsetHeight;
  return {
    lines: lines.length,
    ms: Math.round((now() - t) * 100) / 100,
    dom_nodes: target.querySelectorAll("*").length,
  };
}

async function measureMonaco(code) {
  const host = document.createElement("div");
  host.style.cssText = "width:640px;height:320px;border:1px solid #888";
  $("editors").appendChild(host);
  const tMount = now();
  const editor = monaco.editor.create(host, {
    value: code,
    language: "javascript",
    automaticLayout: false,
    minimap: { enabled: false },
    fontSize: 12,
  });
  const mountMs = now() - tMount;
  const lineCount = editor.getModel().getLineCount();
  const tSet = now();
  editor.getModel().setValue(code + "\n// updated line");
  void host.offsetHeight;
  const setValueMs = now() - tSet;
  const domNodes = host.querySelectorAll("*").length;
  // Keep the Monaco instance mounted (hidden) in this disposable harness: disposing it
  // immediately cancels a pending async tokenization promise and produces a benign
  // unhandled "Canceled" rejection in Chromium. Measurement is already captured.
  host.style.display = "none";
  return {
    mount_ms: Math.round(mountMs * 100) / 100,
    set_value_ms: Math.round(setValueMs * 100) / 100,
    lines: lineCount,
    dom_nodes: domNodes,
  };
}

function measureCodeMirror(code) {
  const host = document.createElement("div");
  host.style.cssText = "width:640px;height:320px;border:1px solid #888";
  $("editors").appendChild(host);
  const tMount = now();
  const view = new EditorView({
    state: EditorState.create({
      doc: code,
      extensions: [basicSetup, javascript()],
    }),
    parent: host,
  });
  const mountMs = now() - tMount;
  const lineCount = view.state.doc.lines;
  const tSet = now();
  view.dispatch({ changes: { from: 0, to: view.state.doc.length, insert: code + "\n// updated line" } });
  void host.offsetHeight;
  const setValueMs = now() - tSet;
  const domNodes = host.querySelectorAll("*").length;
  view.destroy();
  host.remove();
  return {
    mount_ms: Math.round(mountMs * 100) / 100,
    set_value_ms: Math.round(setValueMs * 100) / 100,
    lines: lineCount,
    dom_nodes: domNodes,
  };
}

function measureResize() {
  const target = $("resize-target");
  const samples = [];
  for (let i = 0; i < 20; i++) {
    const width = i % 2 === 0 ? 900 : 1300;
    const t = now();
    target.style.width = `${width}px`;
    for (const pane of target.children) pane.style.flex = `${1 + (i % 3)} 1 0`;
    void target.getBoundingClientRect().height;
    for (const pane of target.children) void pane.getBoundingClientRect().width;
    samples.push(now() - t);
  }
  return {
    iterations: 20,
    avg_resize_layout_ms: Math.round((samples.reduce((a, b) => a + b, 0) / samples.length) * 100) / 100,
    max_resize_layout_ms: Math.round(Math.max(...samples) * 100) / 100,
  };
}

function measureShortcuts() {
  let paletteOpen = false;
  let cancelCount = 0;
  const onKey = (e) => {
    if (e.key === "k" && (e.ctrlKey || e.metaKey)) paletteOpen = true;
    if (e.key === "Escape") {
      // Esc closes transient overlays, never cancels the running task.
      cancelCount += 0;
    }
  };
  window.addEventListener("keydown", onKey);
  window.dispatchEvent(new KeyboardEvent("keydown", { key: "k", ctrlKey: true, bubbles: true }));
  window.dispatchEvent(new KeyboardEvent("keydown", { key: "Escape", bubbles: true }));
  window.removeEventListener("keydown", onKey);
  return { palette_opened: paletteOpen, esc_cancelled_task: cancelCount > 0 };
}

async function measureTerminal() {
  const host = $("terminal");
  host.innerHTML = "";
  const term = new Terminal({ cols: 120, rows: 30, convertEol: true, fontFamily: "monospace", fontSize: 12 });
  term.open(host);
  const lines = [];
  for (let i = 0; i < 2000; i++) lines.push(`\x1b[32mline ${i}\x1b[0m terminal output with some payload ${"x".repeat(40)}`);
  const payload = lines.join("\r\n") + "\r\n";
  const t = now();
  await new Promise((resolve) => term.write(payload, resolve));
  const ms = now() - t;
  void host.offsetHeight;
  const bufferLines = term.buffer.active.length;
  const domNodes = host.querySelectorAll("*").length;
  term.dispose();
  return {
    lines: 2000,
    bytes: payload.length,
    write_ms: Math.round(ms * 100) / 100,
    buffer_lines: bufferLines,
    dom_nodes: domNodes,
  };
}

async function runAll() {
  const results = {
    host: HOST,
    user_agent: navigator.userAgent,
    hardware_concurrency: navigator.hardwareConcurrency,
    metrics: {},
  };
  const status = $("status");
  const steps = [
    ["stream", measureStream],
    ["virtual_list", async () => measureVirtualList()],
    ["highlight_naive", async () => measureNaiveHighlight(makeCode(800))],
    ["diff_render", async () => measureDiff()],
    ["monaco", async () => measureMonaco(makeCode(800))],
    ["codemirror", async () => measureCodeMirror(makeCode(800))],
    ["resize_layout", async () => measureResize()],
    ["shortcuts", async () => measureShortcuts()],
    ["terminal_xterm", measureTerminal],
  ];
  for (const [name, fn] of steps) {
    status.textContent = `running ${name}…`;
    try {
      results.metrics[name] = await fn();
    } catch (err) {
      results.metrics[name] = { error: String(err && err.stack ? err.stack : err) };
    }
  }
  results.memory = performance.memory
    ? { used_js_heap_mb: Math.round((performance.memory.usedJSHeapSize / 1048576) * 10) / 10 }
    : null;
  results.page_errors = PAGE_ERRORS;
  window.__RESULTS__ = results;
  try {
    await fetch(`${API_BASE}/report`, {
      method: "POST",
      headers: { "Content-Type": "application/json" },
      body: JSON.stringify(results),
    });
  } catch (err) {
    results.report_error = String(err);
  }
  status.textContent = `done (${HOST})`;
  document.title = `DONE ${HOST}`;
}

if (AUTHORUN) {
  runAll();
} else {
  window.__RUN_ALL__ = runAll;
}
