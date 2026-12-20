import { getCurrentWebview } from "@tauri-apps/api/webview";
import { useEffect, useLayoutEffect, useRef, useState } from "react";
import {
  ArrowDown, ArrowUp, ChevronRight, Database, Download, Ellipsis, File, FileArchive,
  FileAudio, FileCode, FileImage, FileLock2, FileSpreadsheet, FileText, FileVideo,
  Folder, FolderInput, FolderPlus, HardDrive, History, Link2, Pencil, Presentation, RotateCcw, Search, Trash2, Upload, X,
} from "lucide-react";
import { formatFileBytes as formatBytes } from "./components";
import { formatLocale, t } from "./i18n";

type Id = string | null;
type Spec = { bytes: number; sha256: number[] };
type Directory = { parent: Id; name: string; created_at: number };
export type StoredFile = {
  id: string;
  bytes: number;
  original_bytes: number | null;
  uploaded_at: number | null;
  folder: Id;
  signature: string | null;
  name: string | null;
  expected: Spec | null;
  metadata_unreadable: boolean;
};
export type Catalog = {
  files: StoredFile[];
  folders: Record<string, Directory>;
  trash: Record<string, number>;
  versions: Record<string, string[]>;
  can_recycle: boolean;
  revision: Spec | null;
  folder_error: string | null;
  reserved_bytes: number;
  limit_bytes: number;
  capacity?: {
    adaptive: boolean;
    fixed_bytes: number;
    free_bytes: number;
    reserve_bytes: number;
    pending_bytes: number;
    available_bytes: number;
    objects: number;
    max_objects: number;
    low_inodes: boolean;
  } | null;
  can_upload: boolean;
};
export type DriveChange =
  | { op: "create"; parent: Id; name: string }
  | { op: "rename_folder" | "rename_file"; id: string; name: string }
  | { op: "remove_folder"; id: string }
  | { op: "move_folder"; id: string; parent: Id }
  | { op: "trash" | "restore"; ids: string[] }
  | { op: "restore_version" | "trash_version"; id: string; version: string }
  | { op: "move_files"; ids: string[]; parent: Id };

type Item = { id: string; parent: Id; name: string; date: number | null; file?: StoredFile };
type Sort = "name" | "type" | "size" | "date";
type Prompt =
  | { kind: "create" }
  | { kind: "rename" | "remove"; item: Item }
  | { kind: "move"; items: Item[] };
type Props = {
  catalog: Catalog;
  busy: boolean;
  canRead: boolean;
  uploading: boolean;
  label: (id: string) => string;
  onUpload: (folder: Id, id?: string) => void;
  onBatch?: (op:"files"|"folder"|"paths", folder:Id, paths?:string[])=>void;
  onCapacity: (capacity: NonNullable<Catalog["capacity"]>) => void;
  onSave: (file: StoredFile) => void;
  onShare: (file: StoredFile) => void;
  onDelete: (file: StoredFile) => void;
  onChange: (change: DriveChange) => void;
  children: React.ReactNode;
};

function fileType(item: Item) {
  const file = item.file;
  if (!file) return { icon: Folder, color: "folder", label: t("Папка") };
  if (file.metadata_unreadable) return { icon: FileLock2, color: "muted", label: t("Нет ключа") };
  const extension = /\.([a-z0-9]{1,12})$/i.exec(item.name)?.[1].toLowerCase() || "";
  // Many document formats use ZIP as their container.
  const container = file.signature === "zip" && /^(docx|xlsx|pptx|odt|ods|odp|epub|apk|jar)$/.test(extension);
  const format = container ? extension : file.signature || extension;
  if (format === "pdf") return { icon: FileText, color: "red", label: "PDF" };
  if (/^(jpg|jpeg|png|gif|webp|svg|bmp|heic|avif|tiff?|ico|raw|psd)$/.test(format)) return { icon: FileImage, color: "purple", label: t("Изображение") };
  if (/^(mp4|mov|avi|mkv|webm|m4v|mpeg|mpg|wmv)$/.test(format)) return { icon: FileVideo, color: "pink", label: t("Видео") };
  if (/^(mp3|wav|ogg|flac|m4a|aac|opus|aiff)$/.test(format)) return { icon: FileAudio, color: "pink", label: t("Аудио") };
  if (/^(zip|gz|bz2|7z|rar|tar|xz|zst|tgz)$/.test(format)) return { icon: FileArchive, color: "amber", label: t("Архив") };
  if (/^(xls|xlsx|csv|tsv|ods|numbers)$/.test(format)) return { icon: FileSpreadsheet, color: "green", label: t("Таблица") };
  if (/^(ppt|pptx|odp|key)$/.test(format)) return { icon: Presentation, color: "red", label: t("Презентация") };
  if (/^(doc|docx|odt|rtf|txt|md|epub|pages)$/.test(format)) return { icon: FileText, color: "blue", label: t("Документ") };
  if (/^(js|jsx|ts|tsx|css|html|json|xml|rs|go|java|swift|kt|py|sh|cs|cpp|h|yml|yaml|toml)$/.test(format)) return { icon: FileCode, color: "teal", label: t("Код") };
  if (/^(db|sqlite|sqlite3|sql)$/.test(format)) return { icon: Database, color: "blue", label: t("База данных") };
  return { icon: File, color: "muted", label: format.toUpperCase() || t("Файл") };
}

function pathTo(folders: Catalog["folders"], id: Id) {
  const path: { id: Id; name: string }[] = [];
  while (id && folders[id] && path.length < 32) {
    path.unshift({ id, name: folders[id].name });
    id = folders[id].parent;
  }
  path.unshift({ id: null, name: t("Мои файлы") });
  return path;
}

function moveChange(items: Item[], parent: Id): DriveChange {
  if (!items[0].file) return { op: "move_folder", id: items[0].id, parent };
  return { op: "move_files", ids: items.map(item => item.id), parent };
}

function EditDialog({ prompt, current, folders, close, apply }: {
  prompt: Prompt; current: Id; folders: Catalog["folders"]; close: () => void; apply: (change: DriveChange) => void;
}) {
  const dialog = useRef<HTMLDialogElement>(null);
  const [name, setName] = useState(prompt.kind === "rename" ? prompt.item.name : "");
  const [destination, setDestination] = useState<string>("");
  const [error, setError] = useState("");
  useEffect(() => {
    const element = dialog.current!;
    element.showModal();
    element.querySelector("input")?.select();
    return () => element.close();
  }, []);
  const title = prompt.kind === "create" ? t("Новая папка") : prompt.kind === "rename" ? t("Переименовать")
    : prompt.kind === "remove" ? t("Удалить пустую папку?") : t("Переместить");
  const targets = prompt.kind === "move" ? [null, ...Object.keys(folders)].map(id => {
    const path = pathTo(folders, id);
    const source = prompt.items[0];
    const invalid = prompt.items.every(item => item.parent === id) || (!source.file && path.some(node => node.id === source.id));
    return { id, label: path.map(node => node.name).join(" / "), invalid };
  }).sort((a, b) => a.label.localeCompare(b.label, formatLocale())) : [];

  function submit(event: React.FormEvent) {
    event.preventDefault();
    const clean = name.trim();
    if (prompt.kind === "create" || prompt.kind === "rename") {
      if (!clean || clean.endsWith(".") || /[\x00-\x1f\x7f/\\:<>"|?*]/.test(clean)) {
        return setError(t("Введите имя до 120 символов без служебных знаков."));
      }
      const folder = prompt.kind === "rename" ? prompt.item : null;
      const parent = folder ? folder.parent : current;
      if (!folder?.file && Object.entries(folders).some(([id, other]) => id !== folder?.id &&
          other.parent === parent && other.name.toLowerCase() === clean.toLowerCase())) {
        return setError(t("Папка с таким именем уже существует."));
      }
    }
    if (prompt.kind === "create") apply({ op: "create", name: clean, parent: current });
    if (prompt.kind === "rename") apply({ op: prompt.item.file ? "rename_file" : "rename_folder", id: prompt.item.id, name: clean });
    if (prompt.kind === "remove") apply({ op: "remove_folder", id: prompt.item.id });
    if (prompt.kind === "move") apply(moveChange(prompt.items, destination === "root" ? null : destination));
    close();
  }

  return <dialog className="driveDialog" aria-labelledby="drive-dialog-title" ref={dialog} onCancel={close}>
    <form onSubmit={submit}>
      <h2 id="drive-dialog-title">{title}</h2>
      {prompt.kind === "remove" ? <p>{prompt.item.name}</p> : prompt.kind === "move" ? <>
        <p>{prompt.items.length === 1 ? prompt.items[0].name : t("Выбрано файлов · {0}", prompt.items.length)}</p>
        <label>{t("Куда переместить")}
          <select value={destination} required onChange={event => setDestination(event.target.value)}>
            <option value="" disabled>{t("Выберите папку")}</option>
            {targets.map(target => <option key={target.id ?? "root"} disabled={target.invalid} value={target.id ?? "root"}>{target.label}</option>)}
          </select>
        </label>
      </> : <label>{t("Имя")}
        <input autoComplete="off" maxLength={120} required value={name} onChange={event => { setName(event.target.value); setError(""); }}/>
      </label>}
      {error && <p role="alert" className="filesError">{error}</p>}
      <div className="filesActions">
        <button type="button" onClick={close}>{t("Отмена")}</button>
        <button className={prompt.kind === "remove" ? "danger" : "primary"} disabled={prompt.kind === "move" && !destination}>
          {prompt.kind === "create" ? t("Создать") : prompt.kind === "remove" ? t("Удалить") : prompt.kind === "rename" ? t("Сохранить") : t("Переместить")}
        </button>
      </div>
    </form>
  </dialog>;
}

function VersionDialog({ file, versions, close, save, change, editable, deleted }: {
  file: StoredFile; versions: StoredFile[]; close: () => void; save: Props["onSave"];
  change: Props["onChange"]; editable: boolean; deleted: boolean;
}) {
  const ref = useRef<HTMLDialogElement>(null);
  useEffect(() => {
    const dialog = ref.current!;
    dialog.showModal();
    return () => dialog.close();
  }, []);
  function choose(op: "restore_version" | "trash_version", version: string) {
    close();
    change({ op, id: file.id, version });
  }
  return <dialog ref={ref} className="driveDialog driveVersions" aria-labelledby="versions-title" onCancel={close}>
    <header className="driveBar"><h2 id="versions-title">{t("История версий")}</h2>
      <button className="driveIcon" onClick={close} aria-label={t("Закрыть")}><X size={18}/></button>
    </header>
    <p>{file.name}</p>
    <ul className="filesList">
      {[file, ...versions].map((version, index) => {
        const uploaded = version.uploaded_at && version.uploaded_at < 8640000000000
          ? new Date(version.uploaded_at * 1000).toLocaleString(formatLocale()) : "—";
        const enabled = editable && !version.metadata_unreadable;
        return <li className="filesRow" key={version.id}>
          <div className="filesMeta">
            <strong>{index ? t("Предыдущая версия · {0}", index) : t("Текущая версия")}</strong>
            <span>{uploaded} · {formatBytes(version.original_bytes ?? version.bytes)}</span>
          </div>
          <div className="filesActions">
            <button disabled={!enabled} title={t("Сохранить")} aria-label={t("Сохранить")}
              onClick={() => { close(); save(version); }}><Download size={16}/></button>
            {index > 0 && !deleted && <>
              <button disabled={!enabled} onClick={() => choose("restore_version", version.id)}>
                <RotateCcw size={15}/>{t("Восстановить")}</button>
              <button disabled={!enabled} title={t("В корзину")} aria-label={t("В корзину")}
                onClick={() => choose("trash_version", version.id)}><Trash2 size={15}/></button>
            </>}
          </div>
        </li>;
      })}
    </ul>
    <small>{deleted ? t("Чтобы изменить текущую версию, сначала восстановите файл из корзины.") :
      t("После восстановления текущая версия останется в истории. Версии занимают место в Drive.")}</small>
  </dialog>;
}

export default function DriveExplorer({ catalog, busy, canRead, uploading, label, onUpload, onBatch, onCapacity, onSave, onDelete, onShare, onChange, children }: Props) {
  const [dragging,setDragging]=useState(false);
  const dropAction=useRef<(paths:string[])=>void>(()=>{});
  useEffect(()=>{
    let current=true;let stop:(()=>void)|undefined;
    try{void getCurrentWebview().onDragDropEvent(event=>{
      if(!current)return;
      if(event.payload.type==="enter"||event.payload.type==="over")setDragging(true);
      else{setDragging(false);if(event.payload.type==="drop")dropAction.current(event.payload.paths);}
    }).then(fn=>{if(current)stop=fn;else fn()}).catch(()=>{});}catch{}
    return()=>{current=false;stop?.()};
  },[]);
  const capacity = catalog.capacity;
  const full = capacity?.available_bytes === 0;
  const { folders } = catalog;
  const [folder, setFolder] = useState<Id>(null);
  const [trashOpen, setTrashOpen] = useState(false);
  const [historyId, setHistoryId] = useState<Id>(null);
  const current = folder && folders[folder] ? folder : null;
  const [query, setQuery] = useState("");
  const [sort, setSort] = useState<{ by: Sort; desc: boolean }>({ by: "name", desc: false });
  const [marked, setMarked] = useState<string[]>([]);
  const [limit, setLimit] = useState(50);
  const [prompt, setPrompt] = useState<Prompt | null>(null);
  const [menu, setMenu] = useState<{ item: Item; button: HTMLButtonElement } | null>(null);
  const menuRef = useRef<HTMLDivElement>(null);
  const editable = !!catalog.revision && canRead && !busy;
  const canRecycle = editable && catalog.can_recycle;
  dropAction.current=paths=>{
    if(onBatch && editable && !uploading && !trashOpen && !full && catalog.can_upload)onBatch("paths",current,paths);
  };
  const search = query.trim().toLowerCase();
  const byId = new Map(catalog.files.map(file => [file.id, file]));
  const history = historyId ? byId.get(historyId) : null;
  const archived = new Set(Object.values(catalog.versions).flat());
  const trashCount = Object.keys(catalog.trash).length;
  const items: Item[] = [
    ...Object.entries(folders).map(([id, value]) => ({ id, parent: value.parent, name: value.name, date: value.created_at })),
    ...catalog.files.filter(file => !archived.has(file.id)).map(file => ({
      id: file.id, parent: file.folder ?? null, name: file.name || label(file.id),
      date: catalog.trash[file.id] ?? file.uploaded_at, file,
    })),
  ];
  const collator = new Intl.Collator(formatLocale(), { numeric: true, sensitivity: "base" });
  const size = (item: Item) => item.file?.original_bytes ?? item.file?.bytes ?? 0;
  const listed = items.filter(item => (catalog.trash[item.id] != null) === trashOpen &&
    (search ? item.name.toLowerCase().includes(search) : trashOpen || item.parent === current));
  listed.sort((a, b) => {
    if (!!a.file !== !!b.file) return a.file ? 1 : -1;
    const result = sort.by === "size" ? size(a) - size(b) : sort.by === "date" ? (a.date ?? 0) - (b.date ?? 0)
      : sort.by === "type" ? collator.compare(fileType(a).label, fileType(b).label) : collator.compare(a.name, b.name);
    return (result || collator.compare(a.name, b.name)) * (sort.desc ? -1 : 1);
  });
  const visible = listed.slice(0, limit);
  const selectable = listed.filter(item => item.file && !item.file.metadata_unreadable);
  const markedIds = new Set(marked);
  const selected = selectable.filter(item => markedIds.has(item.id));
  const date = new Intl.DateTimeFormat(formatLocale(), { day: "2-digit", month: "2-digit", year: "numeric" });
  const time = new Intl.DateTimeFormat(formatLocale(), { hour: "2-digit", minute: "2-digit", hour12: false });
  const path = pathTo(folders, current);
  const canMove = !!current || Object.keys(folders).length > 0;
  const childCounts = new Map<Id, number>();
  for (const item of items) {
    if (catalog.trash[item.id] == null) childCounts.set(item.parent, (childCounts.get(item.parent) || 0) + 1);
  }

  useEffect(() => { setMarked([]); setMenu(null); setHistoryId(null); }, [catalog]);
  useLayoutEffect(() => {
    if (!menu) return;
    const popup = menuRef.current!;
    const button = menu.button;
    function position() {
      const anchor = button.getBoundingClientRect();
      const pane = button.closest(".workspaceContent")?.getBoundingClientRect();
      const bottom = pane?.bottom ?? window.innerHeight;
      if (!button.isConnected || anchor.top > bottom || anchor.bottom < (pane?.top ?? 0)) {
        setMenu(null);
        return;
      }
      popup.style.left = Math.max(8, anchor.right - popup.offsetWidth) + "px";
      const top = anchor.bottom + popup.offsetHeight < bottom ? anchor.bottom : anchor.top - popup.offsetHeight;
      popup.style.top = Math.max(4, top) + "px";
    }
    position();
    popup.querySelector<HTMLButtonElement>("button:not(:disabled)")?.focus({ preventScroll: true });
    function dismiss(event: Event) {
      if (!popup.contains(event.target as Node) && !button.contains(event.target as Node)) setMenu(null);
    }
    function escape(event: KeyboardEvent) {
      if (event.key === "Escape") { setMenu(null); menu?.button.focus(); }
    }
    document.addEventListener("pointerdown", dismiss);
    document.addEventListener("focusin", dismiss);
    document.addEventListener("scroll", position, true);
    window.addEventListener("resize", position);
    document.addEventListener("keydown", escape);
    return () => {
      document.removeEventListener("pointerdown", dismiss);
      document.removeEventListener("focusin", dismiss);
      document.removeEventListener("scroll", position, true);
      window.removeEventListener("resize", position);
      document.removeEventListener("keydown", escape);
    };
  }, [menu]);

  function navigate(id: Id, trash = false) {
    setTrashOpen(trash);
    setFolder(id);
    setMarked([]);
    setQuery("");
    setLimit(50);
  }
  function heading(by: Sort, name: string) {
    const active = sort.by === by;
    const Icon = sort.desc ? ArrowDown : ArrowUp;
    return <th scope="col" className={"driveCol-" + by} aria-sort={active ? sort.desc ? "descending" : "ascending" : undefined}>
      <button onClick={() => setSort({ by, desc: active ? !sort.desc : by === "date" })}>{name}{active && <Icon size={13}/>}</button>
    </th>;
  }
  function edit(next: Prompt) {
    setMenu(null);
    setPrompt(next);
  }
  function transfer(items: Item[]) { edit({ kind: "move", items }); }
  function recycle(ids: string[]) {
    setMenu(null);
    onChange({ op: trashOpen ? "restore" : "trash", ids });
  }

  return <section className={"panel driveExplorer"+(dragging?" driveDropActive":"")} aria-label="Drive">
    <header className="driveBar">
      <nav aria-label={t("Путь к папке")}>
        {trashOpen ? <>
          <button onClick={() => navigate(null)}><HardDrive size={19}/>{t("Мои файлы")}</button>
          <ChevronRight size={14}/><button aria-current="page" onClick={() => navigate(null, true)}>{t("Корзина")}</button>
        </> : path.map((node, index) => <span key={node.id ?? "root"}>
          {index > 0 && <ChevronRight size={14}/>}
          <button title={node.name} aria-current={index === path.length - 1 ? "page" : undefined} onClick={() => navigate(node.id)}>
            {!node.id && <HardDrive size={19}/>}<span>{node.name}</span>
          </button>
        </span>)}
      </nav>
      <div className="driveUsage">
        <span>{t("Занято {0} из {1}", formatBytes(catalog.reserved_bytes), formatBytes(catalog.limit_bytes))}</span>
        <progress aria-label={t("Занято места")} max={Math.max(1, catalog.limit_bytes)} value={catalog.reserved_bytes}/>
      </div>
      {!trashOpen && catalog.can_recycle && <button className="ghost" onClick={() => navigate(null, true)}>
        <Trash2 size={16}/>{t("Корзина")}{trashCount > 0 && <span className="driveCount">{trashCount}</span>}</button>}
    </header>
    {children}
    {trashOpen && trashCount > 0 && <p className="panelIntro">{t("Файлы и их версии занимают место до удаления навсегда. Если исходная папка удалена, файл вернётся в «Мои файлы».")}</p>}
    <div className="driveBar driveTools">
      <div className="driveSearch">
        <Search size={16}/>
        <input type="search" value={query} aria-label={t("Поиск по имени")} placeholder={t("Поиск по имени")}
          onChange={event => { setQuery(event.target.value); setMarked([]); setLimit(50); }}/>
      </div>
      {selected.length ? <div className="filesActions selectionActions">
        <span>{t("Выбрано файлов · {0}", selected.length)}</span>
        {!trashOpen && <button disabled={!editable || !canMove} onClick={() => transfer(selected)}><FolderInput size={16}/>{t("Переместить")}</button>}
        {catalog.can_recycle && <button disabled={!canRecycle} onClick={() => recycle(selected.map(item => item.id))}>
          {trashOpen ? <RotateCcw size={16}/> : <Trash2 size={16}/>}{trashOpen ? t("Восстановить") : t("В корзину")}</button>}
        <button className="driveIcon" title={t("Снять выделение")} aria-label={t("Снять выделение")} onClick={() => setMarked([])}><X size={16}/></button>
      </div> : !trashOpen && <div className="filesActions">
        <button disabled={!editable} onClick={() => edit({ kind: "create" })}>
          <FolderPlus size={16}/>{t("Новая папка")}</button>
        {onBatch && !uploading && <button disabled={!editable || full || !catalog.can_upload}
          title={t("Перетащите сюда файлы или папку. Структура папок сохранится.")}
          onClick={() => onBatch("folder", current)}><FolderInput size={16}/>{t("Загрузить папку")}</button>}
        {!uploading && <button className="primary" disabled={busy || !canRead || full || !catalog.can_upload || !!catalog.folder_error}
          onClick={() => onBatch ? onBatch("files", current) : onUpload(current)}>
          <Upload size={16}/>{onBatch ? t("Отправить файлы") : t("Отправить файл")}</button>}
      </div>}
    </div>
    {capacity && <details className="driveCapacity">
      <summary>
        {capacity.adaptive ? t("Автоматический лимит") : t("Фиксированный лимит")}
        <strong>{t("Доступно для загрузки · {0}", formatBytes(capacity.available_bytes))}</strong>
      </summary>
      <div>
        <div className="driveSpaceFacts">
          <span>{t("Свободно на диске")}<b>{formatBytes(capacity.free_bytes)}</b></span>
          <span>{t("Резерв для системы")}<b>{formatBytes(capacity.reserve_bytes)}</b></span>
          <span>{t("Осталось записать")}<b>{formatBytes(capacity.pending_bytes)}</b></span>
          <span>{t("Объекты Drive")}<b>{capacity.objects} / {capacity.max_objects}</b></span>
        </div>
        <p>{t("Для системы остаётся 10% диска, минимум 2 ГиБ и максимум 16 ГиБ. Ещё 16 МиБ остаются для служебных записей. Версии и корзина занимают место.")}</p>
        {capacity.adaptive && catalog.reserved_bytes > capacity.fixed_bytes && <p className="filesCaution">
          {t("Файлы сохранятся. После возврата к фиксированному лимиту новые загрузки потребуют освободить место.")}</p>}
        <button disabled={busy} onClick={() => onCapacity(capacity)}>
          {capacity.adaptive ? t("Вернуть лимит {0}", formatBytes(capacity.fixed_bytes)) : t("Включить автоматический лимит")}
        </button>
      </div>
    </details>}
    {capacity && full && <p className="filesCaution" role="status">
      {capacity.low_inodes ? t("На диске заканчиваются свободные записи для файлов. Освободите место на сервере.")
        : capacity.objects >= capacity.max_objects ? t("Достигнут лимит объектов. Удалите ненужные версии и очистите корзину.")
        : !capacity.adaptive && catalog.reserved_bytes >= capacity.fixed_bytes ? t("Квота Drive заполнена. Освободите место или включите автоматический лимит.")
        : t("Место для новых файлов закончилось. Резерв системы защищён. Освободите место и обновите список.")}
    </p>}
    {dragging && !trashOpen && !uploading && editable && !full && catalog.can_upload &&
      <p className="driveDropHint">{t("Перетащите сюда файлы или папку. Структура папок сохранится.")}</p>}
    {listed.length ? <table className="driveTable">
      <thead><tr>
        <th className="driveCheck"><input type="checkbox" aria-label={t("Выбрать все файлы")}
          ref={node => { if (node) node.indeterminate = selected.length > 0 && selected.length < selectable.length; }}
          disabled={!editable || !selectable.length} checked={!!selectable.length && selectable.length === selected.length}
          onChange={event => setMarked(event.target.checked ? selectable.map(item => item.id) : [])}/></th>
        {heading("name", t("Имя"))}{heading("type", t("Тип"))}{heading("size", t("Размер"))}{heading("date", trashOpen ? t("Удалён") : t("Загружен"))}
        <th className="driveCommands" aria-label={t("Действия")}/>
      </tr></thead>
      <tbody>{visible.map(item => {
        const { file, id, name } = item;
        const { icon: Glyph, color, label: type } = fileType(item);
        const checked = markedIds.has(id);
        const dateValue = item.date && item.date < 8640000000000 ? new Date(item.date * 1000) : null;
        const unreadable = file?.metadata_unreadable;
        return <tr key={id} className={checked ? "isMarked" : ""}>
          <td className="driveCheck">{file && <input type="checkbox" checked={checked} disabled={!editable || unreadable}
            aria-label={t("Выбрать {0}", name)} onChange={() => setMarked(checked ? marked.filter(value => value !== id) : [...marked, id])}/>}</td>
          <td><div className="driveItem">
            <Glyph className={"driveGlyph " + color} size={23} strokeWidth={1.75} aria-hidden="true"/>
            <div>
              {file ? <span className="driveName" title={name}>{name}</span> :
                <button className="driveName" title={name} onClick={() => navigate(id)}>{name}</button>}
              {unreadable && <small className="filesCaution">{t("Не удалось расшифровать имя файла. Проверьте ключ.")}</small>}
              {trashOpen ? <small className="drivePath">{pathTo(folders, item.parent).map(node => node.name).join(" / ")}</small> :
                search && <button className="drivePath" onClick={() => navigate(item.parent)}>
                {pathTo(folders, item.parent).map(node => node.name).join(" / ")}
              </button>}
            </div>
            {!!catalog.versions[id]?.length && <button className="driveVersionCount" title={t("История версий")}
              aria-label={t("Версии файла {0}", name)} disabled={busy || !canRead} onClick={() => setHistoryId(id)}>
              <History size={13}/>{catalog.versions[id].length + 1}</button>}
          </div></td>
          <td className="driveCol-type">{type}</td>
          <td className="driveCol-size">{file ? <span title={t("Зашифрованный файл · {0}", formatBytes(file.bytes))}>
            {formatBytes(size(item))}{file.original_bytes == null ? "*" : ""}
          </span> : "—"}</td>
          <td className="driveCol-date">{dateValue ? <time dateTime={dateValue.toISOString()}
            title={dateValue.toLocaleString(formatLocale())}>{date.format(dateValue)} <span>{time.format(dateValue)}</span></time> : "—"}</td>
          <td><div className="driveActions">
            {trashOpen ? <button className="driveIcon" title={t("Восстановить")} aria-label={t("Восстановить")}
              disabled={!canRecycle || unreadable} onClick={() => recycle([id])}><RotateCcw size={16}/></button> :
            file && <button className="driveIcon" title={t("Сохранить")} aria-label={t("Сохранить")} disabled={busy || !canRead || unreadable}
              onClick={() => onSave(file)}><Download size={16}/></button>}
            <button className="driveIcon" disabled={busy} title={t("Действия")} aria-label={t("Действия с {0}", name)}
              aria-expanded={menu?.item.id === id} onClick={event => setMenu(menu?.item.id === id ? null : { item, button: event.currentTarget })}><Ellipsis size={18}/></button>
          </div></td>
        </tr>;
      })}</tbody>
    </table> : !catalog.folder_error && <p className="driveEmpty">{search ? t("По этому запросу ничего не найдено.") :
      trashOpen ? t("Корзина пуста.") : onBatch && !uploading && editable && !full && catalog.can_upload
        ? t("Перетащите сюда файлы или папку. Структура папок сохранится.") : t("В этой папке пока нет файлов.")}</p>}
    {visible.some(item => item.file && item.file.original_bytes == null) && <small>{t("* Указан размер зашифрованного файла.")}</small>}
    {listed.length > limit && <button onClick={() => setLimit(limit + 50)}>{t("Показать ещё")}</button>}
    {menu && <div className="contextMenu driveMenu" ref={menuRef}>
      <strong>{menu.item.name}</strong>
      {trashOpen ? <>
        <button disabled={!canRecycle || menu.item.file?.metadata_unreadable} onClick={() => recycle([menu.item.id])}>
          <RotateCcw size={15}/>{t("Восстановить")}</button>
        <button className="danger" disabled={!canRecycle || menu.item.file?.metadata_unreadable} onClick={() => {
          setMenu(null); if (menu.item.file) onDelete(menu.item.file);
        }}><Trash2 size={15}/>{t("Удалить навсегда")}</button>
      </> : <>
      {menu.item.file && <button disabled={!editable || !menu.item.file.name || !menu.item.file.expected}
        onClick={() => { setMenu(null); if (menu.item.file) onShare(menu.item.file); }}>
        <Link2 size={15}/>{t("Поделиться по ссылке")}</button>}
      {menu.item.file && catalog.can_recycle && <>
        <button disabled={!canRecycle || uploading || full || menu.item.file.metadata_unreadable} onClick={() => {
          setMenu(null); onUpload(menu.item.parent, menu.item.id);
        }}><Upload size={15}/>{t("Загрузить новую версию")}</button>
        <button disabled={!canRecycle || !catalog.versions[menu.item.id]?.length} onClick={() => {
          setMenu(null); setHistoryId(menu.item.id);
        }}><History size={15}/>{t("История версий")}</button>
        <hr/>
      </>}
      <button disabled={!editable || menu.item.file?.metadata_unreadable} onClick={() => edit({ kind: "rename", item: menu.item })}>
        <Pencil size={15}/>{t("Переименовать")}
      </button>
      <button disabled={!editable || !canMove || menu.item.file?.metadata_unreadable} onClick={() => transfer([menu.item])}>
        <FolderInput size={15}/>{t("Переместить")}
      </button>
      <hr/>
      <button className="danger" disabled={menu.item.file
        ? !canRecycle || menu.item.file.metadata_unreadable
        : !editable || childCounts.has(menu.item.id)}
        title={!menu.item.file && childCounts.has(menu.item.id) ? t("Сначала переместите содержимое папки.") : undefined}
        onClick={() => {
          if (menu.item.file) recycle([menu.item.id]);
          else edit({ kind: "remove", item: menu.item });
        }}><Trash2 size={15}/>{menu.item.file ? t("В корзину") : t("Удалить")}</button>
      </>}
    </div>}
    {history && <VersionDialog file={history} versions={(catalog.versions[history.id] || []).flatMap(id => byId.get(id) ?? [])}
      close={() => setHistoryId(null)} editable={canRecycle} deleted={trashOpen} change={onChange} save={onSave}/>}
    {prompt && <EditDialog prompt={prompt} current={current} folders={folders} close={() => setPrompt(null)} apply={onChange}/>}
  </section>;
}
