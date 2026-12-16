import { Check, Copy, Eye, EyeOff, FolderOpen, Plus, Save, Star, Terminal, Trash2 } from "lucide-react";
import { t, translateMessage, formatLocale } from "./i18n";
import { AppConfig, BusyAction, emptyServer, maskValue, serverChain } from "./appModel";
import { maskAddresses } from "./components";
import { SettingLabel } from "./SettingsFields";
import type { ProfileEditors } from "./hooks/useProfileEditors";
import SSHKeyUnlock from "./SSHKeyUnlock";

type Props = { config: AppConfig; editor: ProfileEditors; busy: BusyAction; sessionActive: boolean;
  showSensitive: boolean; copiedField: string | null; onCopy: (value: string) => Promise<void>;
  onCatalog: () => void; onSetup: () => void; onTransfer: (id: string | null) => void };

export default function ServerProfilesPanel({ config, editor, busy, sessionActive, showSensitive, copiedField, onCopy, onCatalog, onSetup, onTransfer }: Props) {
  const serverDraft = editor.server.value;
  const openServerDraft = editor.server.open;
  const { updateServer, choosePrivateKey, checksAgent, checkingServer, serverCheck, showServerHost, setShowServerHost } = editor;
  return (
    <div className="split serverProfiles">
      <section className="panel listPanel">
        <header className="panelHead">
          <h2>{t("Серверы")}</h2>
          <button className="ghost" onClick={() => onCatalog()}>{t("Каталог серверов")}</button>
          <button className="ghost" onClick={() => onTransfer(null)}>{t("Импортировать")}</button>
          <button className="primary" onClick={() => onSetup()}>{t("Мастер настройки")}</button>
          <button className="ghost" onClick={() => openServerDraft(emptyServer, true)}><Plus size={15} />{t("Добавить")}</button>
        </header>
        <div className="profileList" role="listbox" aria-label={t("SSH-серверы")}>
          {config.servers.map((server) => {
            const route = serverChain(server, config.servers);
            const active = server.id === config.selected_server_id;
            return (
              <button key={server.id} role="option" aria-selected={server.id === serverDraft.id}
                className={`profileItem${server.id === serverDraft.id ? " editing" : ""}`}
                onClick={() => openServerDraft(server)}>
                <span className="profileName">{server.name}{active && <em className="activeBadge"><Star size={11} />{t("для подключения")}</em>}</span>
                <span className="profileMeta">{server.user}@{showSensitive ? server.host : maskValue(server.host)}:{server.port}</span>
                {route && route.length > 1 && <span className="profileMeta">{t("через ")}{route.slice(0, -1).join(" → ")}</span>}
              </button>
            );
          })}
          {!config.servers.length && <p className="emptyHint">{t("Серверов пока нет. Нажмите «Добавить» и укажите адрес, пользователя и ключ SSH.")}</p>}
        </div>
      </section>

      <section className="panel serverEditor">
        <header className="panelHead">
          <h2>{serverDraft.name || t("Новый сервер")}</h2>
          {serverDraft.id && serverDraft.id === config.selected_server_id ? <span className="chip good">{t("Используется для подключения")}</span>
            : serverDraft.id && config.servers.some((server) => server.id === serverDraft.id) ? (
              <button className="ghost" disabled={busy !== null || sessionActive} onClick={editor.selectServer}>
                <Star size={15} />{t("Использовать для подключения")}</button>) : null}
        </header>
        <div className="formGrid">
          <label><span>{t("Название")}</span><input value={serverDraft.name} onChange={(event) => updateServer("name", event.target.value)} placeholder={t("Франция")} /></label>
          <label>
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
          <label><span>{t("Пользователь")}</span><input value={serverDraft.user} onChange={(event) => updateServer("user", event.target.value)} placeholder="user" /></label>
          <label>
            <span>{t("Подключаться через")}</span>
            <select value={serverDraft.jump_server_id ?? ""} onChange={(event) => updateServer("jump_server_id", event.target.value || null)}>
              <option value="">{t("Напрямую")}</option>
              {config.servers.filter((server) => server.id !== serverDraft.id).map((server) => <option key={server.id} value={server.id}>{server.name}</option>)}
            </select>
          </label>
          <label><span>ID</span><input value={serverDraft.id} onChange={(event) => updateServer("id", event.target.value)} placeholder="fr" /></label>
          {serverDraft.jump_server_id && (
            <p className="wide fieldNote">{t("Маршрут: ")}{serverChain(serverDraft, config.servers)?.join(" → ") ?? t("проверьте цепочку SSH")}{t(". Агент нужен только на последнем сервере.")}</p>
          )}
          <label className="wide">
            <span>{t("Приватный ключ SSH")}</span>
            <div className="fileField">
              <input value={serverDraft.key_path} onChange={(event) => updateServer("key_path", event.target.value)} placeholder="~/.ssh/id_ed25519" />
              <button type="button" className="iconButton" title={t("Выбрать файл ключа")} aria-label={t("Выбрать файл ключа")} onClick={choosePrivateKey}><FolderOpen size={16} /></button>
            </div>
          </label>
          {(config.settings.ssh_engine === "embedded" || serverDraft.host_key_sha256) && <SSHKeyUnlock
            key={JSON.stringify([serverDraft.id, serverDraft.key_path])} path={serverDraft.key_path} />}
        </div>
        <details className="advanced">
          <summary>{t("Для опытных: проверка ключа хоста, таймауты")}</summary>
          <div className="formGrid">
            <label>
              <SettingLabel hint={t("yes — подключаться только к серверу из known_hosts; accept-new — один раз запомнить новый ключ хоста; no — не проверять (небезопасно).")}>{t("Проверка ключа хоста")}</SettingLabel>
              <select value={serverDraft.strict_host_key_checking} onChange={(event) => updateServer("strict_host_key_checking", event.target.value)}>
                <option value="yes">{t("Строго (yes)")}</option>
                <option value="accept-new">{t("Запомнить новый (accept-new)")}</option>
                <option value="no">{t("Не проверять (no)")}</option>
              </select>
            </label>
            <label><span>{t("Таймаут подключения, с")}</span><input type="number" min={1} max={120} value={serverDraft.connect_timeout} onChange={(event) => updateServer("connect_timeout", Number(event.target.value))} /></label>
            <label><span>{t("Проверка связи каждые, с")}</span><input type="number" min={1} max={300} value={serverDraft.server_alive_interval} onChange={(event) => updateServer("server_alive_interval", Number(event.target.value))} /></label>
            <label><span>{t("Пропусков до разрыва")}</span><input type="number" min={1} max={20} value={serverDraft.server_alive_count_max} onChange={(event) => updateServer("server_alive_count_max", Number(event.target.value))} /></label>
            <label className="checkboxLine wide"><input type="checkbox" checked={serverDraft.compression} onChange={(event) => updateServer("compression", event.target.checked)} />{t("Сжатие SSH (только для системного OpenSSH)")}</label>
          </div>
        </details>
        <div className="actions">
          <button className="primary" disabled={busy !== null || !serverDraft.id} onClick={editor.saveServer}><Save size={15} />{t("Сохранить")}</button>
          {config.servers.some(server => server.id === serverDraft.id) && <button onClick={() => onTransfer(serverDraft.id)}>{t("Поделиться")}</button>}
          <button disabled={checkingServer || busy !== null || !serverDraft.id} onClick={editor.checkServer}>
            <Terminal size={15} />
            {checkingServer && serverCheck?.id === serverDraft.id ? t("Проверяем…") : checksAgent(serverDraft) ? t("Проверить SSH и агент") : t("Проверить SSH")}
          </button>
          <button className="quietDanger" disabled={busy !== null || !serverDraft.id || sessionActive} onClick={editor.deleteServer}><Trash2 size={15} />{t("Удалить")}</button>
        </div>
        {serverCheck && serverCheck?.id === serverDraft.id && (
          <div className={`checkResult ${serverCheck.state}`} role={serverCheck.state === "error" ? "alert" : "status"}>
            <strong>{serverCheck.state === "running" ? t("Проверяем…") : serverCheck.state === "ok" ? t("Проверка пройдена") : t("Проверка не прошла")}</strong>
            <span>{translateMessage(showSensitive || showServerHost ? serverCheck.text : maskAddresses(serverCheck.text))}</span>
            {serverCheck.state !== "running" && <small>{new Date(serverCheck.at * 1000).toLocaleTimeString(formatLocale())} {t(" · подробности в журнале внизу")}</small>}
          </div>
        )}
      </section>
    </div>
  );
}
