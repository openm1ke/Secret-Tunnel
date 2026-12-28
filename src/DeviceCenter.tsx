import { useEffect, useState } from "react";
import { invoke } from "@tauri-apps/api/core";
import { ChevronRight, MonitorSmartphone, RefreshCw } from "lucide-react";
import { serverChain, type ServerProfile } from "./appModel";
import { t } from "./i18n";
import type { Registry } from "./DevicesDialog";

type Entry = {
  profile: ServerProfile;
  route: string;
  grant: Registry["devices"][number];
  online?: boolean | null;
  manageable: boolean;
  installation?: string;
};

const aliasKey = (id: string) => "device-card." + id;
function status({ grant, online }: Entry) {
  const expiry = grant.setup_until ?? grant.expires;
  if (expiry != null) return expiry * 1000 <= Date.now() ? t("Срок истёк") : t("Ожидает подключения");
  if (grant.policy?.paused) return t("Доступ приостановлен");
  return online == null ? t("Доступ выдан") : online ? t("Подключено") : t("Нет активных сеансов");
}

function permissions({ grant }: Entry) {
  if (grant.relay) return t("Только пересылка");
  const role = grant.policy?.role;
  return [role === "master" ? t("Мастер") : role === "manager" ? t("Организатор") : t("Участник"),
    grant.access.tunnel && t("Туннель"), grant.access.files && t("Файлы")].filter(Boolean).join(" · ");
}

export default function DeviceCenter({ servers, open }: {
  servers: ServerProfile[];
  open: (server: string, grant: string) => void;
}) {
  const [snapshot, setSnapshot] = useState<{rows:Entry[]; failed:string[]}>();
  const [sources, refresh] = useState(() => [...servers]);
  const [aliases, setAliases] = useState(new Map<string,string>());
  const [editing, edit] = useState("");
  const [draft, change] = useState("");
  const [error, fail] = useState(false);

  useEffect(() => {
    let cancelled = false;
    const queue = sources.filter(s => s.host);
    const rows: Entry[] = [], failed: string[] = [];
    async function read() {
      while (!cancelled && queue.length) {
        const profile = queue.shift()!;
        const route = serverChain(profile,sources)?.join(" → ") || profile.name;
        try {
          const registry = await invoke<Registry>("device_access", {serverId:profile.id,request:{op:"list"}});
          for (const grant of registry.devices) {
            const state = registry.dashboard?.states[grant.id];
            rows.push({profile, route, grant, online:state?.online,installation:state?.installation,manageable:!!state?.manageable});
          }
        } catch { failed.push(route); }
      }
    }
    void Promise.resolve().then(() => Promise.all([read(),read(),read()])).then(() => {
      if (cancelled) return;
      rows.sort((a,b) => Number(!!a.grant.relay)-Number(!!b.grant.relay) || a.route.localeCompare(b.route));
      const saved = new Map<string,string>();
      try {
        for (const {grant} of rows) {
          const alias = localStorage.getItem(aliasKey(grant.id));
          if (alias) saved.set(grant.id,alias);
        }
      } catch { fail(true); }
      setAliases(saved);
      const account = (profile:ServerProfile, id:string) =>
        JSON.stringify([profile.host_key_sha256,profile.host,profile.port,profile.user,id]);
      const byAccount = new Map(rows.map(row=>[account(row.profile,row.grant.id),row]));
      const profiles = new Map(sources.map(s=>[s.id,s]));
      function score(row:Entry) {
        let value = row.manageable ? 10 : 0;
        let to = row.profile;
        for (let depth=0;depth<3 && to.jump_server_id;depth++) {
          const from = profiles.get(to.jump_server_id);
          if (!from) break;
          const target = byAccount.get(account(from,row.grant.id))?.grant.relay;
          value += target && target.host===to.host && target.port===to.port ? 99 : -1;
          to = from;
        }
        return value;
      }
      for (const row of rows) {
        const key = account(row.profile,row.grant.id);
        if (score(row)>score(byAccount.get(key)!)) byAccount.set(key,row);
      }
      setSnapshot({rows:[...byAccount.values()],failed});
    });
    return () => { cancelled = true; };
  }, [sources]);

  function save(name: string) {
    try {
      if (name) localStorage.setItem(aliasKey(editing),name);
      else localStorage.removeItem(aliasKey(editing));
      setAliases(new Map(aliases).set(editing,name));
      edit(""); fail(false);
    } catch { fail(true); }
  }
  if (!snapshot) return <p role="status">{t("Проверяем доступы на серверах…")}</p>;
  // Only an exit contributes an installation key. Relays follow their grant ID.
  const links = new Map<string, string | null>();
  for (const {grant, installation} of snapshot.rows) {
    if (grant.relay || !installation || !/^[A-Za-z0-9+/]{43}=$/.test(installation)) continue;
    links.set(grant.id, links.has(grant.id) && links.get(grant.id) !== installation ? null : installation);
  }
  const cards = new Map<string,Map<string,Entry[]>>();
  for (const entry of snapshot.rows) {
    const id = entry.grant.id;
    const key = links.get(id) ? "installation:"+links.get(id) : aliases.get(id) ? "alias:"+aliases.get(id) : "id:"+id;
    const card = cards.get(key) ?? new Map<string,Entry[]>();
    card.set(id,[...(card.get(id) ?? []),entry]);
    cards.set(key,card);
  }
  return <section className="deviceCenter">
    <div className="grantFooter">
      <button onClick={() => {setSnapshot(undefined);edit("");refresh([...servers]);}}>
        <RefreshCw size={15}/> {t("Обновить список")}
      </button>
    </div>
    <p className="fieldNote">{t("Показаны управляемые доступы. Статус на момент обновления.")}</p>
    {snapshot.failed.map((route,i) => <p role="status" key={i}>{t("Не удалось проверить · {0}",route)}</p>)}
    {error && <p role="alert">{t("Не удалось сохранить имя карточки")}</p>}
    {!cards.size && !snapshot.failed.length && <p>{t("Приглашённых устройств пока нет.")}</p>}
    {[...cards].map(([key,grants]) => {
      const first = [...grants.values()][0][0].grant;
      return <details key={key} className="deviceCard">
        <summary><MonitorSmartphone size={20}/><span className="grantSummary">
          <strong>{aliases.get(first.id) || first.access.name}</strong>
          <small>{t("Доступов · {0}",grants.size)} · {first.policy?.hardware || first.id.slice(0,8)}</small>
        </span><ChevronRight size={16}/></summary>
        {[...grants].map(([id,entries]) => <section key={id}>
          <strong>{entries[0].grant.access.name} · {id.slice(0,8)}</strong>
          {entries.map(entry => <article key={entry.profile.id}>
            <span className="grantSummary"><strong>{entry.route}</strong>
              <small>{permissions(entry)}</small><span>{status(entry)}</span></span>
            <button onClick={() => open(entry.profile.id,id)}>{t("Управлять доступом")}</button>
          </article>)}
          {links.get(id) ? null : editing === id ? <>
            <p className="fieldNote">{t("Задайте одинаковое имя карточки для доступов одного устройства. Группировка хранится только здесь и не меняет права.")}</p>
            <label>{t("Имя карточки")}<input autoFocus value={draft} maxLength={40} onChange={e=>change(e.target.value)}/></label>
            <div className="grantFooter">
              {[...new Set([...aliases].filter(([grant])=>!links.get(grant)).map(([,name])=>name))].filter(a=>a && a!==aliases.get(id)).map(a=>
                <button key={a} onClick={()=>save(a)}>{t("В карточку · {0}",a)}</button>)}
              <button onClick={()=>edit("")}>{t("Назад")}</button>
              {aliases.get(id) && <button onClick={()=>save("")}>{t("Отделить доступ")}</button>}
              <button className="primary" disabled={!/^[\p{L}\p{N} ._()-]{1,40}$/u.test(draft.trim())} onClick={()=>save(draft.trim())}>{t("Сохранить")}</button>
            </div>
          </> : <button onClick={()=>{edit(id);change(aliases.get(id)||"");}}>{t("Объединить доступы")}</button>}
        </section>)}
      </details>;
    })}
  </section>;
}
