import DeviceCenter from "./DeviceCenter";
import { useEffect, useRef, useState } from "react";
import { invoke } from "@tauri-apps/api/core";
import { t, translateMessage } from "./i18n";
import { save } from "@tauri-apps/plugin-dialog";
import type { AppConfig } from "./appModel";

type Role = "guest" | "manager" | "master" | "owner";
type Policy = { role: Role; issuer: string; issuer_name:string; created:number; claimed?:number; paused:boolean; revision:number; detached:boolean; hardware:string };
type Dashboard = {me:string; role:Role; states:Record<string,{installation?:string;manageable:boolean;online:boolean|null;affected:number}>; events:{actor:string;action:string;id:string;name:string;at:number}[]};
function roleLabel(r?:Role) {
  return r === "master" ? t("Мастер") : r === "manager" ? t("Организатор") : r === "owner" ? t("Главный владелец") : t("Участник");
}
function actor(id:string,name?:string) {
  return id === "owner" ? roleLabel("owner") : [name,id.slice(0,8)].filter(Boolean).join(" · ");
}
function eventLabel(action:string) {
  return ({tunnel:t("Только туннель"),files:t("Только файлы"),invite:t("Приглашение создано"),activate:t("Активация"),pause:t("Приостановка"),resume:t("Возобновление"),cancel:t("Приглашение отменено"),revoke:t("Доступ отозван")} as Record<string,string>)[action];
}
type Rights = { master?:boolean;manager?:boolean;metadata?:boolean; tunnel: boolean; files: boolean };
type Device = { policy?:Policy; setup_until?: number; relay?: {host:string; port:number}; id: string; access: Rights & { name: string }; expires: number | null };
export type Registry = { dashboard?:Dashboard; owner: boolean; invitation_block?: { hop: number; reason: "management" | "unreachable" }; devices: Device[]; last_started?: Record<string, number> };
type Invitation = { device: Device; link: string; code: string; qr_svg: string | null };
type Props = { config: AppConfig; close: () => void; accept: () => void; setup: () => void };

export function rights(access: Rights) {
  return [access.metadata && roleLabel(access.master?"master":access.manager?"manager":"guest"),access.tunnel && t("Туннель"), access.files && t("Файлы")].filter(Boolean).join(" · ");
}

export default function DevicesDialog({ config, close, accept, setup }: Props) {
  const [center,showCenter] = useState(false);
  const ref = useRef<HTMLDialogElement>(null);
  const servers = config.servers;
  const [serverId, select] = useState(servers.find(s => s.id === config.selected_server_id)?.id ?? servers[0]?.id ?? "");
  const chained = !!servers.find(s => s.id === serverId)?.jump_server_id;
  const [list, setList] = useState<Registry>();
  const [invitation, setInvitation] = useState<Invitation>();
  const [confirm, setConfirm] = useState<Device>();
  const [role,setRole]=useState<Role>("guest");
  const [limit,restrict]=useState<"tunnel"|"files">();
  const [changing,change]=useState(false);
  const dashboard=list?.dashboard;
  const scope=dashboard?.role==="manager"?list?.devices.find(d=>d.id===dashboard.me)?.access:undefined;
  const affected=confirm?dashboard?.states[confirm.id]?.affected??0:0;
  const [adding, setAdding] = useState(false);
  const [expanded, expand] = useState("");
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
  async function send(op: "list" | "invite" | "revoke" | "change", selected = serverId) {
    const call = <T,>(request: object) => invoke<T>("device_access", { serverId:selected, request });
    setBusy(true); setError(""); setNotice(""); showCode(false);
    try {
      if (op === "invite") {
        const value = await call<Invitation>({ op, ...(dashboard ? {role} : {}), access: { name: name.trim(), tunnel, files } });
        setAdding(false);setInvitation(value); setList(undefined); setName(""); setFiles(false); setTunnel(true); setRole("guest");
      } else {
        if (confirm && limit) {
          await call({op:"limit",id:confirm.id,revision:confirm.policy?.revision??0,tunnel:limit==="tunnel"});
          setNotice(t("Права ограничены"));
        } else if (confirm && (op==="change" || (op==="revoke" && dashboard && confirm.expires===null))) {
          await call({op:op==="change"?"change":"remove",id:confirm.id,revision:confirm.policy?.revision??0,affected,
            ...(op==="change"?{paused:!confirm.policy?.paused}:{})});
          setNotice(op==="revoke"?t("Доступ отозван"):confirm.policy?.paused?t("Доступ возобновлён"):t("Доступ приостановлен"));
        } else if (op === "revoke" && confirm) {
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
        if (op==="list" && list && current.owner) {
          const known=new Set(list.devices.filter(d=>!d.expires && !d.setup_until).map(d=>d.id));
          const activated=current.devices.filter(d=>!d.relay && !d.expires && !d.setup_until && !known.has(d.id));
          if (activated.length) setNotice(t("Новые устройства · {0}",activated.map(d=>d.access.name).join(", ")));
        }
        setRole("guest");setList(current);
      }
    } catch (e) {
      setAdding(false);setList(undefined); setError(translateMessage(String(e)));
    } finally { change(false);restrict(undefined);setConfirm(undefined); setBusy(false); }
  }
  return <dialog ref={ref} className="confirmationDialog appDetails devicesDialog" aria-labelledby="devices-heading"
    onCancel={e => { if (busy || adding) e.preventDefault(); if (!busy) setAdding(false); }} onClose={close}>
    <h2 id="devices-heading">{adding?t("Добавить устройство"):t("Мои устройства")}</h2>
    <fieldset disabled={busy}>
      {!adding && !invitation && !confirm && servers.length>0 && <div className="grantFooter">
        <button aria-pressed={center} onClick={()=>showCenter(true)}>{t("Все устройства")}</button>
        <button aria-pressed={!center} onClick={()=>showCenter(false)}>{t("По серверам")}</button>
      </div>}
      {center ? <DeviceCenter servers={servers} open={(id,grant)=>{
        select(id);expand(grant);showCenter(false);setList(undefined);setError("");setNotice("");
        void send("list",id);
      }}/> : <>
      {adding ? <div className="grantTarget"><svg width="20" height="20" viewBox="0 0 24 24" fill="none" stroke="currentColor" strokeWidth="1.7" aria-hidden="true"><rect x="3" y="4" width="18" height="7" rx="2"/><rect x="3" y="13" width="18" height="7" rx="2"/><path d="M6 7.5h3M6 16.5h3"/></svg>{servers.find(s=>s.id===serverId)?.name}</div> : servers.length ? <label>{t("Сервер")}
        <select value={serverId} disabled={!!confirm || !!invitation} onChange={event => {
          expand("");select(event.target.value); setList(undefined); setError(""); setNotice(""); setName(""); setFiles(false); setTunnel(true); setRole("guest");
        }}>{servers.map(s => <option key={s.id} value={s.id}>{s.jump_server_id ? (servers.find(h => h.id === s.jump_server_id)?.name ?? "…") + " → " : ""}{s.name}</option>)}</select>
      </label> : <p>{t("Для управления устройствами выберите прямой профиль сервера.")}</p>}
      {chained && !list && !invitation && <p className="fieldNote">{t("Для цепочки нужны обновлённые агенты и права владельца на каждом сервере. Устройство получит отдельные ключи.")}</p>}
      {busy && <p role="status">{t("Обрабатываем настройки…")}</p>}
      {error && <p role="alert">{error}</p>}
      {notice && <p role="status">{notice}</p>}
      {adding ? <>
            <label className="grantField">{t("Название устройства")}<input autoFocus value={name} onChange={e=>setName(e.target.value)} placeholder={t("Например, ТВ в гостиной")} /></label>
            {dashboard && dashboard.role!=="manager" && <label className="grantField">{t("Роль")}<select value={role} onChange={e=>setRole(e.target.value as Role)}>
              <option value="guest">{roleLabel("guest")}</option>
              <option value="manager">{roleLabel("manager")}</option>
              {dashboard.role==="owner" && <option value="master">{roleLabel("master")}</option>}
            </select></label>}
            {role==="guest" && <p className="fieldNote">{t("Участник пользуется выбранными функциями и не может приглашать других.")}</p>}
            {role==="master" && <p role="alert">{t("Мастер управляет всеми участниками и организаторами. Может выдавать доступ к туннелю и файлам. Терминал недоступен.")}</p>}
            {role==="manager" && <p>{t("Организатор приглашает участников в пределах своих прав и управляет только ими.")}</p>}
            <div className="grantOptions">
              <label><input type="checkbox" disabled={scope && !scope.tunnel} checked={tunnel} onChange={e=>setTunnel(e.target.checked)}/>
                <span><strong>{t("Туннель")}</strong><small>{t("Подключать приложения через сервер")}</small></span></label>
              <label><input type="checkbox" disabled={scope && !scope.files} checked={files} onChange={e=>setFiles(e.target.checked)}/>
                <span><strong>{t("Файлы")}</strong><small>{t("Открывать, менять и удалять файлы")}</small></span></label>
            </div>
            {name.trim() && !validName && <p role="alert">{t("Введите до 40 символов. Используйте буквы, цифры, пробелы и знаки . _ ( ) -")}</p>}
            {!tunnel && !files && <p role="alert">{t("Выберите хотя бы одно разрешение.")}</p>}
            <div className="grantFooter">
            <button onClick={()=>setAdding(false)}>{t("Назад")}</button>
            <button className="primary" disabled={!validName || !(tunnel || files)} onClick={() => void send("invite")}>{t("Создать приглашение")}</button>
            </div>
      </> : invitation && !confirm ? <>
        <strong>{invitation.device.policy && roleLabel(invitation.device.policy.role)+" · "}{invitation.device.access.name} · {rights(invitation.device.access)}</strong>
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
        {affected>0 && <p>{t("Устройства, которые перейдут владельцу: {0}. Их доступ сохранится.",affected)}</p>}
        {limit ? <><p>{limit==="tunnel"?t("Оставить только туннель? Проверьте резервную копию ключа файлов."):t("Оставить только файлы?")}</p>
          <p>{t("Текущие сеансы завершатся. Для расширения прав понадобится новое приглашение.")}</p></> : changing ? <p>{confirm.policy?.paused?t("Возобновить доступ с прежним ключом?"):t("Приостановить доступ? Сеансы завершатся. Ключ можно будет включить снова.")}</p> : <>
        <p>{confirm.expires !== null ? t("Отменить приглашение? Использовать его больше не получится.") :
          t("Отозвать доступ? Сеансы этого ключа завершатся. Для повторного подключения понадобится новое приглашение.")}</p>
        {confirm.expires === null && confirm.access.files && <p>{t("Перед отзывом проверьте резервную копию ключа файлов. Если этот ключ был единственным, зашифрованные файлы станут недоступны.")}</p>}
        </>}
        <button autoFocus onClick={() => {change(false);restrict(undefined);setConfirm(undefined);}}>{t("Назад")}</button>
        <button onClick={() => void send(changing?"change":"revoke")}>{t("Подтвердить")}</button>
      </> : <>
        {!list && <p>{t("Выдайте каждому устройству отдельный ключ. Потеряли устройство? Отзовите его доступ и пригласите новое.")}</p>}
        <div className="grantFooter">
        {list?.owner && !list.invitation_block && <button className="primary" onClick={()=>{setRole("guest");setTunnel(scope?.tunnel??true);setFiles(!!scope && !scope.tunnel && scope.files);
          setAdding(true);setError("");setNotice("");}}>{t("Добавить устройство")}</button>}
        {serverId && <button key={list ? "refresh" : "show"} className={list ? "" : "primary"} onClick={() => void send("list")}>{list ? t("Обновить список") : t("Показать устройства")}</button>}
        </div>
        {list && <>
          {dashboard ? <><strong>{roleLabel(dashboard.role)} · {t("Этот профиль")}</strong>
            <p className="fieldNote">{t("Статус на момент обновления. Копии одного ключа отображаются как одно устройство.")}</p>
          </> : <p>{list.owner ? t("Здесь показаны только приглашённые устройства. Терминал доступен владельцу.") : t("Вам доступен только собственный профиль. Изменить права может владелец.")}</p>}
          {!list.devices.length && <p>{t("Приглашённых устройств пока нет.")}</p>}
          {list.devices.map(d => {
            const p=d.policy, state=dashboard?.states[d.id], until=d.setup_until??d.expires;
            const can=dashboard?state?.manageable:list.owner;
            const status=until!=null ? (until*1000>Date.now()?t("Ожидает подключения"):t("Срок истёк")) :
              p?.paused ? t("Доступ приостановлен") : state?.online ? t("Подключено") : state?.online===false?t("Нет активных сеансов"):t("Доступ выдан");
            const open=expanded===d.id;
            return <article key={d.id} className="grantCard">
              <button className="grantToggle" aria-expanded={open} onClick={()=>expand(open?"":d.id)}>
                <span className="grantIdentity">
                  <strong>{d.access.name} {dashboard?.me===d.id && t("Это устройство")}</strong>
                  <span>{d.relay?t("Только пересылка до следующего сервера"):[p && roleLabel(p.role),rights(d.access)].filter(Boolean).join(" · ")}</span>
                  {p?.hardware && <small>{p.hardware.replace("FS ",t("Раздел")+" ")}</small>}
                </span>
                <span className={p?.paused?"pausedGrant":state?.online?"activeGrant":"quietGrant"}>{status}</span>
                <svg width="16" height="16" viewBox="0 0 16 16" aria-hidden="true"><path d="M3 6l5 5 5-5" fill="none" stroke="currentColor" strokeWidth="1.6"/></svg>
              </button>
              {open && <><div className="grantSummary">
                <small>{t("Идентификатор")} · {d.id.slice(0,8)}</small>
                {p?.issuer && <small>{t("Пригласил · {0}",actor(p.issuer,p.issuer_name))}</small>}
                {!!p?.created && <small>{t("Приглашение · {0}",new Date(p.created*1000).toLocaleString())}</small>}
                {!!p?.claimed && <small>{t("Активация · {0}",new Date(p.claimed*1000).toLocaleString())}</small>}
                {p?.detached && <small>{t("Управляет главный владелец")}</small>}
                {!!list.last_started?.[d.id] && <small className="fieldNote">{t("Последний запуск · {0}", new Date(list.last_started[d.id] * 1000).toLocaleString())}</small>}
              </div>
              {can && <div className="grantActions">
                {dashboard && until==null && d.access.files && d.access.tunnel && (!p || p.role==="guest") && <>
                  <button onClick={()=>{restrict("tunnel");setConfirm(d);}}>{t("Только туннель")}</button>
                  <button onClick={()=>{restrict("files");setConfirm(d);}}>{t("Только файлы")}</button>
                </>}
                {dashboard && until==null && <button onClick={()=>{change(true);setConfirm(d);}}>{p?.paused?t("Возобновить"):t("Приостановить")}</button>}
                <button onClick={()=>setConfirm(d)}>{d.expires!==null?t("Отменить приглашение"):t("Отозвать доступ")}</button>
              </div>}</>}
            </article>;
          })}
          {!!dashboard?.events.length && <details><summary>{t("История доступа")}</summary>
            {dashboard.events.map((e,i)=><article key={i}><div className="grantSummary">
              <strong>{eventLabel(e.action)} · {e.name} · {e.id.slice(0,8)}</strong>
              <small>{new Date(e.at*1000).toLocaleString()} · {actor(e.actor,list.devices.find(d=>d.id===e.actor)?.access.name)}</small>
            </div></article>)}
          </details>}
          {list.owner && list.invitation_block && <p role="status">{list.invitation_block.reason === "management"
            ? t("Сервер №{0} в цепочке не разрешил создать приглашение. Ключ только для пересылки подходит для туннеля. Для приглашения выберите профиль владельца и проверьте версию агента.", list.invitation_block.hop)
            : t("Не удалось проверить сервер №{0} в цепочке. Проверьте соединение и обновите список.", list.invitation_block.hop)}</p>}

        </>}
        {!list && <p className="fieldNote">{t("Импорт профиля копирует ключ. Отзыв общего ключа затронет все его копии.")}</p>}
        <button onClick={() => { close(); accept(); }}>{t("Принять приглашение")}</button>
        {!list && <button onClick={() => { close(); setup(); }}>{t("Мастер настройки")}</button>}
      </>}
      </>}
    </fieldset>
    {!adding && <div><button disabled={busy} onClick={() => ref.current?.close()}>{t("Закрыть")}</button></div>}
  </dialog>;
}
