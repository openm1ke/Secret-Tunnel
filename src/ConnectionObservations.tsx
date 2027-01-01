import { useCallback, useEffect, useMemo, useRef, useState } from "react";
import { invoke } from "@tauri-apps/api/core";
import { t, formatLocale, translateMessage } from "./i18n";

type Event = {
  id: number; session: number; at_ms: number; source: string; protocol: string;
  process: string | null; pid: number | null; application: string | null; uid: number | null; identity: string;
  destination_hidden: boolean; destination: string | null; requested_destination: string | null; port: number | null;
  name: { source: string; names: string[]; ambiguous: boolean } | null;
  action: string; channel: string; proxy_port: number | null; route: string[];
  rule: { id: string; label: string } | null; outcome: string; error: string | null;
  failure_stage?: string | null;
};
type Snapshot = { capturing: boolean; session: number; redacted: boolean; evicted: number; dropped: number; limit: number; events: Event[] };
const source = (value: string) => value === "socks" ? t("Движок SOCKS") : value === "interceptor" ? t("Перехватчик") : value === "vpn" ? t("Пакеты VPN") : t("Событие правила");
const channel = (value: string) => value === "main" ? t("Основной SSH") : value === "priority_udp" ? t("Отдельный SSH приложения") : t("SSH не подтверждён");
const action = (value: string) => value === "tunnel" ? t("В туннель") : value === "direct" ? t("Напрямую") : value === "block" ? t("Блокировка") : value === "captured" ? t("Захвачено VPN") : t("Неизвестно");
function outcome(value: string) {
  switch (value) {
    case "opened": return t("Соединение открыто"); case "queued": return t("Поставлено в очередь SSH");
    case "closed": return t("Соединение закрыто"); case "failed": return t("Ошибка соединения");
    case "blocked": return t("Заблокировано"); case "cancelled": return t("Наблюдение прервано");
    case "session_ended": return t("Сеанс завершён"); default: return t("Наблюдалось");
  }
}
function identity(value: string) {
  return value === "process_log" ? t("Имя процесса из перехватчика") : value === "uid_lookup" ? t("UID проверен системой") : value === "uid_cache" ? t("UID из кэша") : t("Приложение неизвестно");
}
function nameSource(value: string, ambiguous: boolean) {
  return value === "request" ? t("Имя из SOCKS-запроса") : value === "tls" ? t("Имя из TLS") : value === "component_domain" ? t("Домен из события правила")
    : ambiguous ? t("DNS-подсказка: несколько имён") : t("DNS-подсказка");
}
function target(event: Event) {
  if(event.destination_hidden)return t("Назначение скрыто");
  const host=event.destination || event.name?.names.join(", ");
  return host ? `${host}${event.port ? `:${event.port}` : ""}` : t("Назначение неизвестно");
}

export default function ConnectionObservations({ onCopy }: { onCopy: (text: string) => void }) {
  const [open,setOpen]=useState(false),[reveal,setReveal]=useState(false),[query,setQuery]=useState("");
  const [snapshot,setSnapshot]=useState<Snapshot|null>(null),[error,setError]=useState(""),[busy,setBusy]=useState(false);
  const serial=useRef(0),pending=useRef(false);
  const refresh=useCallback(async(command="snapshot")=>{
    if(command==="snapshot"&&pending.current)return;
    const ticket=++serial.current;pending.current=true;if(command!=="snapshot")setBusy(true);
    try {const value=await invoke<Snapshot>("connection_observations",{action:command,reveal});if(ticket===serial.current){setSnapshot(value);setError("");}}
    catch(e){if(ticket===serial.current)setError(String(e));}
    finally{if(ticket===serial.current){pending.current=false;setBusy(false);}}
  },[reveal]);
  useEffect(()=>{
    if(!open)return;
    pending.current=false;void refresh();const timer=setInterval(()=>void refresh(),1000);
    return()=>{serial.current++;pending.current=false;clearInterval(timer);};
  },[open,refresh]);
  const shown=useMemo(()=>{
    const needle=query.trim().toLocaleLowerCase();
    return (snapshot?.events||[]).filter(e=>!needle||[e.process,e.application,e.protocol,e.channel,channel(e.channel),e.destination,...(e.name?.names||[])].some(v=>v?.toLocaleLowerCase().includes(needle))).slice(0,50);
  },[snapshot,query]);
  const copy=()=>onCopy(JSON.stringify({...snapshot,events:shown},null,2));
  return <details className="connectionObservations" onToggle={e=>setOpen(e.currentTarget.open)}>
    <summary>{t("Наблюдаемые соединения")}{snapshot?.capturing ? ` · ${t("Сбор включён")}` : ""}</summary>
    {open&&<>
      <p className="fieldNote">{t("Новые наблюдения хранятся только в памяти. Содержимое запросов не собирается. События разных источников не объединяются по совпадению IP.")}</p>
      <div className="observationControls">
        <button className="ghost" disabled={busy} onClick={()=>void refresh(snapshot?.capturing?"stop":"start")}>{snapshot?.capturing?t("Остановить сбор"):t("Начать сбор")}</button>
        <button className="ghost" disabled={busy} onClick={()=>void refresh("clear")}>{t("Очистить наблюдения")}</button>
        <button className="ghost" disabled={!shown.length} onClick={copy}>{t("Копировать показанные")}</button>
        <label className="checkboxLine"><input type="checkbox" checked={reveal} onChange={e=>{serial.current++;pending.current=false;setBusy(false);setSnapshot(null);setReveal(e.target.checked);}}/>{t("Показать назначения и ошибки")}</label>
      </div>
      <input maxLength={256} aria-label={t("Поиск наблюдений")} placeholder={t("Приложение, TCP/UDP или назначение")} value={query} onChange={e=>setQuery(e.target.value)}/>
      {error&&<p className="connectionError">{translateMessage(error)}</p>}
      <p className="fieldNote">{snapshot?.capturing?t("Сбор включён"):t("Сбор выключен")} · {t("Показано: {0} · вытеснено: {1} · пропущено: {2}",shown.length,snapshot?.evicted||0,snapshot?.dropped||0)}</p>
      <p className="fieldNote">{t("Ограничение журнала не ограничивает сетевой трафик. «Пропущено» — записи диагностики.")}</p>
      {!shown.length?<p className="fieldNote">{t("Начните сбор и повторите подключение в нужном приложении.")}</p>:<ol className="observationList">{shown.map(e=><li key={e.id} className="observationRow">
        <div className="observationMeta"><time>{new Date(e.at_ms).toLocaleTimeString(formatLocale())}</time><span>{source(e.source)}</span><span>{e.protocol||"—"}</span><strong>{outcome(e.outcome)}</strong></div>
        <div className="observationTarget"><strong>{e.application||e.process||t("Приложение неизвестно")}</strong><span> → {target(e)}</span></div>
        <p className="fieldNote">{action(e.action)} · {channel(e.channel)}{e.proxy_port&&t(" · вход SOCKS: {0}",e.proxy_port)}</p>
        <details><summary>{t("Источник и подробности")}</summary>
          <p>{identity(e.identity)}{e.pid!==null?` · PID ${e.pid}`:""}{e.uid!==null?` · UID ${e.uid}`:""}</p>
          <p>{t("Правило: {0}",e.rule?.id==="hidden"?t("Скрыто"):e.rule?.id==="vpn_allowed_apps"?t("VPN выбранных приложений"):e.rule?`${e.rule.id} ${e.rule.label}`:t("Неизвестно"))}</p>
          {e.route.length>0&&<p>{t("Маршрут сеанса: {0}",e.route.join(" → "))}</p>}
          {e.name&&<p>{nameSource(e.name.source,e.name.ambiguous)} · {e.name.names.join(", ")}</p>}
          {e.requested_destination&&<p>{t("Исходное назначение: {0}",e.requested_destination)}</p>}
          {e.error&&<p className="connectionError">{e.error}</p>}
          {e.failure_stage&&<p>{e.failure_stage==="open"?t("Ошибка до открытия соединения"):t("Ошибка при передаче")}</p>}
        </details>
      </li>)}</ol>}
      <p className="fieldNote">{t("Перехватчик подтверждает процесс и вход в прокси; только движок подтверждает выбранный SSH. Без общего идентификатора это отдельные наблюдения.")}</p>
    </>}
  </details>;
}
