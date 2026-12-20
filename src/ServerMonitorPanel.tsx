import { useEffect, useRef, useState } from "react";
import { invoke } from "@tauri-apps/api/core";
import { Activity, RefreshCcw } from "lucide-react";
import { t, formatLocale, translateMessage } from "./i18n";
import { formatFileBytes } from "./components";
import { formatDuration } from "./StatsPanel";

type Disk = {scope:string;total_bytes:number|null;free_bytes:number|null;total_inodes:number|null;free_inodes:number|null};
export type ServerSnapshot = {
  schema:number;sampled_at:number;request_ms:number;collection_ms:number;os:string|null;
  uptime_seconds:number|null;cpu_percent:number|null;cpu_count:number|null;load1:number|null;
  memory_total:number|null;memory_available:number|null;swap_total:number|null;swap_free:number|null;
  rx_bytes_per_second:number|null;tx_bytes_per_second:number|null;disks:Disk[];
  ssh:string;fail2ban:string;sshd_jail:string;banned:number|null;agent_version:string|null;
  updates:{status:string;available:number|null;security:number|null;cache_at:number|null;checked_at?:number|null};
};
const bytes=(v:number|null)=>v===null?t("Нет данных"):formatFileBytes(v);
const percent=(v:number|null)=>v===null?t("Нет данных"):v.toLocaleString(formatLocale(),{maximumFractionDigits:1})+"%";
function service(value:string) {
  switch(value) {
    case "active":return t("Работает");
    case "inactive":return t("Остановлена");
    case "failed":return t("Ошибка службы");
    case "not_installed":return t("Не установлена");
    case "activating":return t("Запускается");
    case "deactivating":return t("Останавливается");
    default:return t("Проверка недоступна");
  }
}
function Metric({label,value,hint,warning=false}:{label:string;value:string;hint?:string;warning?:boolean}) {
  return <section className={"serverMetric"+(warning?" serverMetricWarning":"")}>
    <h3>{label}</h3><strong>{value}</strong>{hint&&<p>{hint}</p>}
  </section>;
}
export default function ServerMonitorPanel({servers,defaultServer}:{servers:{id:string;name:string}[];defaultServer:string}) {
  const [server,setServer]=useState(()=>servers.some(s=>s.id===defaultServer)?defaultServer:servers[0]?.id??"");
  const [snapshot,setSnapshot]=useState<ServerSnapshot|null>(null);
  const [error,setError]=useState("");
  const [loading,setLoading]=useState(false);
  const [automatic,setAutomatic]=useState(false);
  const [received,setReceived]=useState(0);
  const [now,setNow]=useState(Date.now());
  const generation=useRef(0);
  const requestId=useRef("");
  const active=useRef(false);
  useEffect(()=>{
    generation.current++;active.current=false;setLoading(false);setSnapshot(null);setReceived(0);setError("");
    return()=>{
      generation.current++;
      if(requestId.current) void invoke("cancel_server_health",{requestId:requestId.current}).catch(()=>{});
      requestId.current="";
    };
  },[server]);
  useEffect(()=>{if(!servers.some(s=>s.id===server))setServer(servers[0]?.id??"")},[servers,server]);
  async function refresh(includeUpdates=false) {
    if(!server||active.current)return;
    const token=generation.current;
    active.current=true;setLoading(true);setError("");
    try {
      requestId.current=Array.from(crypto.getRandomValues(new Uint8Array(16)),b=>b.toString(16).padStart(2,"0")).join("");
      const result=await invoke<ServerSnapshot>("server_health",{serverId:server,includeUpdates,requestId:requestId.current});
      if(generation.current===token){
        setSnapshot(previous=>result.updates.status==="not_requested"&&previous?{...result,updates:previous.updates}:result);
        setReceived(Date.now());
      }
    } catch(e) {if(generation.current===token){setSnapshot(null);setReceived(0);setError(translateMessage(String(e)));}}
    finally {if(generation.current===token){requestId.current="";active.current=false;setLoading(false);}}
  }
  const refreshRef=useRef(refresh);refreshRef.current=refresh;
  useEffect(()=>{
    if(!automatic)return;
    void refreshRef.current();
    const timer=setInterval(()=>{if(!document.hidden)void refreshRef.current()},30000);
    return()=>clearInterval(timer);
  },[automatic,server]);
  useEffect(()=>{const timer=setInterval(()=>setNow(Date.now()),1000);return()=>clearInterval(timer)},[]);
  const stale=received>0&&now-received>75000;
  const root=snapshot?.disks.find(d=>d.scope==="root");
  return <section className="panel serverMonitor">
    <header className="panelHead"><div><h2><Activity size={21}/>{t("Монитор сервера")}</h2>
      <p className="panelIntro">{t("Ресурсы и службы выбранного сервера через проверенный SSH.")}</p></div>
      <label>{t("Сервер")}<select value={server} onChange={e=>setServer(e.target.value)}>
        {!servers.length&&<option value="">{t("Нет серверов")}</option>}
        {servers.map(s=><option key={s.id} value={s.id}>{s.name}</option>)}
      </select></label>
    </header>
    <div className="filesActions">
      <button className="primary" disabled={loading||!server} onClick={()=>void refresh()}><RefreshCcw size={15}/>{loading?t("Получаем состояние…"):t("Обновить состояние")}</button>
      <label className="serverMonitorAuto"><input type="checkbox" checked={automatic} onChange={e=>setAutomatic(e.target.checked)}/>{t("Обновлять каждые 30 с")}</label>
    </div>
    <p className="fieldNote">{t("Только чтение. Не меняем настройки, не используем sudo и не обновляем пакеты.")}</p>
    <p className="fieldNote">{t("Подлинность сервера проверяется по отпечатку в профиле или ранее сохранённой записи known_hosts. Ключ доступа для входа берётся из профиля.")}</p>
    {error&&<p className="filesError" role="alert">{error}</p>}
    {!snapshot&&!loading&&!error&&<p className="serverMonitorEmpty">{t("Выберите сервер и обновите состояние. Активный туннель не требуется.")}</p>}
    {snapshot&&<>
      <div className="serverSnapshotHead" role="status">
        <strong>{stale?t("Снимок устарел"):loading?t("Обновляем снимок…"):t("Снимок получен")}</strong>
        <span>{t("Получен {0} с назад",Math.max(0,Math.floor((now-received)/1000)))}</span>
        <span>{t("Запрос через SSH: {0} мс",snapshot.request_ms)}</span>
      </div>
      <p className="fieldNote">{snapshot.os??t("Система не определена")}{snapshot.uptime_seconds!==null&&<> · {t("Без перезагрузки: {0}",formatDuration(snapshot.uptime_seconds))}</>}</p>
      <div className={"serverMetrics"+(stale?" serverMetricsStale":"")}>
        <Metric label={t("Загрузка CPU")} value={percent(snapshot.cpu_percent)} warning={(snapshot.cpu_percent??0)>90}
          hint={snapshot.cpu_count===null?undefined:t("Логических CPU: {0}",snapshot.cpu_count)}/>
        <Metric label={t("Свободная память")} value={bytes(snapshot.memory_available)}
          hint={t("Всего: {0}",bytes(snapshot.memory_total))}/>
        <Metric label={t("Свободно на системном диске")} value={bytes(root?.free_bytes??null)}
          hint={t("Всего: {0}",bytes(root?.total_bytes??null))}
          warning={!!root?.total_bytes&&root.free_bytes!==null&&root.free_bytes/root.total_bytes<.1}/>
        <Metric label={t("Сеть сервера сейчас")} value={"↓ "+bytes(snapshot.rx_bytes_per_second)+"/"+t("с")+" · ↑ "+bytes(snapshot.tx_bytes_per_second)+"/"+t("с")}/>
      </div>
      <section className="serverServices" aria-label={t("Службы сервера")}>
        <h3>{t("Службы сервера")}</h3>
        <dl>
          <div><dt>SSH</dt><dd>{service(snapshot.ssh)}</dd></div>
          <div><dt>Secret Tunnel</dt><dd>{snapshot.agent_version?t("Агент {0}",snapshot.agent_version):t("Версия агента недоступна")}</dd></div>
          <div><dt>fail2ban</dt><dd>{service(snapshot.fail2ban)}</dd></div>
          <div><dt>{t("Блокировки в jail sshd")}</dt><dd>{snapshot.banned===null?t("Счётчик недоступен"):snapshot.banned}</dd></div>
        </dl>
        <p className="fieldNote">{t("Работающая служба не подтверждает безопасность её настроек. Счётчик fail2ban может требовать дополнительных прав.")}</p>
      </section>
      <section className="serverServices">
        <h3>{t("Обновления из кэша VPS")}</h3>
        <button disabled={loading} onClick={()=>void refresh(true)}>{t("Проверить локальный кэш обновлений")}</button>
        <p className="fieldNote">{t("Эта проверка тяжелее сбора ресурсов и запускается только вручную. Индекс из сети не обновляется.")}</p>
        {snapshot.updates.status==="cached"?<>
          <p>{t("Доступно пакетов: {0} · С пометкой security: {1}",snapshot.updates.available??"—",snapshot.updates.security??"—")}</p>
          <p className="fieldNote">{t("Возраст кэша надо учитывать. Ноль пакетов не подтверждает отсутствие уязвимостей.")}</p>
          {snapshot.updates.cache_at!==null&&<p className="fieldNote">{t("Самый старый индекс: {0}",new Date(snapshot.updates.cache_at*1000).toLocaleString(formatLocale()))}</p>}
        </>:<p>{snapshot.updates.status==="not_requested"?t("Кэш обновлений ещё не проверялся."):t("Кэш обновлений недоступен. Поддерживается локальный индекс APT.")}</p>}
        {snapshot.updates.checked_at&&<p className="fieldNote">{t("Проверка кэша: {0}",new Date(snapshot.updates.checked_at*1000).toLocaleString(formatLocale()))}</p>}
      </section>
      <details className="serverServices"><summary>{t("Подробности измерения")}</summary>
        <p>{t("Счётчики относятся к ресурсам, видимым серверу. Лимиты контейнера могут отличаться.")}</p>
        <p>{t("Сеть — сумма интерфейсов без loopback, не тест пропускной способности. Виртуальные интерфейсы могут учитывать один поток повторно.")}</p>
        <p>{t("Время запроса включает SSH-вход и сбор счётчиков, это не ping.")}</p>
        <dl><div><dt>{t("Сбор на сервере")}</dt><dd>{snapshot.collection_ms} {t("мс")}</dd></div>
          <div><dt>{t("Свободный swap")}</dt><dd>{bytes(snapshot.swap_free)} / {bytes(snapshot.swap_total)}</dd></div>
          <div><dt>{t("Load average за минуту")}</dt><dd>{snapshot.load1??"—"}</dd></div>
          {snapshot.disks.map(d=><div key={d.scope}><dt>{d.scope==="root"?t("Диск /"):t("Домашний диск")}</dt><dd>{bytes(d.free_bytes)} · {t("Свободных inode: {0}",d.free_inodes??"—")}</dd></div>)}
        </dl>
      </details>
    </>}
  </section>;
}

