import { useEffect, useRef, useState } from "react";
import { invoke } from "@tauri-apps/api/core";
import { File, Folder, ListChecks, Pause, Play, Trash2 } from "lucide-react";
import { t, translateMessage } from "./i18n";
import { formatFileBytes } from "./components";

type Counts = { completed: number; count: number; total_bytes: number; completed_bytes: number };
type Queue = Counts & { entries: { name: string; directory: boolean; bytes: number }[] };
type Progress = {
  busy: boolean;
  done: number;
  total: number;
  queue?: (Counts & { name: string }) | null;
  recovery?: { phase: "running" | "retrying" | "waiting_network"; attempt: number } | null;
};
type Run = (label: string, task: () => Promise<void>) => Promise<void>;

export function useDriveQueue(serverId: string, ready: boolean, busy: boolean, run: Run,
  changed: () => void, notify: (message: string) => void) {
  const [queue, setQueue] = useState<Queue | null>(null);
  const [progress, setProgress] = useState<Progress | null>(null);
  const [sending, setSending] = useState(false);
  const [pausing, setPausing] = useState(false);
  const [failed, setFailed] = useState(false);
  const [readError, setReadError] = useState("");
  const [progressError, setProgressError] = useState("");
  const [confirmClear, setConfirmClear] = useState(false);
  const [expanded, setExpanded] = useState(false);
  const pause = useRef(false);
  const revision = useRef(0);

  async function load() {
    if (!ready) return;
    const token = ++revision.current;
    try {
      const value = await invoke<Queue | null>("drive_batch", { serverId, action: { op: "status" } });
      if (token !== revision.current) return;
      setQueue(value);
      setReadError("");
    } catch (error) {
      if (token === revision.current) setReadError(translateMessage(String(error)));
    }
  }

  useEffect(() => {
    if (ready) void load();
    else { setQueue(null); setReadError(""); }
    return () => { revision.current++; };
  }, [serverId, ready]);

  useEffect(() => {
    // The local progress command is global. Only the owner of the run may display or pause it.
    if (!sending) return;
    let current = true;
    let timer: ReturnType<typeof setTimeout>;
    async function poll() {
      try {
        const value = await invoke<Progress>("drive_batch_progress", { cancel: false });
        if (current) { setProgress(value.busy ? value : null); setProgressError(""); }
      } catch {
        if (current) { setProgress(null); setProgressError(t("Ждём данные о передаче…")); }
      }
      if (current) timer = setTimeout(poll, 500);
    }
    void poll();
    return () => { current = false; clearTimeout(timer); };
  }, [sending]);

  async function start() {
    revision.current++;
    pause.current = false;
    setSending(true);
    setPausing(false);
    setFailed(false);
    setProgress(null);
    setProgressError("");
    setConfirmClear(false);
    try {
      await invoke("drive_batch", { serverId, action: { op: "run" } });
    } catch (error) {
      // Cancellation has its own native response. A concurrent upload error still matters.
      if (!pause.current || String(error) !== "Передача остановлена") {
        setFailed(true);
        throw error;
      }
    } finally {
      setSending(false);
      setProgress(null);
      setProgressError("");
      await load();
      changed();
    }
    if (!pause.current) notify(t("Файлы отправлены. Обновляем Drive."));
  }

  async function requestPause() {
    if (pause.current) return;
    pause.current = true;
    setPausing(true);
    try {
      await invoke("drive_batch_progress", { cancel: true });
    } catch (error) {
      pause.current = false;
      setPausing(false);
      setReadError(translateMessage(String(error)));
    }
  }

  function enqueue(op: "files" | "folder" | "paths", folder: string | null, paths?: string[]) {
    void run(t("Подготавливаем очередь…"), async () => {
      const value = await invoke<Queue | null>("drive_batch", { serverId, action: { op, folder, ...(paths ? { paths } : {}) } });
      if (!value) return;
      setQueue(value);
      setExpanded(false);
      await start();
    });
  }

  const counts = progress?.queue ?? queue;
  const completed = counts?.completed ?? 0;
  const currentName = progress?.queue?.name || queue?.entries[completed]?.name;
  const recovery = progress?.recovery;
  const retrying = recovery && recovery.phase !== "running";
  const label = !sending ? failed ? t("Передача прервана") : t("Очередь приостановлена")
    : pausing ? t("Ставим на паузу…")
    : recovery?.phase === "waiting_network" ? t("Ожидаем сеть")
    : recovery?.phase === "retrying" ? t("Повторная попытка · {0}", recovery.attempt)
    : t("Отправка в Drive…");
  const fileProgress = progress && progress.queue && progress.total > 0;
  const panel = queue || sending ? <section className="driveQueue" aria-label={t("Очередь загрузки")}
    data-state={failed ? "error" : !sending || retrying || pausing ? "waiting" : "active"}>
    <div className="queueOverview">
      <div className="queueInfo">
        <h3><ListChecks size={17}/>{t("Очередь загрузки")}</h3>
        <strong role="status">{label}</strong>
        <span>{t("Завершено {0} из {1}", completed, counts?.count ?? 0)}</span>
      </div>
      <div className="filesActions">
        {sending ? <button disabled={pausing} onClick={requestPause}><Pause size={15}/>{t("Пауза")}</button> :
          !confirmClear && <>
            <button className="primary" disabled={busy || !ready} onClick={() => void run(t("Отправка в Drive…"), start)}>
              <Play size={15}/>{t("Продолжить очередь")}</button>
            <button className="driveIcon" disabled={busy} title={t("Удалить очередь")} aria-label={t("Удалить очередь")}
              onClick={() => setConfirmClear(true)}><Trash2 size={16}/></button>
          </>}
      </div>
    </div>
    {currentName && <p className="queueName" title={currentName}>{currentName}</p>}
    {progressError ? <p className="filesCaution">{progressError}</p> : fileProgress ?
      <div className="queueProgress">
        <progress aria-label={t("Текущий файл")} max={progress.total} value={progress.done}/>
        <span>{Math.min(100, Math.floor(progress.done / progress.total * 100))}% · {formatFileBytes(progress.done)} / {formatFileBytes(progress.total)}</span>
      </div> : counts && <div className="queueProgress">
        <progress aria-label={t("Очередь загрузки")} max={Math.max(1, counts.count)} value={completed}/>
        <span>{t("Всего: {0}", formatFileBytes(counts.total_bytes))}</span>
      </div>}
    {confirmClear && !sending && <div className="queueConfirm" role="alert">
      <p>{t("Удалить очередь и незавершённую отправку? Уже загруженные файлы сохранятся.")}</p>
      <div className="filesActions">
        <button onClick={() => setConfirmClear(false)}>{t("Отмена")}</button>
        <button className="danger" onClick={() => {
          setConfirmClear(false);
          void run(t("Отменяем отправку…"), async () => {
            await invoke("drive_batch", { serverId, action: { op: "discard" } });
            await load();
            changed();
          });
        }}>{t("Подтвердить удаление очереди")}</button>
      </div>
    </div>}
    {queue && <details open={expanded} onToggle={event => setExpanded(event.currentTarget.open)}>
      <summary>{t("Файлы в очереди · {0}", queue.count)}</summary>
      {expanded && <ul className="driveQueueRows">{queue.entries.map((entry, index) => {
        const Icon = entry.directory ? Folder : File;
        return <li key={index} aria-current={index === completed ? "step" : undefined}>
          <Icon size={15}/><span title={entry.name}>{entry.name}</span>
          <small>{index < completed ? t("Готово") : index === completed ? label : t("В очереди")}</small>
          <small>{entry.directory ? "—" : formatFileBytes(entry.bytes)}</small>
        </li>;
      })}</ul>}
    </details>}
  </section> : null;
  return { enqueue, panel, pending: !!queue, sending, readError, reload: load };
}
