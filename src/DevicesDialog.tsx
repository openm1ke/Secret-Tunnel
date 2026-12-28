import { useEffect, useRef, useState } from "react";
import { invoke } from "@tauri-apps/api/core";
import { t, translateMessage } from "./i18n";
import { save } from "@tauri-apps/plugin-dialog";
import type { AppConfig } from "./appModel";

type Rights = { tunnel: boolean; files: boolean };
type Device = { setup_until?: number; relay?: {host:string; port:number}; id: string; access: Rights & { name: string }; expires: number | null };
type Registry = { owner: boolean; invitation_block?: { hop: number; reason: "management" | "unreachable" }; devices: Device[]; last_started?: Record<string, number> };
type Invitation = { device: Device; link: string; code: string; qr_svg: string | null };
type Props = { config: AppConfig; close: () => void; accept: () => void; setup: () => void };

export function rights(access: Rights) {
  return [access.tunnel && t("Туннель"), access.files && t("Файлы")].filter(Boolean).join(" · ");
}

export default function DevicesDialog({ config, close, accept, setup }: Props) {
  const ref = useRef<HTMLDialogElement>(null);
  const servers = config.servers;
  const [serverId, select] = useState(servers.find(s => s.id === config.selected_server_id)?.id ?? servers[0]?.id ?? "");
  const chained = !!servers.find(s => s.id === serverId)?.jump_server_id;
  const [list, setList] = useState<Registry>();
  const [invitation, setInvitation] = useState<Invitation>();
  const [confirm, setConfirm] = useState<Device>();
  const [name, setName] = useState("");
  const validName = /^[\p{L}\p{N} ._()-]{1,40}$/u.test(name.trim());
  const [tunnel, setTunnel] = useState(true);
  const [files, setFiles] = useState(false);
  const [code, showCode] = useState(false);
  const [busy, setBusy] = useState(false);
  const [error, setError] = useState("");
  const [notice, setNotice] = useState("");
  useEffect(() => { ref.current?.showModal(); }, []);
  useEffect(() => {
    if (!invitation) return;
    const timeout = setTimeout(() => {
      setInvitation(undefined); setConfirm(undefined); showCode(false);
      setNotice(t("Срок приглашения истёк. Обновите список устройств."));
    }, Math.max(0, Math.min(600000, (invitation.device.expires ?? 0) * 1000 - Date.now())));
    return () => clearTimeout(timeout);
  }, [invitation]);

  async function copyInvitation(link: string) {
    try {
      await navigator.clipboard.writeText(link);
      setNotice(t("Скопировано"));
    } catch { setError(t("Не удалось скопировать. Выделите текст вручную.")); }
  }
  async function saveInvitation(link: string) {
    setBusy(true); setError(""); setNotice("");
    try {
      const path = await save({ defaultPath: "SecretTunnel-device.stprofile" });
      if (path) {
        await invoke("transfer_write_file", { path, payload: link });
        setNotice(t("Зашифрованный файл сохранён"));
      }
    } catch (e) { setError(translateMessage(String(e))); }
    finally { setBusy(false); }
  }
  async function send(op: "list" | "invite" | "revoke") {
    const call = <T,>(request: object) => invoke<T>("device_access", { serverId, request });
    setBusy(true); setError(""); setNotice(""); showCode(false);
    try {
      if (op === "invite") {
        const value = await call<Invitation>({ op, access: { name: name.trim(), tunnel, files } });
        setInvitation(value); setList(undefined); setName(""); setFiles(false); setTunnel(true);
      } else {
        if (op === "revoke" && confirm) {
          await call({ op, id: confirm.id, pending: confirm.expires !== null });
          setInvitation(undefined);
          setNotice(confirm.expires === null ? t("Доступ отозван") : t("Приглашение отменено"));
        }
        const current = await call<Registry>({ op: "list" });
        if (invitation && op === "list") {
          const row = current.devices.find(d => d.id === invitation.device.id);
          if (current.owner && row?.expires && row.expires * 1000 > Date.now()) {
            setNotice(t("Устройство ещё не приняло приглашение. QR-код и ссылка по-прежнему действуют."));
            return;
          }
          setInvitation(undefined);
          setNotice(!row ? t("Приглашение больше не найдено на сервере.") : row.expires === null ? t("Доступ выдан") : t("Срок истёк"));
        }
        setList(current);
      }
    } catch (e) {
      setList(undefined); setError(translateMessage(String(e)));
    } finally { setConfirm(undefined); setBusy(false); }
  }
  return <dialog ref={ref} className="confirmationDialog appDetails devicesDialog" aria-labelledby="devices-heading"
    onCancel={e => { if (busy) e.preventDefault(); }} onClose={close}>
    <h2 id="devices-heading">{t("Мои устройства")}</h2>
    <fieldset disabled={busy}>
      {servers.length ? <label>{t("Сервер")}
        <select value={serverId} disabled={!!confirm || !!invitation} onChange={event => {
          select(event.target.value); setList(undefined); setError(""); setNotice(""); setName(""); setFiles(false); setTunnel(true);
        }}>{servers.map(s => <option key={s.id} value={s.id}>{s.jump_server_id ? (servers.find(h => h.id === s.jump_server_id)?.name ?? "…") + " → " : ""}{s.name}</option>)}</select>
      </label> : <p>{t("Для управления устройствами выберите прямой профиль сервера.")}</p>}
      {chained && <p className="fieldNote">{t("Для цепочки нужны обновлённые агенты и права владельца на каждом сервере. Устройство получит отдельные ключи.")}</p>}
      {busy && <p role="status">{t("Обрабатываем настройки…")}</p>}
      {error && <p role="alert">{error}</p>}
      {notice && <p role="status">{notice}</p>}
      {invitation && !confirm ? <>
        <strong>{invitation.device.access.name} · {rights(invitation.device.access)}</strong>
        <p>{t("Одно приглашение на 10 минут. На новом устройстве откройте «Мои устройства» → «Принять приглашение». Код передайте отдельно.")}</p>
        <p>{t("Действует до {0}", new Date(invitation.device.expires! * 1000).toLocaleTimeString())}</p>
        {code ? <code>{invitation.code}</code> : <>
          {invitation.qr_svg && <img alt={t("Сканировать QR-код")} src={"data:image/svg+xml;charset=utf-8," + encodeURIComponent(invitation.qr_svg)} />}
          <input aria-label={t("Ссылка переноса")} readOnly value={invitation.link} onFocus={e => e.currentTarget.select()} />
          <button onClick={() => void copyInvitation(invitation.link)}>{t("Скопировать ссылку")}</button>
          <p className="fieldNote">{t("На телевизоре откройте «Принять приглашение» → «Открыть файл». Перенесите файл на флешке и введите код отдельно.")}</p>
          <button onClick={() => void saveInvitation(invitation.link)}>{t("Сохранить файл")}</button>
        </>}
        <button onClick={() => showCode(!code)}>{code ? t("Скрыть код") : t("Показать код")}</button>
        <button className="primary" onClick={() => void send("list")}>{t("Обновить список")}</button>
        <button onClick={() => { setConfirm(invitation.device); showCode(false); }}>{t("Отменить приглашение")}</button>
      </> : confirm ? <>
        <strong>{confirm.access.name} · {confirm.id.slice(0, 8)}</strong>
        <p>{confirm.expires !== null ? t("Отменить приглашение? Использовать его больше не получится.") :
          t("Отозвать доступ? Сеансы этого ключа завершатся. Для повторного подключения понадобится новое приглашение.")}</p>
        {confirm.expires === null && confirm.access.files && <p>{t("Перед отзывом проверьте резервную копию ключа файлов. Если этот ключ был единственным, зашифрованные файлы станут недоступны.")}</p>}
        <button autoFocus onClick={() => setConfirm(undefined)}>{t("Назад")}</button>
        <button onClick={() => void send("revoke")}>{t("Подтвердить")}</button>
      </> : <>
        {!list && <p>{t("Выдайте каждому устройству отдельный ключ. Потеряли устройство? Отзовите его доступ и пригласите новое.")}</p>}
        {serverId && <button key={list ? "refresh" : "show"} className={list ? "" : "primary"} onClick={() => void send("list")}>{list ? t("Обновить список") : t("Показать устройства")}</button>}
        {list && <>
          <p>{list.owner ? t("Здесь показаны только приглашённые устройства. Терминал доступен владельцу.") : t("Вам доступен только собственный профиль. Изменить права может владелец.")}</p>
          {!list.devices.length && <p>{t("Приглашённых устройств пока нет.")}</p>}
          {list.devices.map(d => <article key={d.id}>
            <span><strong>{d.access.name}</strong> · {d.id.slice(0, 8)}<br/>{d.relay ? t("Только пересылка до следующего сервера") : rights(d.access)} · {(d.setup_until ?? d.expires) === null ? t("Доступ выдан") :
              (d.setup_until ?? d.expires ?? 0) * 1000 > Date.now() ? t("Ожидает подключения") : t("Срок истёк")}
              {!!list.last_started?.[d.id] && <small className="fieldNote"><br/>{t("Последний запуск · {0}", new Date(list.last_started[d.id] * 1000).toLocaleString())}</small>}</span>
            {list.owner && <button onClick={() => setConfirm(d)}>{d.expires !== null ? t("Отменить приглашение") : t("Отозвать доступ")}</button>}
          </article>)}
          {list.owner && list.invitation_block && <p role="status">{list.invitation_block.reason === "management"
            ? t("Сервер №{0} в цепочке не разрешил создать приглашение. Ключ только для пересылки подходит для туннеля. Для приглашения выберите профиль владельца и проверьте версию агента.", list.invitation_block.hop)
            : t("Не удалось проверить сервер №{0} в цепочке. Проверьте соединение и обновите список.", list.invitation_block.hop)}</p>}
          {list.owner && !list.invitation_block && <>
            <p>{t("Выберите тип устройства или введите своё название.")}</p>
            <div className="deviceKinds">{[t("Телефон"), t("Телевизор"), t("Компьютер")].map(kind =>
              <button key={kind} onClick={() => setName(kind)}>{kind}</button>)}</div>
            <label>{t("Название устройства")}<input value={name} onChange={e => setName(e.target.value)} /></label>
            <label><input type="checkbox" checked={tunnel} onChange={e => setTunnel(e.target.checked)} /> {t("Туннель")}</label>
            <label><input type="checkbox" checked={files} onChange={e => setFiles(e.target.checked)} /> {t("Файлы")}</label>
            {files && <p>{t("Устройство получит доступ к хранилищу в пределах правил сервера, включая изменение и удаление файлов.")}</p>}
            {name.trim() && !validName && <p role="alert">{t("Введите до 40 символов. Используйте буквы, цифры, пробелы и знаки . _ ( ) -")}</p>}
            {!tunnel && !files && <p role="alert">{t("Выберите хотя бы одно разрешение.")}</p>}
            <button className="primary" disabled={!validName || !(tunnel || files)} onClick={() => void send("invite")}>{t("Создать приглашение")}</button>
          </>}
        </>}
        <p className="fieldNote">{t("Импорт профиля копирует ключ. Отзыв общего ключа затронет все его копии.")}</p>
        <button onClick={() => { close(); accept(); }}>{t("Принять приглашение")}</button>
        {!list && <button onClick={() => { close(); setup(); }}>{t("Мастер настройки")}</button>}
      </>}
    </fieldset>
    <div><button disabled={busy} onClick={() => ref.current?.close()}>{t("Закрыть")}</button></div>
  </dialog>;
}
