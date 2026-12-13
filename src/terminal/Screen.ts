import { Terminal } from "@xterm/xterm";
import { FitAddon } from "@xterm/addon-fit";
import "@xterm/xterm/css/xterm.css";
import "./screen.css";
export type TerminalFrame = {
  id: string;
  phase: string;
  data: string;
  next: number;
  pending: boolean;
  exit_code: number | null;
  reason: string | null;
  error?: string;
};
export const encode = (bytes: Uint8Array) =>
  btoa(Array.from(bytes, (b) => String.fromCharCode(b)).join(""));
export class Screen {
  term: Terminal;
  fit: FitAddon;
  observer: ResizeObserver;
  constructor(
    public element: HTMLElement,
    public send: (data: string) => void,
    public resize: (cols: number, rows: number) => void,
    public confirmPaste: (text: string) => void,
  ) {
    this.term = new Terminal({
      disableStdin: true,
      cursorBlink: true,
      scrollback: 2000,
      fontSize: 14,
      convertEol: false,
      logLevel: "off",
      allowProposedApi: true,
      linkHandler: { activate: () => {} },
      theme: {
        background: "#102027",
        foreground: "#e0f0ef",
        cursor: "#50ddcc",
      },
    });
    this.fit = new FitAddon();
    this.term.loadAddon(this.fit);
    this.term.open(element);
    this.term.parser.registerOscHandler(52, () => true);
    this.term.onData((text) => {
      if (this.term.options.disableStdin) return;
      const bytes = new TextEncoder().encode(text);
      for (let n = 0; n < bytes.length; n += 8192)
        this.send(encode(bytes.subarray(n, n + 8192)));
    });
    this.term.onBinary((text) => {
      if (!this.term.options.disableStdin) this.send(btoa(text));
    });
    this.term.onResize(({ cols, rows }) => this.resize(cols, rows));
    this.observer = new ResizeObserver(() => this.layout());
    this.observer.observe(element);
    element.addEventListener("paste", this.paste, true);
    const area = this.term.textarea;
    if (area) {
      area.setAttribute("autocorrect", "off");
      area.setAttribute("autocapitalize", "off");
      area.spellcheck = false;
    }
  }
  private paste = (event: ClipboardEvent) => {
    event.preventDefault();
    event.stopImmediatePropagation();
    this.requestPaste(event.clipboardData?.getData("text/plain") ?? "");
  };
  requestPaste(text: string) {
    if (new TextEncoder().encode(text).length > 65536)
      throw Error("Размер вставки больше 64 КиБ.");
    if (/[\r\n\x00-\x08\x0b-\x1f\x7f]/.test(text)) this.confirmPaste(text);
    else this.acceptPaste(text);
  }
  acceptPaste(text: string) {
    this.term.paste(text);
    this.term.focus();
  }
  layout() {
    if (this.element.clientWidth > 40 && this.element.clientHeight > 40) {
      const d = this.fit.proposeDimensions();
      if (d)
        this.term.resize(
          Math.max(20, Math.min(500, d.cols)),
          Math.max(5, Math.min(200, d.rows)),
        );
    }
  }
  feed(data: string): Promise<void> {
    return new Promise((resolve) => {
      if (!data) {
        resolve();
        return;
      }
      this.term.write(
        Uint8Array.from(atob(data), (c) => c.charCodeAt(0)),
        resolve,
      );
    });
  }
  key(text: string) {
    if (this.term.options.disableStdin) {
      this.term.focus();
      return;
    }
    this.send(encode(new TextEncoder().encode(text)));
    this.term.focus();
  }
  dispose() {
    this.observer.disconnect();
    this.element.removeEventListener("paste", this.paste, true);
    this.term.dispose();
  }
}
