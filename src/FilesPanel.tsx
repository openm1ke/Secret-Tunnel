import { useEffect, useLayoutEffect, useRef, useState } from "react";
import { invoke } from "@tauri-apps/api/core";
import { Download, FolderOpen, KeyRound, Link2, Pause, Play, RefreshCcw } from "lucide-react";
import DriveExplorer, { type Catalog, type DriveChange, type StoredFile } from "./DriveExplorer";
import SharePanel, { type ShareSource } from "./SharePanel";
import FileTraffic from "./FileTraffic";
import { ToolServer } from "./ServerTools";
import { useDriveQueue } from "./DriveUploadQueue";
import { formatFileBytes as formatBytes } from "./components";
import { serverChain, type ServerProfile } from "./appModel";
import DriveAccessHelp from "./DriveAccessHelp";
import { t, translateMessage } from "./i18n";

type Server = ServerProfile;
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
type FileKey = { fingerprint: string; server_only: boolean; ssh: boolean };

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

type FilesProps = {
  servers: Server[];
  defaultServer: string;
  onEditServer?: (id: string) => void;
  onImportProfile?: (id: string) => void;
  preferredServer?: string | null;
  active: boolean;
  operating: boolean;
  setOperating: (value: boolean) => void;
  notify: (message: string, error?: boolean) => void;
};

export default function FilesPanel({ servers, defaultServer, onEditServer, onImportProfile, preferredServer,
  active, operating, setOperating, notify }: FilesProps) {
  // A transfer can finish while another workspace is visible.
  const visible = useRef(active);
  useLayoutEffect(() => { visible.current = active; }, [active]);
  function reportInBackground(message: string, error?: boolean) {
    if (!visible.current) notify(message, error);
  }
  const [selected, setSelected] = useState(defaultServer);
  useEffect(() => { if (preferredServer) setSelected(preferredServer); }, [preferredServer]);
  const server = servers.find(item => item.id === selected) ?? servers.find(item => item.id === defaultServer) ?? servers[0];
  const routes = servers.map(item => ({
    id: item.id, name: (serverChain(item, servers) || [item.name]).join(" → "),
  }));
  return <article className="filesPanel" aria-label={t("Файлы")} hidden={!active}>
    {server ? <FileWorkspace key={server.id} serverId={server.id} setOperating={setOperating} reportInBackground={reportInBackground}
      picker={<ToolServer servers={routes} value={server.id} disabled={operating} id="files-server" onChange={setSelected}/>}
      accessHelp={<DriveAccessHelp server={server} servers={servers} onSelect={setSelected}
        onEdit={onEditServer} onImport={onImportProfile}/>}/> :
      <p className="panel">{t("Добавьте сервер в разделе «Серверы».")}</p>}
  </article>;
}

function FileWorkspace({ serverId, setOperating, reportInBackground, accessHelp, picker }: {
  reportInBackground: FilesProps["notify"];
  serverId: string; setOperating: (value: boolean) => void;
  accessHelp: React.ReactNode; picker: React.ReactNode;
}) {
  const [view, setView] = useState<View>("drive");
  const [toShare, setToShare] = useState<ShareSource | null>(null);
  const [revision, setRevision] = useState(0);
  const [jobs, setJobs] = useState<Snapshot | null>(null);
  const [catalog, setCatalog] = useState<Catalog | null>(null);
  const [upload, setUpload] = useState<UploadState | null>(null);
  const [sending, setSending] = useState(false);
  const [fileKey, setFileKey] = useState<FileKey | null>();
  const keyPresent = fileKey === undefined ? null : fileKey !== null;
  const locked = !!catalog?.folder_error || (!!catalog?.files.some(file => file.metadata_unreadable)
    && !catalog.files.some(file => file.expected));
  const [showKey, setShowKey] = useState(false);
  const [confirmSsh, setConfirmSsh] = useState(false);
  const [keyRevision, setKeyRevision] = useState(0);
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
    if (view === "drive") return;
    let current = true;
    invoke<FileKey | null>("files_key", { serverId, create: false }).then(value => {
      if (current) { setFileKey(value); setKeyError(""); }
    }).catch(error => {
      if (!current) return;
      setFileKey(undefined); setCatalog(null); setKeyError(String(error));
      setBackup(null); setPassword(""); setPasswordRepeat("");
    });
    return () => { current = false; };
  }, [view, serverId, keyRevision]);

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
    if (view !== "drive") return;
    let current = true;
    setRefreshing(true);
    setKeyError("");
    invoke<Catalog & {key_info: FileKey | null; pending_label?: [string, string] | null}>("drive_page", { serverId }).then(value => {
      if (!current) return;
      setFileKey(value.key_info);
      if (value.pending_label) {
        const [id, name] = value.pending_label;
        setLabels(previous => ({ ...previous, [id]: name }));
      }
      setCatalog(value);
      setLoadError("");
    }).catch(error => {
      if (!current) return;
      // Keep local Download labels across transient SSH failures. They are
      // scoped to this workspace and never displayed without a matching ID.
      setCatalog(null); setFileKey(undefined); setShowKey(false); setFullTrash(null);
      setBackup(null); setPassword(""); setPasswordRepeat(""); setConfirmSsh(false);
      setLoadError(String(error));
    }).finally(() => { if (current) setRefreshing(false); });
    return () => { current = false; };
  }, [view, revision, serverId]);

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
      reportInBackground(t("Операция с файлами прервана. Откройте «Файлы» и повторите попытку."), true);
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
    setConfirmSsh(false);
    setBackup(null);
    setPassword("");
    setPasswordRepeat("");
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
        serverId, restore, passphrase, title: restore ? t("Открыть резервную копию ключа") : t("Сохранить резервную копию ключа"),
      });
      if (!saved) return;
      if (restore) {
        setFileKey(undefined);
        setCatalog(null);
        setToShare(null);
        setShowKey(false);
        switchView("drive");
        setRevision(value => value + 1);
      }
      setBackup(null);
      setMessage(restore ? t("Ключ восстановлен. Обновляем Drive.") : t("Зашифрованная копия ключа сохранена."));
    });
  }

  const busy = operation !== null;
  const queue = useDriveQueue(serverId, keyPresent === true, busy, act, () => setRevision(value => value + 1), text => {
    setMessage(text);
    reportInBackground(t("Файлы отправлены в Drive."));
  });
  const needsSetup = loadError === "FILES_SETUP_REQUIRED";
  const showRecovery = locked && !keyError && !needsSetup;
  const keyExpanded = showKey || showRecovery || (keyPresent === false && !needsSetup) || !!keyError;
  const canBind = view === "drive" && catalog?.can_upload && catalog.revision && !locked && !fileKey?.ssh && !loadError && keyPresent !== null && !keyError;
  function bindSsh() {
    void act(t("Настраиваем доступ по SSH…"), async () => {
      const info = await invoke<FileKey>("drive_bind_ssh", { serverId, expected: fileKey?.fingerprint ?? null });
      setConfirmSsh(false);
      setShowKey(true);
      setFileKey(info);
      setCatalog(null);
      setRevision(value => value + 1);
      setMessage(t("Доступ настроен. На другом ПК подключитесь к тому же серверу с тем же приватным SSH-ключом."));
    });
  }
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
    <header className="filesToolbar">
      <div className="filesViews" role="group" aria-label={t("Раздел файлов")}>
        <button aria-pressed={view === "drive"} disabled={busy} onClick={() => switchView("drive")}><FolderOpen size={16}/>Drive</button>
        <button aria-pressed={view === "download"} disabled={busy} onClick={() => switchView("download")}><Download size={16}/>Download</button>
        <button aria-pressed={view === "share"} disabled={busy} onClick={() => switchView("share")}><Link2 size={16}/>Share</button>
      </div>
      {picker}
      <div className="filesActions">
        <button title={t("Ключ файлов")} aria-label={t("Ключ файлов")} disabled={busy || keyPresent !== true || showRecovery} aria-expanded={keyExpanded}
          onClick={() => { setShowKey(!showKey); setConfirmSsh(false); setBackup(null); setPassword(""); setPasswordRepeat(""); }}>
          <KeyRound size={16}/><span>{t("Ключ файлов")}</span>
        </button>
        {view !== "share" && <button className="iconButton" title={t("Обновить список")} aria-label={t("Обновить список")} disabled={busy || (view === "drive" && refreshing)} onClick={() => {
          setOperationError(""); setMessage(""); setConfirmSsh(false); setKeyRevision(value => value + 1); setRevision(value => value + 1);
        }}><RefreshCcw size={16}/></button>}
      </div>
    </header>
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

    {keyExpanded && <section className="panel filesKey">
      {showRecovery && <div role="alert">
        <strong>{t("Не удалось расшифровать Drive")}</strong>
        {!fileKey?.server_only && <p className="panelIntro">{t("На компьютере, где открываются файлы, выберите «Файлы → Ключ файлов → Доступ с других устройств». Затем здесь нажмите «Обновить список». В версии 0.3.52 перенесите резервную копию ключа .age.")}</p>}
        {fileKey?.server_only && <p>{t("Для сервера уже подключён отдельный ключ. Сверьте его код на обоих устройствах и проверьте целостность каталога.")}</p>}
      </div>}
      {keyError ? <p role="alert">{translateMessage(keyError)}</p> : keyPresent === null ? <p>{t("Проверяем ключ…")}</p> :
        fileKey ? <p className="panelIntro">{fileKey.ssh ? t("Доступ по SSH включён") : fileKey.server_only ? t("Ключ этого сервера") : t("Ключ устройства")} · <code>{fileKey.fingerprint}</code></p> :
          !showRecovery && <p className="panelIntro">{t("Если у вас уже есть файлы на сервере, восстановите ключ с первого компьютера. Новый ключ их не откроет.")}</p>}
      <div className="filesActions">
        {canBind && !confirmSsh && <button className="primary" disabled={busy || refreshing || !!upload} onClick={() => {
          setConfirmSsh(true); setBackup(null); setPassword(""); setPasswordRepeat("");
        }}>{t("Доступ с других устройств")}</button>}
        {!confirmSsh && keyPresent === false && !locked && <button disabled={busy || refreshing || (view === "drive" && !catalog)} onClick={() => void act(t("Создаём ключ…"), async () => {
          setFileKey(await invoke<FileKey>("files_key", { serverId, create: true }));
          setBackup(null);
        })}>{t("Создать ключ файлов")}</button>}
        {!confirmSsh && fileKey && <button disabled={busy} onClick={() => { setPassword(""); setPasswordRepeat(""); setBackup("export"); }}>
          {t("Резервная копия ключа")}
        </button>}
        {!confirmSsh && keyPresent !== null && !fileKey?.server_only && <button className={showRecovery ? "primary" : undefined}
          disabled={busy || !!upload} onClick={() => { setPassword(""); setPasswordRepeat(""); setBackup("restore"); }}>
          {fileKey ? t("Подключить ключ с другого ПК") : t("Восстановить ключ")}
        </button>}
      </div>
      {canBind && confirmSsh && <div>
        <p className="panelIntro">{t("Сохраним на сервере зашифрованную копию ключа Drive. Любой, у кого есть доступ к этому аккаунту и тот же приватный SSH-ключ, сможет открыть файлы. Сохраните резервную копию перед сменой ключа SSH.")}</p>
        {fileKey && !fileKey.server_only && !!catalog?.reserved_bytes && <p className="filesCaution">{t("Если ключ устройства использовался и на других серверах, он подходит и для их файлов.")}</p>}
        <div className="filesActions">
          <button className="primary" disabled={busy || refreshing || !!upload} onClick={bindSsh}>{t("Включить доступ по SSH")}</button>
          <button disabled={busy} onClick={() => setConfirmSsh(false)}>{t("Отмена")}</button>
        </div>
      </div>}
      {backup === "restore" && <p className="panelIntro">{t("Проверим копию по каталогу выбранного сервера. Сохранённый ключ устройства не заменяется.")}</p>}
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
    {loadError.includes("Ключ SSH не открывает этот Drive") && accessHelp}
    {operationError && <div className="filesError" role="alert">{translateMessage(operationError)}
      {fullTrash && fullTrash.catalog === catalog && view === "drive" && <div className="filesActions">
        <button className="danger" disabled={busy || refreshing} onClick={() => removeFile(fullTrash.file, true)}>
          {t("Удалить без корзины…")}</button>
        <span>{fullTrash.file.name || titleFor(fullTrash.file.id)}</span>
      </div>}
    </div>}
    {view === "drive" && queue.readError && <div className="filesError" role="alert">
      <p>{queue.readError}</p>
      <button disabled={busy} onClick={() => void queue.reload()}>{t("Проверить очередь")}</button>
    </div>}
    {(operation || message) && !queue.sending && !(sending && upload) && <p className="filesFeedback" role="status">{operation || message}</p>}

    {view === "drive" && queue.panel}
    {view === "drive" && upload && <section className="driveQueue filesRow" aria-label={t("Отправка в Drive…")} data-state={upload.stage === "paused" ? "waiting" : "active"}>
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
            <button className="primary" disabled={busy || !keyPresent} onClick={() => sendFile({ op: "resume", id: upload.id })}><Play size={16}/>{t("Продолжить")}</button>
            <button disabled={busy} onClick={() => sendFile({ op: "cancel", id: upload.id })}>{t("Отменить отправку")}</button>
          </>}
        </div>
    </section>}

    {view === "share" ? <SharePanel key={serverId} serverId={serverId} source={toShare} hasKey={keyPresent === true} busy={busy}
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
        <button className="primary" disabled={busy || !keyPresent || locked || !jobs || insufficientRoom || !!loadError}><Download size={16}/>{t("Добавить загрузку")}</button>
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
      <DriveExplorer catalog={catalog} busy={busy || refreshing || !!loadError} canRead={!!keyPresent && !locked} uploading={!!upload || queue.pending || queue.sending}
        onCapacity={capacity => void act(t("Меняем лимит Drive…"), async () => {
          try {
            await invoke("files_capacity", { serverId, adaptive: !capacity.adaptive,
              bytes: capacity.fixed_bytes, objects: capacity.max_objects });
          } finally {
            setRevision(value => value + 1);
          }
        })}
        onBatch={(op, folder, paths) => queue.enqueue(op, folder, paths)}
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
      {catalog.folder_error && !showRecovery && <p role="alert" className="filesError">{translateMessage(catalog.folder_error)}</p>}
      {!catalog.can_upload ? <p className="filesCaution">{t("Обновите агент для отправки файлов в Drive.")}</p> :
        keyPresent && !catalog.folder_error && (!catalog.revision ? <p className="filesCaution">{t("Обновите агент для работы с папками.")}</p> :
          !catalog.can_recycle && <p className="filesCaution">{t("Обновите агент для работы с корзиной и версиями.")}</p>)}
    </DriveExplorer>}
  </>;
}
