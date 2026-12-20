import { Screen, TerminalFrame } from "./Screen";
declare global {
  interface Window {
    TerminalBridge?: { post: (text: string) => void };
    webkit?: {
      messageHandlers: {
        TerminalBridge: { postMessage: (text: string) => void };
      };
    };
    SecretTerminal: unknown;
  }
}
const post = (value: unknown) => {
  const message={...(value as object),id};
  const text = JSON.stringify(message);
  if (window.TerminalBridge) window.TerminalBridge.post(text);
  else if (window.webkit?.messageHandlers.TerminalBridge)
    window.webkit.messageHandlers.TerminalBridge.postMessage(text);
  else if (window.parent !== window)
    window.parent.postMessage(
      { channel: "st-terminal", ...message },
      "*",
    );
};
let active = false,
  busy = false,
  ack = 0,
  id = "",
  phase = "closed";
let dimensions = { cols: 80, rows: 24 };
let english = false;
const labels: Record<string, string> = {
  Клавиатура: "Keyboard",
  Вставить: "Paste",
  "Подключение…": "Connecting…",
  "SSH подключён": "SSH connected",
  "Сессия завершена": "Session ended",
  "Соединение потеряно": "Connection lost",
};
const label = (s: string) => (english ? (labels[s] ?? s) : s);
const status = document.getElementById("status")!;
const screen = new Screen(
  document.getElementById("screen")!,
  (data) => post({ type: "input", data }),
  (cols, rows) => {
    dimensions = { cols, rows };
    if (active && phase === "ready") post({ type: "resize", cols, rows });
  },
  (text) => post({ type: "confirmPaste", text }),
);
// Only the desktop renderer is framed. Phones keep the touch layout and native bridge.
if (window.parent !== window) {
  document.body.classList.add("terminalEmbedded");
  screen.term.options.theme = { background: "#141d2a", foreground: "#e2ebf7", cursor: "#a7c7ff" };
  const motion = window.matchMedia("(prefers-reduced-motion: reduce)");
  const updateCursor = () => { screen.term.options.cursorBlink = !motion.matches; };
  updateCursor();
  motion.addEventListener("change", updateCursor);
}
const api = {
  language: (code: string) => {
    english = code === "en";
    document.documentElement.lang = code;
    for (const button of document.querySelectorAll("button[data-label]"))
      button.textContent = label(button.getAttribute("data-label")!);
  },
  session: (next: string) => {
    id = next;
    ack = 0;
    busy = false;
    active = !!id;
    phase = active ? "connecting" : "closed";
    screen.term.options.disableStdin = true;
    screen.term.reset();
    screen.layout();
    screen.term.focus();
  },
  receive: async (frame: TerminalFrame) => {
    if (frame.id !== id) return;
    const was = phase;
    phase = frame.phase;
    screen.term.options.disableStdin = phase !== "ready";
    if (phase === "ready" && was !== "ready")
      post({ type: "resize", ...dimensions });
    status.textContent =
      frame.error ??
      frame.reason ??
      label(
        {
          connecting: "Подключение…",
          ready: "SSH подключён",
          closed: "Сессия завершена",
          failed: "Соединение потеряно",
        }[frame.phase] ?? frame.phase,
      );
    await screen.feed(frame.data);
    if (frame.id !== id) return;
    ack = frame.next;
    busy = false;
    if (
      (frame.phase === "closed" || frame.phase === "failed") &&
      !frame.pending &&
      !frame.data
    )
      active = false;
  },
  error: (text: string) => {
    status.textContent = text;
    busy = false;
  },
  paste: (text: string, confirmed = false) => {
    try {
      confirmed ? screen.acceptPaste(text) : screen.requestPaste(text);
    } catch (e) {
      status.textContent = String(e);
    }
  },
};
window.SecretTerminal = api;
if (window.parent !== window)
  window.addEventListener("message", (event) => {
    if (
      event.source !== window.parent ||
      event.data?.channel !== "st-terminal-host"
    )
      return;
    const { method, value, confirmed } = event.data;
    switch (method) {
      case "session":
        if (typeof value === "string") api.session(value);
        break;
      case "language":
        if (typeof value === "string") api.language(value);
        break;
      case "receive":
        if (
          value &&
          typeof value.data === "string" &&
          value.data.length <= 22000
        )
          void api.receive(value);
        break;
      case "paste":
        if (typeof value === "string" && value.length <= 65536)
          api.paste(value, confirmed === true);
        break;
      case "error":
        if (typeof value === "string") api.error(value);
        break;
    }
  });
for (const [label, key] of [
  ["Клавиатура", ""],
  ["Tab", "\t"],
  ["Esc", "\x1b"],
  ["Ctrl C", "\x03"],
  ["Ctrl D", "\x04"],
  ["↑", "\x1b[A"],
  ["↓", "\x1b[B"],
  ["←", "\x1b[D"],
  ["→", "\x1b[C"],
  ["Вставить", "paste"],
]) {
  const button = document.createElement("button");
  button.textContent = label;
  button.setAttribute("data-label", label);
  button.onclick = () =>
    key === "paste" ? post({ type: "clipboard" }) : screen.key(key);
  document.getElementById("keys")!.append(button);
}
setInterval(() => {
  if (active && !busy) {
    busy = true;
    post({ type: "poll", ack });
  }
}, 100);
post({ type: "ready" });
