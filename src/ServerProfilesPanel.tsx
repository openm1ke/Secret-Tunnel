import { useRef } from "react";
import ProfileList from "./ProfileList";
import { MonitorSmartphone, Import, Route, Share2, WandSparkles, Check, Copy, Eye, EyeOff, FolderOpen, Plus, Save, Star, Terminal, Trash2 } from "lucide-react";
import { t, translateMessage, formatLocale } from "./i18n";
import { AppConfig, BusyAction, emptyServer, maskValue, serverChain } from "./appModel";
import { maskAddresses, RouteRibbon } from "./components";
import { SettingLabel } from "./SettingsFields";
import type { ProfileEditors } from "./hooks/useProfileEditors";
import SSHKeyUnlock from "./SSHKeyUnlock";

type Props = { config: AppConfig; editor: ProfileEditors; busy: BusyAction; sessionActive: boolean;
  showSensitive: boolean; copiedField: string | null; onCopy: (value: string) => Promise<void>;
  onSetup: () => void; onTransfer: (id: string | null) => void };

export default function ServerProfilesPanel({ config, editor, busy, sessionActive, showSensitive, copiedField, onCopy, onSetup, onTransfer }: Props) {
  const devices = useRef<HTMLDialogElement>(null);
  const nameInput = useRef<HTMLInputElement>(null);
  const serverDraft = editor.server.value;
  const route = serverChain(serverDraft, config.servers)?.filter(Boolean);
  const existing = config.servers.some(server => server.id === serverDraft.id);
  const { updateServer, choosePrivateKey, checksAgent, checkingServer, serverCheck, showServerHost, setShowServerHost } = editor;
  return (
    <div className="split serverProfiles">
      <section className="panel listPanel">
        <header className="panelHead">
          <h2>{t("Подключения")}</h2>
          <button className="ghost" onClick={() => { editor.server.open(emptyServer, true); nameInput.current?.focus(); }}>
            <Plus size={16}/>{t("Добавить")}
          </button>
        </header>
        <ProfileList items={config.servers} label={t("SSH-серверы")} editing={serverDraft.id}
          selected={config.selected_server_id} onOpen={editor.server.open}>
          {server => {
            const path = serverChain(server, config.servers);
            return <>
              <span className="profileMeta">{server.user}@{showSensitive ? server.host : maskValue(server.host)}:{server.port}</span>
              {path && path.length > 1 && <span className="profileMeta">{t("через ")}{path.slice(0, -1).join(" → ")}</span>}
            </>;
          }}
        </ProfileList>
        {!config.servers.length && <p className="emptyHint">{t("Серверов пока нет. Нажмите «Добавить» и укажите адрес, пользователя и ключ SSH.")}</p>}
        <dialog ref={devices} className="confirmationDialog appDetails" aria-labelledby="devices-heading">
          <h2 id="devices-heading">{t("Мои устройства")}</h2>
          <strong>{t("Этот компьютер")}</strong>
          {config.servers.length ? <ul>{config.servers.map(server => <li key={server.id}>
            {server.name} · {server.key_path ? t("Указан путь к ключу") : t("Добавьте SSH-ключ")}
          </li>)}</ul> : <p>{t("На этом устройстве пока нет настроенных серверов.")}</p>}
          <p>{t("Здесь видны только местные профили. Чтобы отзывать доступ по отдельности, создайте на каждом устройстве свой ключ через мастер с паролем сервера.")}</p>
          <p className="fieldNote">{t("Импорт профиля копирует ключ. Отзыв общего ключа затронет все его копии.")}</p>
          <div><button onClick={() => devices.current?.close()}>{t("Закрыть")}</button>
            <button className="primary" onClick={() => { devices.current?.close(); onSetup(); }}>{t("Мастер настройки")}</button>
          </div>
        </dialog>
        <div className="profileTools">
          <button className="ghost" onClick={() => devices.current?.showModal()}><MonitorSmartphone size={16}/>{t("Мои устройства")}</button>
          <button className="ghost" onClick={onSetup}><WandSparkles size={16}/>{t("Мастер настройки")}</button>
          <button className="ghost" onClick={() => onTransfer(null)}><Import size={16}/>{t("Импортировать")}</button>
        </div>
      </section>

      <section className="panel serverEditor">
        <header className="panelHead">
          <h2 title={serverDraft.name}>{serverDraft.name || t("Новый сервер")}</h2>
          {serverDraft.id && serverDraft.id === config.selected_server_id ? <span className="profileChosen"><Star size={14} fill="currentColor"/>{t("Используется для подключения")}</span>
            : existing ? (
              <button className="ghost" disabled={busy !== null || sessionActive} onClick={editor.selectServer}>
                <Star size={15} />{t("Использовать для подключения")}</button>) : null}
        </header>
        <div className="formGrid">
          <label className="serverName"><span>{t("Название")}</span><input ref={nameInput} value={serverDraft.name} onChange={(event) => updateServer("name", event.target.value)} placeholder={t("Франция")} /></label>
          <label className="serverUser"><span>{t("Пользователь")}</span><input value={serverDraft.user} onChange={(event) => updateServer("user", event.target.value)} placeholder="user" /></label>
          <label className="serverHost">
            <span>{t("Адрес сервера")}</span>
            <div className="secretField">
              <input type={showServerHost ? "text" : "password"} value={serverDraft.host} onChange={(event) => updateServer("host", event.target.value)} placeholder="example.com" />
              <button type="button" className="iconButton" title={showServerHost ? t("Скрыть адрес") : t("Показать адрес")} aria-label={showServerHost ? t("Скрыть адрес") : t("Показать адрес")} onClick={() => setShowServerHost((value) => !value)}>
                {showServerHost ? <EyeOff size={16} /> : <Eye size={16} />}
              </button>
              <button type="button" className="iconButton" title={t("Скопировать адрес")} aria-label={t("Скопировать адрес")} disabled={!serverDraft.host} onClick={() => onCopy(serverDraft.host)}>
                {copiedField === "server-host" ? <Check size={16} /> : <Copy size={16} />}
              </button>
            </div>
          </label>
          <label><span>{t("Порт SSH")}</span><input type="number" value={serverDraft.port} onChange={(event) => updateServer("port", Number(event.target.value))} /></label>
          <label className="serverJump">
            <span>{t("Подключаться через")}</span>
            <select value={serverDraft.jump_server_id ?? ""} onChange={(event) => updateServer("jump_server_id", event.target.value || null)}>
              <option value="">{t("Напрямую")}</option>
              {config.servers.filter((server) => server.id !== serverDraft.id).map((server) => <option key={server.id} value={server.id}>{server.name}</option>)}
            </select>
          </label>
          <div className="serverPath" title={route?.join(" → ")}>
            <Route size={16} aria-hidden="true"/>
            {!route ? t("Проверьте цепочку SSH") : !route.length ? t("Новый сервер")
              : <RouteRibbon state="down" nodes={route.map((label, index) => ({
                label, kind: index === route.length - 1 ? "exit" : "hop",
              }))}/>}
          </div>
          {serverDraft.jump_server_id && <p className="wide fieldNote">{t("Агент нужен только на последнем сервере.")}</p>}
          <label className="wide">
            <span>{t("Приватный ключ SSH")}</span>
            <div className="fileField">
              <input value={serverDraft.key_path} onChange={(event) => updateServer("key_path", event.target.value)} placeholder="~/.ssh/id_ed25519" />
              <button type="button" className="iconButton" title={t("Выбрать файл ключа")} aria-label={t("Выбрать файл ключа")} onClick={choosePrivateKey}><FolderOpen size={16} /></button>
            </div>
          </label>
          <SSHKeyUnlock
            key={JSON.stringify([serverDraft.id, serverDraft.key_path])} path={serverDraft.key_path} />
        </div>
        <details className="advanced">
          <summary>{t("Дополнительно — ID, проверка ключа хоста")}</summary>
          <div className="formGrid">
            <label><span>ID</span><input value={serverDraft.id} onChange={(event) => updateServer("id", event.target.value)} placeholder="fr" /></label>
            <label>
              <SettingLabel hint={t("yes — подключаться только к серверу из known_hosts; accept-new — один раз запомнить новый ключ хоста; no — не проверять (небезопасно).")}>{t("Проверка ключа хоста")}</SettingLabel>
              <select value={serverDraft.strict_host_key_checking} onChange={(event) => updateServer("strict_host_key_checking", event.target.value)}>
                <option value="yes">{t("Строго (yes)")}</option>
                <option value="accept-new">{t("Запомнить новый (accept-new)")}</option>
                <option value="no">{t("Не проверять (no)")}</option>
              </select>
            </label>
          </div>
        </details>
        <div className="actions">
          <span className="draftStatus" role="status">{busy === "save" ? t("Сохраняем…") : busy === "delete" ? t("Удаляем…") :
            editor.server.dirty ? t("Есть несохранённые изменения") : existing ? t("Сохранено") : ""}</span>
          <button className="primary" disabled={busy !== null || !serverDraft.id} onClick={editor.saveServer}><Save size={15} />{t("Сохранить")}</button>
          <button disabled={checkingServer || busy !== null || !serverDraft.id} onClick={editor.checkServer}>
            <Terminal size={15} />
            {checkingServer && serverCheck?.id === serverDraft.id ? t("Проверяем…") : checksAgent(serverDraft) ? t("Проверить SSH и агент") : t("Проверить SSH")}
          </button>
          {existing && <>
            <button className="iconButton" title={t("Поделиться")} aria-label={t("Поделиться")} onClick={() => onTransfer(serverDraft.id)}><Share2 size={16}/></button>
            <button className="iconButton quietDanger" title={t("Удалить")} aria-label={t("Удалить")} disabled={busy !== null || sessionActive} onClick={editor.deleteServer}><Trash2 size={16}/></button>
          </>}
        </div>
        {serverCheck && serverCheck?.id === serverDraft.id && (
          <div className={`checkResult ${serverCheck.state}`} role={serverCheck.state === "error" ? "alert" : "status"}>
            <strong>{serverCheck.state === "running" ? t("Проверяем…") : serverCheck.state === "ok" ? t("Проверка пройдена") : t("Проверка не прошла")}</strong>
            <span>{translateMessage(showSensitive || showServerHost ? serverCheck.text : maskAddresses(serverCheck.text))}</span>
            {serverCheck.state !== "running" && <small>{new Date(serverCheck.at * 1000).toLocaleTimeString(formatLocale())} {t(" · подробности в журнале")}</small>}
          </div>
        )}
      </section>
    </div>
  );
}
