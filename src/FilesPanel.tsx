import { useEffect, useRef, useState } from "react";
import { invoke } from "@tauri-apps/api/core";
import { Download, FolderOpen, KeyRound, Link2, Pause, Play, RefreshCcw } from "lucide-react";
import DriveExplorer, { type Catalog, type DriveChange, type StoredFile } from "./DriveExplorer";
import SharePanel, { type ShareSource } from "./SharePanel";
import FileTraffic from "./FileTraffic";
import { formatFileBytes as formatBytes } from "./components";
import { t, translateMessage } from "./i18n";

type Server = { id: string; name: string };
type Job = {
  id: string;
  state: "queued" | "fetching" | "publishing" | "ready" | "cancelled" | "failed";
  received_bytes: number;
  max_bytes: number;
  fault: string | null;
  object_id: string | null;
};
type Snapshot = {
  version: number;
  jobs: Job[];
  worker_running: boolean;
  staging_reserved_bytes: number;
  staging_limit_bytes: number;
  max_input_bytes?: number | null;
};

type UploadState = {
  id: string;
  name: string | null;
  stage: "encrypting" | "sending" | "pausing" | "paused" | "cancelling";
  bytes: number;
  offset: number;
};
type UploadAction = { op: "pick"; title: string; folder: string | null;
  version?: { id: string; revision: NonNullable<Catalog["revision"]> } } | { op: "resume" | "cancel"; id: string };
type Labels = Record<string, string>;
type View = "drive" | "download" | "share";

function fileName(source: string) {
  try {
    const path = new URL(source).pathname;
    return decodeURIComponent(path.slice(path.lastIndexOf("/") + 1)).replace(/[\x00-\x1f\x7f/\\]/g, "").slice(0, 120);
  } catch {
    return "";
  }
}

function jobState(state: Job["state"]) {
  switch (state) {
    case "queued": return t("В очереди");
    case "fetching": return t("Загружается на сервер");
    case "publishing": return t("Шифруется на сервере");
    case "ready": return t("Готово в Drive");
    case "cancelled": return t("Отменено");
    case "failed": return t("Загрузка прервалась");
  }
}

function jobFailure(fault: string | null) {
  switch (fault) {
    case "address_policy": return t("DNS источника не вернул разрешённый публичный адрес.");
    case "limit": return t("Превышен размер файла или квота сервера.");
    case "network": return t("Соединение с источником прервалось.");
    case "source": return t("Источник вернул неподдерживаемый ответ HTTPS.");
    case "storage": return t("Сервер не записал файл. Проверьте место и права.");
    default: return t("Проверьте ссылку и состояние сервера.");
  }
}

export default function FilesPanel({ servers, defaultServer }: { servers: Server[]; defaultServer: string }) {
  const [selected, setSelected] = useState(defaultServer);
  const [operating, setOperating] = useState(false);
  const server = servers.find(item => item.id === selected) ?? servers.find(item => item.id === defaultServer) ?? servers[0];
  return <article className="filesPanel" aria-label={t("Файлы")}>
    <header className="filesHeader">
      <h2>{t("Файлы")}</h2>
      {server && <div className="filesServer">
        <label htmlFor="files-server">{t("Сервер")}</label>
        <select id="files-server" value={server.id} disabled={operating} onChange={event => setSelected(event.target.value)}>
          {servers.map(item => <option key={item.id} value={item.id}>{item.name}</option>)}
        </select>
      </div>}
    </header>
    {server ? <FileWorkspace key={server.id} serverId={server.id} setOperating={setOperating}/> :
      <p className="panel">{t("Добавьте сервер в разделе «Серверы».")}</p>}
  </article>;
}

function FileWorkspace({ serverId, setOperating }: { serverId: string; setOperating: (value: boolean) => void }) {
  const [view, setView] = useState<View>("drive");
  const [toShare, setToShare] = useState<ShareSource | null>(null);
  const [revision, setRevision] = useState(0);
  const [jobs, setJobs] = useState<Snapshot | null>(null);
  const [catalog, setCatalog] = useState<Catalog | null>(null);
  const [upload, setUpload] = useState<UploadState | null>(null);
  const [sending, setSending] = useState(false);
  const [keyPresent, setKeyPresent] = useState<boolean | null>(null);
  const [showKey, setShowKey] = useState(false);
  const [refreshing, setRefreshing] = useState(false);
  const [keyError, setKeyError] = useState("");
  const [loadError, setLoadError] = useState("");
  const [operationError, setOperationError] = useState("");
  const [fullTrash, setFullTrash] = useState<{ file: StoredFile; catalog: Catalog } | null>(null);
  const [message, setMessage] = useState("");
  const [operation, setOperation] = useState<string | null>(null);
  const activeOperation = useRef(false);
  const [source, setSource] = useState("");
  const [maxMiB, setMaxMiB] = useState("100");
  const maxInputMiB = jobs?.max_input_bytes == null ? null : Math.floor(jobs.max_input_bytes / 1024 ** 2);
  const insufficientRoom = maxInputMiB != null && (maxInputMiB < 1 || Number(maxMiB) > maxInputMiB);
  const submissionId = useRef<string | null>(null);
  const [labels, setLabels] = useState<Labels>({});
  const [backup, setBackup] = useState<"export" | "restore" | null>(null);
  const [password, setPassword] = useState("");
  const [passwordRepeat, setPasswordRepeat] = useState("");

  useEffect(() => {
    let current = true;
    invoke<boolean>("files_key", { create: false }).then(value => {
      if (current) setKeyPresent(value);
    }).catch(error => {
      if (current) setKeyError(String(error));
    });
    return () => { current = false; };
  }, []);

  useEffect(() => {
    if (view !== "download" || operation) return;
    let current = true;
    let timer: ReturnType<typeof setTimeout>;
    async function read() {
      try {
        const snapshot = await invoke<Snapshot>("download_jobs", { serverId, command: { op: "snapshot" } });
        if (!current) return;
        if (snapshot.version !== 1) throw t("Версия файлового сервиса не поддерживается.");
        setJobs(snapshot);
        setLoadError("");
        if (snapshot.worker_running && snapshot.jobs.some(job => ["queued", "fetching", "publishing"].includes(job.state))) {
          timer = setTimeout(read, 3000);
        }
      } catch (error) {
        if (current) setLoadError(String(error));
      }
    }
    void read();
    return () => { current = false; clearTimeout(timer); };
  }, [view, revision, operation, serverId]);

  useEffect(() => {
    if (view !== "drive" || (keyPresent === null && !keyError)) return;
    let current = true;
    setRefreshing(true);
    invoke<Catalog>("drive_page", { serverId }).then(value => {
      if (!current) return;
      setCatalog(value);
      setLoadError("");
    }).catch(error => {
      if (current) setLoadError(String(error));
    }).finally(() => { if (current) setRefreshing(false); });
    return () => { current = false; };
  }, [view, revision, serverId, keyPresent, keyError]);

  useEffect(() => {
    if (view !== "drive") return;
    let current = true;
    let timer: ReturnType<typeof setTimeout>;
    // Poll local progress only. Reading a page opens a separate SSH session.
    async function readUpload(wasActive: boolean) {
      try {
        const state = await invoke<UploadState | null>("drive_upload_state", { serverId });
        if (!current) return;
        setUpload(state);
        const active = !!state && state.stage !== "paused";
        if (sending || active) timer = setTimeout(() => readUpload(active), 500);
        else if (wasActive) setRevision(value => value + 1);
      } catch (error) {
        if (current) setOperationError(String(error));
      }
    }
    void readUpload(false);
    return () => { current = false; clearTimeout(timer); };
  }, [view, serverId, revision, sending, keyPresent]);

  useEffect(() => {
    if (!jobs) return;
    setLabels(previous => {
      let next = previous;
      for (const job of jobs.jobs) {
        const name = previous[job.id];
        if (name && job.object_id && previous[job.object_id] !== name) next = { ...next, [job.object_id]: name };
      }
      return next;
    });
  }, [jobs]);

  async function act(label: string, operation: () => Promise<void>) {
    if (activeOperation.current) return;
    activeOperation.current = true;
    setOperating(true);
    setOperation(label);
    setFullTrash(null);
    setOperationError("");
    setMessage("");
    try {
      await operation();
    } catch (error) {
      setOperationError(String(error));
    } finally {
      activeOperation.current = false;
      setOperating(false);
      setOperation(null);
    }
  }

  function switchView(next: View) {
    if (next === view) return;
    setView(next);
    setRefreshing(false);
    setToShare(null);
    setLoadError("");
    setOperationError("");
    setMessage("");
  }

  function requestDownload(event: React.FormEvent) {
    event.preventDefault();
    if (insufficientRoom) return;
    const maxBytes = Number(maxMiB) * 1024 ** 2;
    if (!Number.isSafeInteger(maxBytes) || maxBytes <= 0) return setOperationError(t("Укажите положительный лимит размера."));
    void act(t("Добавляем загрузку…"), async () => {
      const url = source.trim();
      const id = submissionId.current ?? crypto.randomUUID();
      submissionId.current = id;
      const name = fileName(url);
      if (name) setLabels(previous => ({ ...previous, [id]: name }));
      await invoke("download_jobs", { serverId, command: { op: "enqueue", id, url, max_bytes: maxBytes } });
      submissionId.current = null;
      setSource("");
      setMessage(t("Задание добавлено."));
    });
  }

  function changeJob(op: "retry" | "cancel" | "forget", job: Job) {
    void act(t("Обновляем задание…"), async () => {
      await invoke("download_jobs", { serverId, command: { op, id: job.id } });
      setRevision(value => value + 1);
    });
  }

  function changeDrive(change: DriveChange) {
    if (!catalog?.revision) return;
    const revision = catalog.revision;
    void act(t("Сохраняем изменения…"), async () => {
      const next = await invoke<Catalog>("drive_edit", { serverId, edit: { revision, change } }).catch(error => {
        if (change.op !== "trash" || String(error) !== "DRIVE_TRASH_FULL") throw error;
        const file = change.ids.length === 1 && catalog.files.find(item => item.id === change.ids[0]);
        if (file) setFullTrash({file, catalog});
        throw t("Места для записи в корзину нет. Файлы сохранены. Освободите место в корзине или увеличьте квоту сервера.");
      });
      setCatalog(next);
      if (change.op === "trash" || change.op === "trash_version") setMessage(t("Перемещено в корзину."));
      if (change.op === "restore") setMessage(t("Файлы восстановлены."));
      if (change.op === "restore_version") setMessage(t("Версия восстановлена. Предыдущая сохранена в истории."));
    });
  }

  function saveFile(file: StoredFile) {
    void act(t("Получаем и расшифровываем файл…"), async () => {
      if (await invoke<boolean>("drive_save", { serverId, id: file.id, name: file.name ?? labels[file.id] ?? "",
        expected: file.expected ?? null, title: t("Сохранить файл из Drive") })) {
        setMessage(t("Файл сохранён."));
      }
    });
  }

  function sendFile(action: UploadAction) {
    void act(t("Отправка в Drive…"), async () => {
      setSending(true);
      try {
        const result = await invoke<"sent" | "cancelled" | "paused" | "version" | "unconfirmed" | null>("drive_upload", { serverId, action });
        if (result === "sent") setMessage(t("Файл сохранён в Drive."));
        if (result === "version") setMessage(t("Новая версия загружена. Предыдущая сохранена в истории."));
        if (result === "unconfirmed") setOperationError(t("Файл загружен. Не удалось подтвердить смену версии. Проверьте историю и список файлов."));
        if (result === "cancelled") setMessage(t("Отправка отменена."));
        if (result !== "paused") setUpload(null);
      } finally {
        setSending(false);
        setRevision(value => value + 1);
      }
    });
  }

  function removeFile(file: StoredFile, fullQuota = false) {
    if (!catalog?.revision || (fullQuota
      ? fullTrash?.catalog !== catalog || fullTrash.file.id !== file.id
      : catalog.trash[file.id] == null)) return;
    void act(t("Удаляем файл…"), async () => {
      const removed = await invoke<boolean>("drive_remove", {
        serverId, id: file.id, revision: catalog.revision, fullQuota,
        title: t("Удалить «{0}» и все его версии навсегда? Восстановить их будет невозможно.", file.name || titleFor(file.id)),
      });
      if (removed) {
        setRevision(value => value + 1);
        setMessage(t("Файл удалён навсегда."));
      }
    });
  }

  function keyBackup(event: React.FormEvent) {
    event.preventDefault();
    const restore = backup === "restore";
    if (!restore && password !== passwordRepeat) {
      setOperationError(t("Пароли резервной копии не совпадают."));
      return;
    }
    void act(restore ? t("Восстанавливаем ключ…") : t("Сохраняем резервную копию…"), async () => {
      const passphrase = password;
      setPassword("");
      setPasswordRepeat("");
      const saved = await invoke<boolean>("files_key_backup", {
        restore, passphrase, title: restore ? t("Открыть резервную копию ключа") : t("Сохранить резервную копию ключа"),
      });
      if (!saved) return;
      if (restore) setKeyPresent(true);
      setBackup(null);
      setMessage(restore ? t("Ключ восстановлен.") : t("Зашифрованная копия ключа сохранена."));
    });
  }

  const busy = operation !== null;
  const needsSetup = loadError === "FILES_SETUP_REQUIRED";
  const offerSetup = view !== "share" && (needsSetup || (!loadError && (view === "drive"
    ? catalog?.can_upload === false : jobs?.worker_running === false)));
  function prepareStorage() {
    void act(t("Настраиваем файлы на сервере…"), async () => {
      const downloads = await invoke<boolean>("files_setup", { serverId });
      setMessage(downloads ? t("Drive и Download готовы.") :
        t("Хранилище Drive готово. Для загрузок по ссылке проверьте пользовательскую службу systemd на сервере."));
      setRevision(value => value + 1);
    });
  }
  const titleFor = (id: string) => labels[id] || t("Файл {0}", id.slice(0, 8));
  return <>
    <div className="filesToolbar">
      <div className="filesViews" role="group" aria-label={t("Раздел файлов")}>
        <button aria-pressed={view === "drive"} disabled={busy} onClick={() => switchView("drive")}><FolderOpen size={16}/>Drive</button>
        <button aria-pressed={view === "download"} disabled={busy} onClick={() => switchView("download")}><Download size={16}/>Download</button>
        <button aria-pressed={view === "share"} disabled={busy} onClick={() => switchView("share")}><Link2 size={16}/>Share</button>
      </div>
      <div className="filesActions">
        <button disabled={busy || keyPresent !== true} aria-expanded={showKey || keyPresent === false || !!keyError}
          onClick={() => { setShowKey(!showKey); setBackup(null); setPassword(""); setPasswordRepeat(""); }}>
          <KeyRound size={16}/>{t("Ключ файлов")}
        </button>
        {view !== "share" && <button disabled={busy || (view === "drive" && refreshing)} onClick={() => {
          setOperationError(""); setMessage(""); setRevision(value => value + 1);
        }}><RefreshCcw size={16}/>{t("Обновить список")}</button>}
      </div>
    </div>

    <FileTraffic/>
    {offerSetup && <section className="panel filesSetup">
      <div>
        <h3>{needsSetup ? t("Подготовьте хранилище на сервере") :
          view === "drive" ? t("Для отправки файлов нужен новый агент") : t("Фоновая загрузка остановлена")}</h3>
        <p>{t("При необходимости установим подписанный агент и запустим службу загрузки через SSH. Ваши файлы и лимиты сохранятся.")}</p>
        {needsSetup && <p>{t("Новый агент оставит запас для системы и логов. Существующие лимиты сохранятся. Публичный доступ останется закрытым.")}</p>}
      </div>
      <button className="primary" disabled={busy || refreshing || !!upload} onClick={prepareStorage}>
        {t("Настроить файлы")}
      </button>
    </section>}

    {(showKey || (keyPresent === false && !needsSetup) || keyError) && <section className="panel filesKey">
      {keyError ? <p role="alert">{translateMessage(keyError)}</p> : keyPresent === null ? <p>{t("Проверяем ключ…")}</p> :
        <p className="panelIntro">{keyPresent ? t("Ключ хранится в системной связке ключей.")
          : t("Создайте ключ файлов или восстановите его из резервной копии.")}</p>}
      <div className="filesActions">
        {keyPresent === false && <button className="primary" disabled={busy} onClick={() => void act(t("Создаём ключ…"), async () => {
          setKeyPresent(await invoke<boolean>("files_key", { create: true }));
          setBackup(null);
        })}>{t("Создать ключ файлов")}</button>}
        {keyPresent !== null && <button disabled={busy} onClick={() => { setPassword(""); setPasswordRepeat(""); setBackup(keyPresent ? "export" : "restore"); }}>
          {keyPresent ? t("Резервная копия ключа") : t("Восстановить ключ")}
        </button>}
      </div>
      {backup && <form className="filesBackup" onSubmit={keyBackup}>
        <label>{t("Пароль резервной копии")}
          <input type="password" autoComplete={backup === "restore" ? "current-password" : "new-password"}
            minLength={12} maxLength={1024} required value={password} onChange={event => setPassword(event.target.value)}/>
        </label>
        {backup === "export" && <label>{t("Повторите пароль")}
          <input type="password" autoComplete="new-password" required value={passwordRepeat} onChange={event => setPasswordRepeat(event.target.value)} />
        </label>}
        <button className="primary" disabled={busy}>{backup === "restore" ? t("Выбрать резервную копию") : t("Сохранить копию")}</button>
        <button type="button" disabled={busy} onClick={() => { setBackup(null); setPassword(""); setPasswordRepeat(""); }}>{t("Отмена")}</button>
      </form>}
    </section>}

    {loadError && !needsSetup && <p className="filesError" role="alert">{translateMessage(loadError)}</p>}
    {operationError && <div className="filesError" role="alert">{translateMessage(operationError)}
      {fullTrash && fullTrash.catalog === catalog && view === "drive" && <div className="filesActions">
        <button className="danger" disabled={busy || refreshing} onClick={() => removeFile(fullTrash.file, true)}>
          {t("Удалить без корзины…")}</button>
        <span>{fullTrash.file.name || titleFor(fullTrash.file.id)}</span>
      </div>}
    </div>}
    {(operation || message) && !(sending && upload) && <p className="filesFeedback" role="status">{operation || message}</p>}

    {view === "share" ? <SharePanel serverId={serverId} source={toShare} hasKey={keyPresent === true} busy={busy}
      run={act} notify={setMessage} openDrive={() => switchView("drive")} clear={() => setToShare(null)} />
    : view === "download" ? <section className="panel">
      <header className="panelHead">
        <h2>{t("Загрузки")}</h2>
        {jobs && <span className={jobs.worker_running ? "filesHealthy" : "filesCaution"}>
          {jobs.worker_running ? t("Воркер запущен") : t("Воркер остановлен")}
        </span>}
      </header>
      {jobs && <>
        {!jobs.worker_running && <p className="panelIntro">{t("Задания начнут выполняться после запуска воркера на сервере.")}</p>}
        <p className="panelIntro">{t("Временное место {0} из {1}", formatBytes(jobs.staging_reserved_bytes), formatBytes(jobs.staging_limit_bytes))}</p>
        {maxInputMiB != null && <p className={insufficientRoom ? "filesCaution" : "panelIntro"}>
          {maxInputMiB < 1 ? t("Нет места для нового задания. Проверьте очередь и свободное место на диске.")
            : t("Для нового задания выберите лимит до {0} МиБ. В очереди хранятся исходник и зашифрованная копия.", maxInputMiB)}
        </p>}
      </>}
      <form className="filesForm" onSubmit={requestDownload}>
        <label>{t("HTTPS-ссылка")}
          <input type="url" required maxLength={2048} value={source} placeholder="https://"
            onChange={event => { setSource(event.target.value); submissionId.current = null; }}/>
        </label>
        <label>{t("Лимит файла, МиБ")}
          <input type="number" min={1} max={maxInputMiB ?? undefined} required value={maxMiB}
            onChange={event => { setMaxMiB(event.target.value); submissionId.current = null; }}/>
        </label>
        <button className="primary" disabled={busy || !keyPresent || !jobs || insufficientRoom || !!loadError}><Download size={16}/>{t("Добавить загрузку")}</button>
      </form>
      {jobs?.jobs.length === 0 && <p className="filesEmpty">{t("Загрузок пока нет.")}</p>}
      {jobs?.jobs.length ? <ul className="filesList">
        {jobs.jobs.map(job => <li key={job.id} className="filesRow">
          <div className="filesMeta">
            <strong>{titleFor(job.id)}</strong>
            <span>{jobState(job.state)} · {formatBytes(job.received_bytes)}</span>
            {job.state === "fetching" && <progress aria-label={t("Загрузка в процессе")}/>}
            {job.state === "failed" && <span className="filesCaution">{jobFailure(job.fault)}</span>}
          </div>
          <div className="filesActions">
            {job.state === "failed" && <button disabled={busy} onClick={() => changeJob("retry", job)}>{t("Повторить")}</button>}
            {job.state === "ready" && <button disabled={busy} onClick={() => switchView("drive")}>{t("Открыть Drive")}</button>}
            {job.state === "ready" || job.state === "cancelled"
              ? <button disabled={busy} onClick={() => changeJob("forget", job)}>{t("Убрать из истории")}</button>
              : <button disabled={busy} onClick={() => changeJob("cancel", job)}>{t("Отменить загрузку")}</button>}
          </div>
        </li>)}
      </ul> : null}
    </section> : !catalog ? (!loadError && <p role="status">{t("Читаем каталог…")}</p>) :
      <DriveExplorer catalog={catalog} busy={busy || refreshing || !!loadError} canRead={!!keyPresent} uploading={!!upload}
        onCapacity={capacity => void act(t("Меняем лимит Drive…"), async () => {
          try {
            await invoke("files_capacity", { serverId, adaptive: !capacity.adaptive,
              bytes: capacity.fixed_bytes, objects: capacity.max_objects });
          } finally {
            setRevision(value => value + 1);
          }
        })}
        label={titleFor} onUpload={(folder, id) => {
          if (id && !catalog.revision) return;
          sendFile({ op: "pick", folder, title: id ? t("Выберите новую версию файла") : t("Выбрать файл для Drive"),
            version: id && catalog.revision ? { id, revision: catalog.revision } : undefined });
        }}
        onChange={changeDrive} onSave={saveFile} onDelete={removeFile} onShare={file => {
          if (!catalog.revision || !file.name || !file.expected) return;
          switchView("share");
          setToShare({ id: file.id, name: file.name, size: file.original_bytes, expected: file.expected, revision: catalog.revision });
        }}>
      {catalog.folder_error && <p role="alert" className="filesError">{translateMessage(catalog.folder_error)}</p>}
      {!catalog.can_upload ? <p className="filesCaution">{t("Обновите агент для отправки файлов в Drive.")}</p> :
        keyPresent && !catalog.folder_error && (!catalog.revision ? <p className="filesCaution">{t("Обновите агент для работы с папками.")}</p> :
          !catalog.can_recycle && <p className="filesCaution">{t("Обновите агент для работы с корзиной и версиями.")}</p>)}
      {upload && <div className="filesRow">
        <div className="filesMeta">
          <strong>{upload.name || titleFor(upload.id)}</strong>
          {upload.stage === "encrypting" && <span>{t("Шифруем файл на устройстве…")}</span>}
          {upload.stage === "sending" && <>
            <span>{t("Отправлено {0} из {1}", formatBytes(upload.offset), formatBytes(upload.bytes))}</span>
            <progress aria-label={t("Отправка в Drive…")} max={upload.bytes} value={upload.offset}/>
          </>}
          {upload.stage === "pausing" && <span>{t("Ставим на паузу…")}</span>}
          {upload.stage === "paused" && <span>{t("Отправка приостановлена · {0}", formatBytes(upload.bytes))}</span>}
          {upload.stage === "cancelling" && <span>{t("Отменяем отправку…")}</span>}
        </div>
        <div className="filesActions">
          {upload.stage === "sending" && <button onClick={() => void invoke("drive_pause", { serverId, id: upload.id })
            .catch(error => setOperationError(String(error)))}><Pause size={16}/>{t("Пауза")}</button>}
          {upload.stage === "paused" && <>
            <button disabled={busy || !keyPresent} onClick={() => sendFile({ op: "resume", id: upload.id })}><Play size={16}/>{t("Продолжить")}</button>
            <button disabled={busy} onClick={() => sendFile({ op: "cancel", id: upload.id })}>{t("Отменить отправку")}</button>
          </>}
        </div>
      </div>}
    </DriveExplorer>}
  </>;
}
