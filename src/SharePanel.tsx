import { useEffect, useRef, useState } from "react";
import { invoke } from "@tauri-apps/api/core";
import { Clock, Copy, ExternalLink, FolderOpen, Link2, LockKeyhole, RefreshCcw, ShieldCheck, X } from "lucide-react";
import { formatFileBytes as formatBytes } from "./components";
import type { Catalog, StoredFile } from "./DriveExplorer";
import { formatLocale, t, translateMessage } from "./i18n";

export type ShareSource = {
  id: string;
  name: string;
  size: number | null;
  expected: NonNullable<StoredFile["expected"]>;
  revision: NonNullable<Catalog["revision"]>;
};
type Service = {
  phase: "available" | "active" | "removed" | "stopped";
  admin: boolean;
  webroot: boolean;
  version: string;
  expected: string;
  worker: boolean;
  https: boolean;
  ready: boolean;
  update: boolean;
};
type Item = { id: string; name: string; state: "active" | "expired" | "revoked" | null; expires: number | null };
type Links = { items: Item[]; unreadable: number; url: string | null };
type Props = {
  serverId: string;
  source: ShareSource | null;
  hasKey: boolean;
  busy: boolean;
  run: (label: string, operation: () => Promise<void>) => Promise<void>;
  notify: (message: string) => void;
  openDrive: () => void;
  clear: () => void;
};
type LinkAction = "resume" | "check" | "revoke" | "copy" | "forget";

async function copyLink(text: string) {
  try {
    if (navigator.clipboard?.writeText) { await navigator.clipboard.writeText(text); return; }
  } catch { /* WKWebView may require a temporary selection. */ }
  const field = document.createElement("textarea");
  field.value = text;
  field.readOnly = true;
  field.style.cssText = "position:fixed;opacity:0";
  const focus = document.activeElement;
  document.body.appendChild(field);
  try {
    field.select();
    if (!document.execCommand("copy")) throw t("Не удалось скопировать ссылку.");
  } finally {
    field.value = "";
    field.remove();
    if (focus instanceof HTMLElement) focus.focus();
  }
}

function status(item: Item) {
  if (item.state === "revoked") return t("Доступ закрыт");
  if (item.state === "expired") return t("Срок истёк");
  if (!item.state || !item.expires) return t("Нет подтверждения публикации");
  if (item.expires * 1000 <= Date.now()) return t("Срок истёк по часам устройства");
  return t("До {0}", new Date(item.expires * 1000).toLocaleString(formatLocale(), { dateStyle: "medium", timeStyle: "short" }));
}

export default function SharePanel({ serverId, source, hasKey, busy, run, notify, openDrive, clear }: Props) {
  const [service, setService] = useState<Service | null>(null);
  const [error, setError] = useState("");
  const [loading, setLoading] = useState(true);
  const [agreed, setAgreed] = useState(false);
  const [remove, setRemove] = useState(false);
  const [ttl, setTtl] = useState(3600);
  const [items, setItems] = useState<Item[]>([]);
  const [unreadable, setUnreadable] = useState(0);
  const [historyError, setHistoryError] = useState("");
  const [confirmId, setConfirmId] = useState<string | null>(null);
  const [revision, setRevision] = useState(0);
  const historyRequest = useRef(0);

  const inspect = (action: object) => invoke<Service>("share_service", { serverId, action });
  const links = (action: object) => invoke<Links>("share_links", { serverId, action });
  function updateList(result: Links) {
    // The full URL is never React state and is never placed in persistent storage.
    setItems(result.items);
    setUnreadable(result.unreadable);
    setHistoryError("");
  }
  useEffect(() => {
    let current = true;
    setLoading(true);
    setAgreed(false);
    setRemove(false);
    setError("");
    inspect({ op: "inspect" }).then(value => {
      if (current) setService(value);
    }).catch(err => {
      if (current) { setService(null); setError(String(err)); }
    }).finally(() => { if (current) setLoading(false); });
    return () => { current = false; };
  }, [serverId, revision]);

  useEffect(() => {
    if (!hasKey) return;
    const request = ++historyRequest.current;
    links({ op: "list" }).then(result => {
      if (request === historyRequest.current) updateList(result);
    }).catch(err => { if (request === historyRequest.current) setHistoryError(String(err)); });
    return () => { ++historyRequest.current; };
  }, [serverId, hasKey, revision]);

  function manage(op: "install" | "remove") {
    if (!service || (op === "install" ? !agreed : !remove)) return;
    void run(op === "install" ? t("Устанавливаем Share и проверяем HTTPS…") : t("Удаляем службы Share…"), async () => {
      const expected = service.expected;
      setAgreed(false);
      setRemove(false);
      try {
        const next = await inspect(op === "install" ? { op, expected, accept_terms: true } : { op, expected });
        setService(next);
        if (next.ready) notify(t("Служба Share и HTTPS готовы."));
        if (next.phase === "removed") notify(t("Службы Share удалены. Drive и Download продолжают работать."));
      } catch (e) {
        setRevision(n => n + 1);
        throw e;
      }
    });
  }

  function publish() {
    if (!source || !service?.ready || !hasKey || busy || loading) return;
    void run(t("Проверяем файл, шифруем копию и создаём ссылку…"), async () => {
      const { id, expected, revision } = source;
      ++historyRequest.current;
      try {
        updateList(await links({ op: "create", file: { id, expected, revision, ttl }, service: service.expected }));
        clear();
        notify(t("Ссылка создана. Скопируйте её в списке ниже."));
      } catch (e) {
        setRevision(n => n + 1);
        throw e;
      }
    });
  }

  function change(op: LinkAction, item: Item) {
    void run(op === "resume" ? t("Возобновляем отправку…") : t("Проверяем ссылку…"), async () => {
      ++historyRequest.current;
      setConfirmId(null);
      try {
        const result = await links({ op, id: item.id });
        updateList(result);
        if (op === "copy") {
          if (!result.url) throw t("Ссылка больше не действует.");
          await copyLink(result.url);
          notify(t("Ссылка скопирована. Любой, у кого она есть, сможет скачать файл."));
        }
        if (op === "revoke") notify(t("Новые скачивания запрещены. Уже начатые могут завершиться."));
      } catch (e) {
        setRevision(n => n + 1);
        throw e;
      }
    });
  }

  const installed = service?.phase === "active" || service?.phase === "stopped";
  const active = service?.phase === "active";
  const tooLarge = source?.size != null && source.size > 16 * 1024 * 1024;
  const disabled = busy || loading;
  return <div className="shareStack">
    {source && <section className="panel shareCard">
      <header className="panelHead"><h3><Link2 size={18}/>{t("Поделиться по ссылке")}</h3>
        <button disabled={busy} onClick={clear} aria-label={t("Отменить выбор файла")}><X size={15}/></button>
      </header>
      <strong className="shareName">{source.name}{source.size != null && <span> · {formatBytes(source.size)}</span>}</strong>
      {tooLarge ? <p className="filesCaution">{t("Размер файла для Share не должен превышать 16 МиБ.")}</p> : <>
        <p>{t("Создадим отдельную зашифрованную копию. Изменение или удаление файла в Drive не отзовёт ссылку.")}</p>
        <p>{t("В ссылке будут IP сервера и ключ копии. Передавайте её только получателю.")}</p>
        <div className="filesActions">
          <label>{t("Срок действия")}
            <select value={ttl} disabled={disabled} onChange={event => setTtl(Number(event.target.value))}>
              <option value="900">{t("15 минут")}</option><option value="3600">{t("1 час")}</option>
              <option value="86400">{t("24 часа")}</option><option value="604800">{t("7 дней")}</option>
            </select>
          </label>
          <button className="primary" onClick={publish} disabled={disabled || !hasKey || !service?.ready}>
            <Link2 size={16}/>{t("Создать ссылку")}
          </button>
        </div>
      </>}
    </section>}
    <section className="panel shareCard">
      <header className="panelHead">
        <h3><ShieldCheck size={18}/>Secret Share</h3>
        <button disabled={disabled} onClick={() => setRevision(n => n + 1)}>
          <RefreshCcw size={15}/>{t("Проверить службу")}
        </button>
      </header>
      {loading ? <p role="status">{t("Проверяем сервер по SSH и доступность HTTPS…")}</p> : error ?
        <p className="filesError" role="alert">{translateMessage(error)}</p> : service && <>
        {active && <div className="shareHealth">
          <span className={service.worker ? "filesHealthy" : "filesCaution"}>
            {service.worker ? t("Хранилище Share работает") : t("Хранилище Share не отвечает")}</span>
          <span className={service.https ? "filesHealthy" : "filesCaution"}>
            {service.https ? t("HTTPS проверен с этого устройства") : t("HTTPS на порту 8443 недоступен")}</span>
          <span>v{service.version}</span>
        </div>}
        {service.ready ? !source && <>
          <p>{t("В Drive откройте меню файла и выберите «Поделиться по ссылке». Получателю понадобится только браузер.")}</p>
          <div className="filesActions"><button disabled={busy} onClick={openDrive}><FolderOpen size={16}/>{t("Открыть Drive")}</button></div>
        </> : <>
          {active && !service.https && <p className="filesCaution">{t("Проверьте сертификат и входящие соединения TCP 8443. Публикация временно недоступна.")}</p>}
          {service.update && <p className="filesCaution">{t("Обновите Share до версии приложения.")}</p>}
          <p>{t("Для ссылок нужна отдельная служба на VPS. Drive и Download работают без неё.")}</p>
          <p>{t("По SSH установим подписанный модуль, создадим три системные учётные записи и включим автопродление сертификата. Откроется HTTPS на TCP 8443. Брандмауэр не меняем.")}</p>
          <p>{service.webroot ? t("Порт 80 уже занят. Для проверки IP используем каталог /var/www/html/.well-known/acme-challenge. Настройки веб-сервера не изменятся.")
            : t("Для подтверждения IP служба будет временно слушать TCP 80. Этот порт должен быть доступен из интернета.")}</p>
          {!service.admin ? <p className="filesCaution">{t("Для установки Share нужен обычный пользователь SSH с sudo без пароля.")}</p> : <>
            <label className="shareConsent">
              <input type="checkbox" checked={agreed} disabled={disabled} onChange={event => setAgreed(event.target.checked)}/>
              {t("Управляю сервером, согласен с условиями Let's Encrypt и публикацией IP в журналах сертификатов.")}
            </label>
            <div className="filesActions">
              <button className="primary" disabled={!agreed || disabled} onClick={() => manage("install")}>
                <LockKeyhole size={15}/>{installed ? t("Обновить или восстановить Share") : t("Установить Share")}
              </button>
              <button disabled={busy} onClick={() => void run(t("Открываем условия…"), async () => {
                await invoke("open_external", {url: "https://letsencrypt.org/repository/"});
              })}><ExternalLink size={15}/>{t("Условия Let's Encrypt")}</button>
            </div>
          </>}
        </>}
        {installed && service.admin && <details className="shareRemove">
          <summary>{t("Удаление службы")}</summary>
          <p>{t("Ссылки перестанут открываться. Зашифрованные копии, служебные учётные записи и сертификат останутся на сервере. После повторной установки неистёкшие ссылки могут снова заработать.")}</p>
          <label className="shareConsent"><input type="checkbox" checked={remove} disabled={disabled} onChange={e => setRemove(e.target.checked)}/>
            {t("Остановить выдачу файлов и удалить службы Share")}</label>
          <button className="danger" disabled={disabled || !remove} onClick={() => manage("remove")}>{t("Удалить службы Share")}</button>
        </details>}
      </>}
    </section>
    {hasKey && <section className="panel shareCard">
      <h3><Clock size={17}/>{t("Ссылки на этом устройстве")}</h3>
      {historyError && <p role="alert" className="filesError">{translateMessage(historyError)}</p>}
      {unreadable > 0 && <p className="filesCaution">{t("Не удалось открыть записей журнала с текущим ключом файлов — {0}.", unreadable)}</p>}
      {!items.length && !historyError && <p>{t("Здесь появятся созданные ссылки и незавершённые отправки.")}</p>}
      {items.length > 0 && <ul className="filesList">
        {items.map(item => <li key={item.id} className="filesRow">
          <div className="filesMeta"><strong>{item.name}</strong><span>{status(item)}</span></div>
          <div className="filesActions">
            {item.state === "revoked" || item.state === "expired" ?
              <button disabled={busy} onClick={() => change("forget", item)}>{t("Убрать из истории")}</button>
            : confirmId === item.id ? <>
              <button className="danger" disabled={busy} onClick={() => change("revoke", item)}>{t("Подтвердить отзыв")}</button>
              <button disabled={busy} onClick={() => setConfirmId(null)}>{t("Назад")}</button>
            </> : <>
              {item.state ? <>
                <button disabled={disabled || !service?.ready || (item.expires != null && item.expires * 1000 <= Date.now())}
                  onClick={() => change("copy", item)}><Copy size={15}/>{t("Копировать ссылку")}</button>
                <button disabled={busy} onClick={() => change("check", item)}>{t("Проверить")}</button>
              </> : <button disabled={disabled || !service?.ready} onClick={() => change("resume", item)}>{t("Продолжить отправку")}</button>}
              <button disabled={busy} onClick={() => setConfirmId(item.id)}>{item.state ? t("Отозвать") : t("Отменить отправку")}</button>
            </>}
          </div>
        </li>)}
      </ul>}
    </section>}
  </div>;
}
