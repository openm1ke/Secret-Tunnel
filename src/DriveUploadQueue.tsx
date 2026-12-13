import { useEffect, useRef, useState } from "react";
import { invoke } from "@tauri-apps/api/core";
import { t } from "./i18n";
import { formatFileBytes } from "./components";

type Queue = {entries:{name:string;directory:boolean;bytes:number;state:string}[];completed:number;count:number;total_bytes:number;completed_bytes:number};
type Progress = {busy:boolean;done:number;total:number;queue?:{completed:number;count:number;name:string;completed_bytes:number;total_bytes:number}|null};
type Run = (label:string, task:()=>Promise<void>)=>Promise<void>;
export function useDriveQueue(serverId:string, ready:boolean, run:Run, changed:()=>void, notify:(message:string)=>void) {
  const [queue,setQueue]=useState<Queue|null>(null);
  const [progress,setProgress]=useState<Progress|null>(null);
  const [sending,setSending]=useState(false);
  const [confirmClear,setConfirmClear]=useState(false);
  const pause=useRef(false);
  const mounted=useRef(true);
  useEffect(()=>{mounted.current=true;return()=>{mounted.current=false}},[]);
  async function load() {
    if (!ready) return;
    const value=await invoke<Queue|null>("drive_batch",{serverId,action:{op:"status"}});
    if (mounted.current) setQueue(value);
  }
  useEffect(()=>{if(ready)void load().catch(()=>{});else setQueue(null)},[serverId,ready]);
  useEffect(()=>{
    if(!sending)return;
    let current=true;
    async function poll(){
      try {const value=await invoke<Progress>("drive_batch_progress",{cancel:false});if(current)setProgress(value);}
      finally {if(current)timer=setTimeout(()=>void poll(),500)}
    }
    let timer:ReturnType<typeof setTimeout>;
    void poll().catch(()=>{});
    return()=>{current=false;clearTimeout(timer)};
  },[sending]);
  async function start(){
    pause.current=false;setSending(true);setProgress(null);
    try {await invoke("drive_batch",{serverId,action:{op:"run"}});notify(pause.current?t("Очередь приостановлена."):t("Пачка загружена. Обновляем Drive."));}
    catch(error){if(!pause.current)throw error}
    finally {setSending(false);setProgress(null);await load();changed()}
  }
  function enqueue(op:"files"|"folder"|"paths",folder:string|null,paths?:string[]) {
    void run(t("Подготавливаем очередь…"),async()=>{
      const value=await invoke<Queue|null>("drive_batch",{serverId,action:{op,folder,...(paths?{paths}: {})}});
      if(!value)return;
      setQueue(value);
      await start();
    });
  }
  const panel=queue||sending?<section className="driveQueue" aria-label={t("Очередь загрузки")}>
    <h3>{t("Очередь загрузки")}</h3>
    <p role="status">{t("Завершено {0} из {1}",progress?.queue?.completed??queue?.completed??0,progress?.queue?.count??queue?.count??0)}</p>
    {progress?.queue?.name&&<p>{progress.queue.name}</p>}
    {!!progress?.total&&<><progress max={progress.total} value={progress.done}/><small>{formatFileBytes(progress.done)} / {formatFileBytes(progress.total)}</small></>}
    <div className="filesActions">
      {sending?<button onClick={()=>{pause.current=true;void invoke("drive_batch_progress",{cancel:true})}}>{t("Пауза")}</button>:<>
        <button onClick={()=>void run(t("Отправка в Drive…"),start)}>{t("Продолжить очередь")}</button>
        <button onClick={()=>setConfirmClear(true)}>{t("Удалить очередь")}</button>
      </>}
    </div>
    {confirmClear&&<div role="alert">
      <p>{t("Удалить очередь и незавершённую отправку? Уже загруженные файлы сохранятся.")}</p>
      <button onClick={()=>setConfirmClear(false)}>{t("Отмена")}</button>
      <button onClick={()=>{setConfirmClear(false);void run(t("Отменяем отправку…"),async()=>{
        await invoke("drive_batch",{serverId,action:{op:"discard"}});await load();changed();
      })}}>{t("Подтвердить удаление очереди")}</button>
    </div>}
    {!!queue&&<details><summary>{t("Файлы в очереди · {0}",queue.count)}</summary>
      <ul className="driveQueueRows">{queue.entries.map((entry,i)=><li key={i}><span>{entry.directory?"📁 ":""}{entry.name}</span><small>{i<(progress?.queue?.completed??queue.completed)?t("Готово"):t("В очереди")} · {formatFileBytes(entry.bytes)}</small></li>)}</ul>
    </details>}
  </section>:null;
  return {enqueue,panel,pending:!!queue,sending};
}
