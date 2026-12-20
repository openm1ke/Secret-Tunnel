import { useEffect, useRef, useState } from "react";
import { invoke } from "@tauri-apps/api/core";
import { t, getLanguage, translateMessage } from "./i18n";
import { Plug, Unplug } from "lucide-react";
import { ToolServer, ToolConnectionInfo } from "./ServerTools";
type Frame = {
  id: string;
  phase: string;
  data: string;
  next: number;
  pending: boolean;
  exit_code: number | null;
  reason: string | null;
};
function PasteConfirmation({ onCancel, onConfirm }: { onCancel: () => void; onConfirm: () => void }) {
  const ref = useRef<HTMLDialogElement>(null);
  useEffect(() => {
    const dialog = ref.current!;
    dialog.showModal();
    return () => dialog.close();
  }, []);
  return <dialog ref={ref} className="confirmationDialog" aria-labelledby="paste-warning" onCancel={onCancel}>
    <p id="paste-warning">{t("Вставка содержит переносы строк или управляющие символы и может выполнить команды. Продолжить?")}</p>
    <div>
      <button onClick={onCancel}>{t("Отмена")}</button>
      <button className="primary" onClick={onConfirm}>{t("Вставить")}</button>
    </div>
  </dialog>;
}

export default function TerminalPanel({
  servers,
  defaultServer,
  active,
}: {
  servers: { id: string; name: string }[];
  defaultServer: string;
  active: boolean;
}) {
  const [server, setServer] = useState(defaultServer || servers[0]?.id || ""),
    [phase, setPhase] = useState("idle"),
    [error, setError] = useState(""),
    [paste, setPaste] = useState<string | null>(null),
    [loaded, setLoaded] = useState(false),
    [url, setUrl] = useState(""),
    [loadError, setLoadError] = useState(false),
    [reload, setReload] = useState(0);
  const [sessionServer, setSessionServer] = useState<{id: string; name: string}>();
  const view = useRef<HTMLIFrameElement>(null),
    id = useRef("");
  const running = phase === "connecting" || phase === "ready";
  useEffect(() => {
    // Switching tabs preserves the PTY. Its server must stay identifiable, even if a profile is deleted.
    if (!running && !servers.some(item => item.id === server)) setServer(servers[0]?.id || "");
  }, [running, servers, server]);
  const terminalRequest = async (action: unknown, serverId: string | null = null): Promise<Frame> => {
    const raw = await invoke<string>("terminal_api", {serverId, request: JSON.stringify({version: 1, action})});
    const reply = JSON.parse(raw);
    if (reply.version !== 1) throw Error(t("Версия API туннеля не поддерживается. Обновите приложение."));
    if (reply.status !== "ok") throw Error(reply.value?.message || t("Не удалось обработать ответ ядра."));
    return reply.value as Frame;
  };
  const io = (request: unknown) => terminalRequest({op: "action", request});
  const render = (method: string, value: unknown, confirmed = false) =>
    view.current?.contentWindow?.postMessage(
      { channel: "st-terminal-host", method, value, confirmed },
      "*",
    );
  useEffect(() => {
    let disposed = false;
    let inputChain = Promise.resolve();
    let queuedBytes=0;
    void invoke<string>("terminal_viewer_url")
      .then((value) => {
        if (!disposed) setUrl(value);
      })
      .catch((e) => setError(String(e)));
    const listener = async (event: MessageEvent) => {
      if (
        event.source !== view.current?.contentWindow ||
        event.origin !== "null" ||
        event.data?.channel !== "st-terminal"
      )
        return;
      const msg = event.data;
      try {
        if (msg.type === "ready") {
          setLoaded(true);
          setLoadError(false);
          render("language", getLanguage());
          if (id.current) render("session", id.current);
          return;
        }
        if (msg.id!==id.current)return;
        if (
          msg.type === "confirmPaste" &&
          typeof msg.text === "string" &&
          msg.text.length <= 65536
        ) {
          setPaste(msg.text);
          return;
        }
        if (msg.type === "clipboard") {
          try {
            render("paste", await navigator.clipboard.readText());
          } catch {
            setError(t("Для вставки используйте Ctrl+V или Cmd+V."));
          }
          return;
        }
        const session = id.current;
        if (!session) return;
        let request: unknown;
        switch (msg.type) {
          case "poll":
            request = { op: "poll", id: session, ack: msg.ack };
            break;
          case "input":
            if (typeof msg.data !== "string" || msg.data.length > 22000) return;
            if(queuedBytes+msg.data.length>90000)throw Error(t("Очередь ввода заполнена. Дождитесь обработки команды."));
            queuedBytes+=msg.data.length;
            // Native IPC promises may complete out of order. Preserve keystroke order.
            const length=msg.data.length;
            inputChain=inputChain.catch(()=>{}).then(async()=>{
              try {if(!disposed&&id.current===session)await io({op:"input",id:session,data:msg.data});}
              finally {queuedBytes-=length;}
            });
            await inputChain;
            return;
          case "resize":
            request = {
              op: "resize",
              id: session,
              size: { cols: msg.cols, rows: msg.rows },
            };
            break;
          default:
            return;
        }
        const frame = await io(request);
        if (disposed || id.current !== session) return;
        if (msg.type === "poll") {
          setPhase(frame.phase);
          if (frame.reason) setError(translateMessage(frame.reason));
          render("receive", frame);
        }
      } catch (e) {
        if (!disposed) {
          setError(translateMessage(String(e)));
          render("error", translateMessage(String(e)));
        }
      }
    };
    window.addEventListener("message", listener);
    return () => {
      disposed = true;
      window.removeEventListener("message", listener);
      const session = id.current;
      id.current = "";
      if (session) void io({ op: "close", id: session });
    };
  }, []);
  useEffect(() => {
    if (active) render("language", getLanguage());
  }, [active]);
  useEffect(() => {
    if (!url || loaded) return;
    const timer = setTimeout(() => setLoadError(true), 10000);
    return () => clearTimeout(timer);
  }, [url, loaded, reload]);
  async function connect() {
    const session = crypto.randomUUID().replace(/-/g, "");
    const previous = id.current;
    if (previous) void io({ op: "close", id: previous });
    id.current = session;
    setError("");
    setSessionServer(servers.find(item => item.id === server));
    setPhase("connecting");
    try {
      const frame = await terminalRequest({op:"open",id:session,size:{cols:80,rows:24}}, server);
      if (id.current === session) {
        setPhase(frame.phase);
        render("session", session);
      }
    } catch (e) {
      if (id.current === session) {
        setPhase("failed");
        setError(translateMessage(String(e)));
      }
    }
  }
  function close() {
    const session = id.current;
    id.current = "";
    if (session)
      void io({ op: "close", id: session }).catch((e) => setError(String(e)));
    setPhase("closed");
    setPaste(null);
    render("session", "");
  }
  return (
    <section className="terminalPanel" aria-label={t("SSH-терминал")}>
      <div className="serverTools">
        <ToolServer servers={running && sessionServer ? [sessionServer] : servers} value={server} disabled={running} onChange={setServer}/>
        {running ? (
          <button onClick={close}><Unplug size={15}/>{t("Отключить")}</button>
        ) : (
          <button className="primary" disabled={!server || !loaded} onClick={() => void connect()}>
            <Plug size={15}/>{t("Подключить")}
          </button>
        )}
        <span role="status" className={`sideState phase-${phase === "ready" ? "running" : phase === "connecting" ? "starting" : phase === "failed" ? "error" : "stopped"}`}>
          <i className="pulse"/>
          <span>{phase === "ready" ? t("Подключено") : phase === "connecting" ? t("Подключаемся…")
            : phase === "failed" ? t("Не удалось подключиться") : phase === "idle" ? t("Не подключён") : t("Сессия завершена")}</span>
        </span>
      </div>
      <ToolConnectionInfo terminal/>
      {loadError && !loaded && (
        <div role="alert" className="toolError">
          <p>{t("Не удалось загрузить экран терминала. Попробуйте открыть его заново.")}</p>
          <button onClick={() => {
            setLoadError(false);
            setLoaded(false);
            setReload((n) => n + 1);
          }}>{t("Перезагрузить экран терминала")}</button>
        </div>
      )}
      {error && (
        <div role="alert" className="toolError">
          {error}
        </div>
      )}
      <iframe
        ref={view}
        key={reload}
        src={url || undefined}
        sandbox="allow-scripts"
        title={t("SSH-терминал")}
        className="terminalFrame"
      />
      {paste !== null && active && (
        <PasteConfirmation onCancel={() => setPaste(null)} onConfirm={() => {
          render("paste", paste, true);
          setPaste(null);
        }}/>
      )}
    </section>
  );
}
