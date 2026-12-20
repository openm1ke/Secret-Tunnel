import { useState } from "react";
import { invoke } from "@tauri-apps/api/core";
import { Check, Copy, Eye, EyeOff, Globe, Laptop, Palette, RefreshCcw, Save, Shield, Waypoints } from "lucide-react";
import { AppSettings, SshTuning, balancedTcpBudget, voiceTcpBudget, defaultSshTuning, selectedServer } from "./appModel";
import DnsSettings, { DnsSupportCheck, validDnsPolicy, windowsSystemDnsStatus } from "./DnsSettings";
import { SettingLabel, UdpWindowField } from "./SettingsFields";
import type { useDesktopState } from "./hooks/useDesktopState";
import { t, useLanguage } from "./i18n";

export type Appearance = "system" | "light" | "dark";
export type Accent = "blue" | "graphite" | "warm";

export default function SettingsPanel({ desktop, appearance, setAppearance, accent, setAccent, copiedToken, copyToken }: {
  desktop: ReturnType<typeof useDesktopState>; appearance: Appearance; setAppearance: (theme: Appearance) => void;
  accent: Accent; setAccent: (accent: Accent) => void; copiedToken: boolean; copyToken: () => void;
}) {
  const { config, settings: settingsEditor, settingsDraft, redirect, fresh, busy, runAction, persistSettings, updateSettings } = desktop;
  const [language, changeLanguage] = useLanguage();
  const [showIpinfoToken, setShowIpinfoToken] = useState(false);
  const isMac = redirect.platform === "macos";
  const redirectSupported = isMac || redirect.platform === "windows";
  const windowsRouteMode = settingsDraft.windows_route_mode ?? "selected";
  const embeddedForProfile = settingsDraft.ssh_engine === "embedded" || Boolean(selectedServer(config).jump_server_id);
  const callPriority = settingsDraft.ssh_tuning?.tcp_interactive_bytes;
  const valid = validDnsPolicy(settingsDraft.dns);

  return <section className="panel settingsPanel">
    <div className="settingsColumns">
      <div className="settingsColumn">
        <fieldset>
          <legend><Waypoints size={17}/>{t("Подключение")}</legend>
          <label>
            <SettingLabel hint={t("Встроенный SSH работает внутри приложения, передаёт TCP и UDP и умеет цепочки серверов. Системный OpenSSH использует ssh из системы и передаёт только TCP.")}>{t("Движок SSH")}</SettingLabel>
            <select value={settingsDraft.ssh_engine} onChange={(event) => updateSettings("ssh_engine", event.target.value)}>
              <option value="embedded">{t("Встроенный SSH — TCP и UDP (рекомендуется)")}</option>
              <option value="system">{t("Системный OpenSSH — только TCP")}</option>
            </select>
          </label>
          {isMac && <label className="checkboxLine"><input type="checkbox" checked={settingsDraft.bypass_vpn_for_ssh ?? true} onChange={(event) => updateSettings("bypass_vpn_for_ssh", event.target.checked)} />
            <SettingLabel hint={t("SSH-соединение к серверу идёт напрямую через Wi-Fi или Ethernet, даже если включён другой VPN (Clash, v2RayTun). Иначе туннель окажется внутри чужого VPN: двойное шифрование и ниже скорость. Выключите, если сервер доступен только через тот VPN.")}>{t("SSH мимо других VPN")}</SettingLabel></label>}
          <label className="checkboxLine"><input type="checkbox" checked={settingsDraft.start_tunnel_on_launch} onChange={(event) => updateSettings("start_tunnel_on_launch", event.target.checked)} />
            <SettingLabel hint={t("При открытии приложения сразу подключает выбранный сервер. Включайте, когда туннель уже проверен.")}>{t("Подключаться при запуске приложения")}</SettingLabel></label>
          <label className="checkboxLine"><input type="checkbox" checked={settingsDraft.verify_proxy_on_start} onChange={(event) => updateSettings("verify_proxy_on_start", event.target.checked)} />
            <SettingLabel hint={t("Проверяет TCP, UDP, DNS и IPv6 через локальный SOCKS. Результаты видны в разделе «Диагностика».")}>{t("Проверять прокси после подключения")}</SettingLabel></label>
          <label className="checkboxLine"><input type="checkbox" checked={settingsDraft.auto_reconnect} onChange={(event) => updateSettings("auto_reconnect", event.target.checked)} />
            <SettingLabel hint={t("Если соединение оборвалось, приложение подключится снова с выбранным сервером и прокси.")}>{t("Переподключаться автоматически")}</SettingLabel></label>
          <label className="inlineNumber">
            <span>{t("Пауза перед переподключением, с")}</span>
            <input type="number" min={1} max={120} value={settingsDraft.reconnect_delay_seconds} onChange={(event) => updateSettings("reconnect_delay_seconds", Number(event.target.value))} />
          </label>
          <label>
            <span>{t("Резервный маршрут")}</span>
            <select value={settingsDraft.backup_server_id||""} onChange={event=>settingsEditor.update(current=>({...current,backup_server_id:event.target.value||null,...(event.target.value?{ssh_engine:"embedded"}:{})}))}>
              <option value="">{t("Выключен")}</option>
              {config.servers.map(server=><option key={server.id} value={server.id} disabled={server.id===config.selected_server_id}>{server.name}</option>)}
            </select>
          </label>
          <details className="settingHelp">
            <summary>{t("Когда включится резервный маршрут")}</summary>
            <p className="fieldNote">{t("Резервные маршруты используют встроенный SSH для TCP и UDP.")}</p>
            <p className="fieldNote">{t("После двух сетевых сбоев попробуем резервный сервер и его цепочку. Проверяем TCP и UDP через туннель. Между переключениями — минимум 30 с. Чтобы вернуться на основной, переподключитесь вручную. Изменения применятся при следующем подключении.")}</p>
          </details>
        </fieldset>
        <fieldset className="dnsFields">
          <legend><Globe size={17}/>DNS</legend>
          <DnsSettings value={settingsDraft.dns} onChange={dns=>updateSettings("dns",dns)} disabled={settingsDraft.ssh_engine!=="embedded"}/>
          {redirect.platform === "windows" && <>
            <DnsSupportCheck key={JSON.stringify([config.selected_server_id, config.servers, settingsDraft.dns])}
              dns={settingsDraft.dns} serverName={config.servers.find(server => server.id === config.selected_server_id)?.name ?? ""}
              disabled={settingsDraft.ssh_engine !== "embedded" || busy !== null} />
            <label className="checkboxLine"><input type="checkbox" aria-label={t("Системный DNS Windows через SSH")}
              checked={settingsDraft.windows_system_dns ?? false} disabled={settingsDraft.ssh_engine !== "embedded" || settingsDraft.windows_app_guard || windowsRouteMode !== "selected"}
              onChange={event => updateSettings("windows_system_dns", event.target.checked)} />
              <span>{t("Системный DNS Windows через SSH")}</span></label>
            <details className="settingHelp">
              <summary>{t("Как работает защита DNS Windows")}</summary>
              <p className="fieldNote">{t("Пока включён перехват, обычный DNS на порт 53 всех программ идёт через SSH. При сбое SSH или движка прямой DNS блокируется. Собственные DoH/DoT приложений не входят в этот режим.")}</p>
              <p className="fieldNote">{t("Нужны числовой IP первого SSH-сервера и порт SSH, отличный от 53, для основного и резервного маршрутов. Локальные имена могут стать недоступны.")}</p>
              <p className="fieldNote">{t("При работающем перехвате сохранение сразу применяет эту защиту DNS. Если перехват выключен, включённая защита сработает при его запуске.")}</p>
              <p className="fieldNote">{t("Кнопка «Стоп» останавливает SSH, сохраняя блокировку прямого DNS. После подключения DNS снова идёт через туннель. Для прямого доступа выключите эту настройку или явно остановите перехват.")}</p>
            </details>
            {fresh && redirect.system_dns_protected && !settingsDraft.windows_system_dns && <p className="fieldNote">{t("Защита пока включена. Нажмите «Сохранить настройки», чтобы выключить её.")}</p>}
            <p className="fieldNote" role="status">{fresh ? windowsSystemDnsStatus(redirect) : t("Нет свежих данных")}</p>
          </>}
        </fieldset>
      </div>
      <div className="settingsColumn">
        <fieldset className="appearanceFields">
          <legend><Palette size={17}/>{t("Оформление")}</legend>
          <label className="appearanceSetting">
            <span>{t("Язык")}</span>
            <select aria-label={t("Язык")} value={language} onChange={event => changeLanguage(event.target.value as "ru" | "en")}>
              <option value="ru">Русский</option><option value="en">English</option>
            </select>
          </label>
          <label className="appearanceSetting">
            <span>{t("Тема")}</span>
            <select value={appearance} onChange={(event) => setAppearance(event.target.value as Appearance)}>
              <option value="system">{t("Системная")}</option>
              <option value="light">{t("Светлая")}</option>
              <option value="dark">{t("Тёмная")}</option>
            </select>
          </label>
          <label><span>{t("Акцентный цвет")}</span>
            <select aria-label={t("Акцентный цвет")} value={accent} onChange={event => setAccent(event.target.value as Accent)}>
              <option value="blue">{t("Синий")}</option><option value="graphite">{t("Графитовый")}</option><option value="warm">{t("Тёплый")}</option>
            </select>
          </label>
          <p className="fieldNote wide">{t("Оформление меняется сразу.")}</p>
        </fieldset>
        <fieldset>
          <legend><Laptop size={17}/>{t("Приложение")}</legend>
          <label className="checkboxLine"><input type="checkbox" checked={settingsDraft.close_to_tray ?? true} onChange={(event) => updateSettings("close_to_tray", event.target.checked)} />
            <SettingLabel hint={t("Закрытие окна прячет приложение {0}, туннель продолжает работать. Подключиться, отключиться и выйти можно из меню значка.", isMac ? t("в строку меню") : t("в трей"))}>{isMac ? t("Сворачивать в строку меню при закрытии окна") : t("Сворачивать в трей при закрытии окна")}</SettingLabel></label>
          {redirectSupported && <label className="checkboxLine"><input type="checkbox" checked={settingsDraft.follow_child_processes ?? true} onChange={(event) => updateSettings("follow_child_processes", event.target.checked)} />
            <SettingLabel hint={isMac
              ? t("Программы, которые запускают выбранные приложения (node, python, MCP-серверы, программы обновления), macOS опознаёт по их собственной подписи. Перехват замечает их за пару секунд и добавляет правило, не обрывая соединения. Командные оболочки и мелкие утилиты не добавляются.")
              : t("Новые соединения дочерних процессов тоже идут через туннель, если Windows может определить их связь с выбранным приложением. Настройка применяется при следующем запуске перехвата.")}>{t("Подхватывать программы, запущенные выбранными приложениями")}</SettingLabel></label>}
          <label className="checkboxLine"><input type="checkbox" checked={settingsDraft.check_updates ?? true} onChange={(event) => updateSettings("check_updates", event.target.checked)} />
            <SettingLabel hint={t("При запуске приложение спрашивает GitHub о новом релизе и предлагает скачать и установить его. Без вашего согласия ничего не скачивается.")}>{t("Проверять обновления при запуске")}</SettingLabel></label>
        </fieldset>
        <fieldset>
          <legend><Shield size={17}/>{t("Конфиденциальность")}</legend>
          <label className="checkboxLine"><input type="checkbox" checked={settingsDraft.hide_sensitive} onChange={(event) => updateSettings("hide_sensitive", event.target.checked)} />
            <SettingLabel hint={t("IP-адреса и токены скрыты, пока не нажать на глаз. Удобно для скриншотов и демонстраций.")}>{t("Скрывать IP-адреса и токены")}</SettingLabel></label>
          <label className="checkboxLine"><input type="checkbox" checked={settingsDraft.clear_logs_on_start} onChange={(event) => updateSettings("clear_logs_on_start", event.target.checked)} />
            <SettingLabel hint={t("Очищает журнал перед каждым подключением.")}>{t("Очищать журнал при подключении")}</SettingLabel></label>
          <label>
            <SettingLabel hint={t("Токен IPinfo Lite нужен, чтобы показывать внешний IP и страну выхода. Можно оставить пустым.")}>{t("Токен IPinfo")}</SettingLabel>
            <div className="secretField">
              <input type={showIpinfoToken ? "text" : "password"} value={settingsDraft.ipinfo_token} onChange={(event) => updateSettings("ipinfo_token", event.target.value)} placeholder={t("Токен IPinfo Lite")} />
              <button type="button" className="iconButton" title={showIpinfoToken ? t("Скрыть токен") : t("Показать токен")} aria-label={showIpinfoToken ? t("Скрыть токен") : t("Показать токен")} onClick={() => setShowIpinfoToken((value) => !value)}>
                {showIpinfoToken ? <EyeOff size={16} /> : <Eye size={16} />}
              </button>
              <button type="button" className="iconButton" title={t("Скопировать токен")} aria-label={t("Скопировать токен")} disabled={!settingsDraft.ipinfo_token} onClick={copyToken}>
                {copiedToken ? <Check size={16} /> : <Copy size={16} />}
              </button>
            </div>
          </label>
        </fieldset>
        <details className="advanced sshTuning">
          <summary>{t("Параметры SSH и UDP")}</summary>
          <div className="tuningFields">
            <p className="fieldNote">{t("Применяется при следующем подключении ко всем серверам цепочки.")}</p>
            <label>
              <span>{t("Шифрование")}</span>
              <select value={settingsDraft.ssh_tuning?.cipher ?? "auto"} onChange={(event) => updateSettings("ssh_tuning", { ...defaultSshTuning, ...settingsDraft.ssh_tuning, cipher: event.target.value as SshTuning["cipher"] })}>
                <option value="auto">{t("Авто")}</option>
                <option value="aes128_gcm">AES-128-GCM</option>
                <option value="chacha20_poly1305">ChaCha20-Poly1305</option>
              </select>
            </label>
            <label>
              <SettingLabel hint={t("Стандартная очередь быстрее на дальних маршрутах. Уменьшенная нужна для сравнения задержек и может ограничить скорость.")}>{t("Очередь SSH")}</SettingLabel>
              <select value={settingsDraft.ssh_tuning?.channel_buffer_messages === 8 ? "small" : "default"} onChange={(event) => updateSettings("ssh_tuning", { ...defaultSshTuning, ...settingsDraft.ssh_tuning, channel_buffer_messages: event.target.value === "small" ? 8 : 32, channel_receive_window_bytes: event.target.value === "small" ? 1048576 : 4194304 })}>
                <option value="default">{t("Стандартная · 4 МиБ")}</option>
                <option value="small">{t("Уменьшенная · 1 МиБ · для тестов")}</option>
              </select>
            </label>
            <label>
              <SettingLabel hint={t("Во время звонков туннель придерживает загрузки, чтобы голос не прерывался. «Голос» придерживает сильнее, «Максимальная скорость» не придерживает и отключает контроль очереди.")}>{t("Приоритет звонков")}</SettingLabel>
              <select value={callPriority === undefined ? balancedTcpBudget : callPriority ?? 0} onChange={(event) => updateSettings("ssh_tuning", { ...defaultSshTuning, ...settingsDraft.ssh_tuning, tcp_interactive_bytes: Number(event.target.value) || null })}>
                <option value={balancedTcpBudget}>{t("Сбалансированный (рекомендуется)")}</option>
                <option value={voiceTcpBudget}>{t("Голос")}</option>
                <option value={0}>{t("Максимальная скорость")}</option>
              </select>
            </label>
            {redirectSupported && embeddedForProfile && callPriority === voiceTcpBudget && (
              <>
                <label className="checkboxLine">
                  <input type="checkbox" checked={settingsDraft.priority_udp_ssh ?? false}
                    onChange={(event) => updateSettings("priority_udp_ssh", event.target.checked)} />
                  <span>{t("Отдельный SSH для UDP")}</span>
                </label>
                <p className="fieldNote">{t("Отделяет UDP отмеченных приложений от фонового трафика. Выберите приложения во вкладке «Приложения», затем переподключите туннель.")}</p>
              </>
            )}
            <UdpWindowField title={t("UDP · загрузка")} value={settingsDraft.udp_receive_window}
              hint={t("Сколько UDP-данных одного соединения туннель принимает без подтверждения. Больше окно — быстрее видео, звонки и QUIC на дальних маршрутах, но больше памяти. «По умолчанию» — 1 МиБ, у старого агента меньше.")}
              onChange={(value) => updateSettings("udp_receive_window", value)} />
            <UdpWindowField title={t("UDP · отправка")} value={settingsDraft.agent_udp_receive_window}
              hint={t("То же для отправки: окно, которое агент на сервере держит для ваших UDP-данных. «По умолчанию» — значение агента.")}
              onChange={(value) => updateSettings("agent_udp_receive_window", value)} />
          </div>
        </details>
      </div>
    </div>
    <div className="actions">
      <span className="saveStatus" role="status" data-dirty={settingsEditor.dirty}>
        {desktop.sampledAt === null ? t("Нет свежих данных") : !valid ? t("Проверьте параметры DNS") : busy === "save" ? t("Сохраняем…")
          : settingsEditor.dirty ? t("Есть несохранённые изменения") : <><Check size={16}/>{t("Настройки сохранены")}</>}
      </span>
      <button className="ghost" disabled={busy !== null || desktop.sampledAt === null} onClick={() => runAction("save", async () => {
        const request = settingsEditor.snapshot();
        const settings = await invoke<AppSettings>("default_settings");
        await persistSettings(request, settings);
        return t("Настройки сброшены");
      })}><RefreshCcw size={15}/>{t("Вернуть по умолчанию")}</button>
      <button className="primary" disabled={busy !== null || desktop.sampledAt === null || !valid} onClick={() => runAction("save", async () => {
        await persistSettings(settingsEditor.snapshot(), settingsDraft);
      })}><Save size={15}/>{t("Сохранить настройки")}</button>
    </div>
  </section>;
}
