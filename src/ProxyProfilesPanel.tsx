import { Plus, Save, Star, Trash2 } from "lucide-react";
import { t } from "./i18n";
import { AppConfig, BusyAction, emptyProxy } from "./appModel";
import { SettingLabel } from "./SettingsFields";
import type { ProfileEditors } from "./hooks/useProfileEditors";

type Props = { config: AppConfig; editor: ProfileEditors; busy: BusyAction; sessionActive: boolean };

export default function ProxyProfilesPanel({ config, editor, busy, sessionActive }: Props) {
  const proxyDraft = editor.proxy.value;
  const openProxyDraft = editor.proxy.open;
  const { updateProxy } = editor;
  return (
    <div className="split">
      <section className="panel listPanel">
        <header className="panelHead">
          <h2>{t("Локальные прокси")}</h2>
          <button className="ghost" onClick={() => openProxyDraft(emptyProxy, true)}><Plus size={15} />{t("Добавить")}</button>
        </header>
        <p className="panelIntro">{t("SOCKS5-адрес на этом компьютере. Его можно указать в браузере или программе, а перехват приложений использует его сам.")}</p>
        <div className="profileList" role="listbox" aria-label={t("Локальные прокси")}>
          {config.proxies.map((proxy) => (
            <button key={proxy.id} role="option" aria-selected={proxy.id === proxyDraft.id}
              className={`profileItem${proxy.id === proxyDraft.id ? " editing" : ""}`}
              onClick={() => openProxyDraft(proxy)}>
              <span className="profileName">{proxy.name}{proxy.id === config.selected_proxy_id && <em className="activeBadge"><Star size={11} />{t("для подключения")}</em>}</span>
              <span className="profileMeta mono">{proxy.host}:{proxy.port}</span>
            </button>
          ))}
        </div>
      </section>
      <section className="panel">
        <header className="panelHead">
          <h2>{proxyDraft.name || t("Новый прокси")}</h2>
          {proxyDraft.id && proxyDraft.id === config.selected_proxy_id ? <span className="chip good">{t("Используется для подключения")}</span>
            : proxyDraft.id && config.proxies.some((proxy) => proxy.id === proxyDraft.id) ? (
              <button className="ghost" disabled={busy !== null || sessionActive} onClick={editor.selectProxy}>
                <Star size={15} />{t("Использовать для подключения")}</button>) : null}
        </header>
        <div className="formGrid">
          <label><span>{t("Название")}</span><input value={proxyDraft.name} onChange={(event) => updateProxy("name", event.target.value)} placeholder="Local 1080" /></label>
          <label><span>ID</span><input value={proxyDraft.id} onChange={(event) => updateProxy("id", event.target.value)} placeholder="local-1080" /></label>
          <label>
            <SettingLabel hint={t("127.0.0.1 — прокси доступен только этому компьютеру. Другой адрес откроет его для сети, без пароля это небезопасно.")}>{t("Адрес")}</SettingLabel>
            <input value={proxyDraft.host} disabled={sessionActive} onChange={(event) => updateProxy("host", event.target.value)} placeholder="127.0.0.1" />
          </label>
          <label><span>{t("Порт")}</span><input type="number" disabled={sessionActive} value={proxyDraft.port} onChange={(event) => updateProxy("port", Number(event.target.value))} /></label>
        </div>
        <div className="actions">
          <button className="primary" disabled={busy !== null || sessionActive || !proxyDraft.id} onClick={editor.saveProxy}><Save size={15} />{t("Сохранить")}</button>
          <button className="quietDanger" disabled={busy !== null || !proxyDraft.id || sessionActive} onClick={editor.deleteProxy}><Trash2 size={15} />{t("Удалить")}</button>
        </div>
      </section>
    </div>
  );
}
