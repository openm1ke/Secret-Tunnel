import { invoke } from "@tauri-apps/api/core";
import { CircleStop, Play } from "lucide-react";
import type { AppSettings } from "./appModel";
import type { useDesktopState } from "./hooks/useDesktopState";
import { t, translateMessage } from "./i18n";

type Mode = NonNullable<AppSettings["windows_route_mode"]>;

export default function ApplicationControls({ desktop, mode, count, canStart, onStart, onChange }: {
  desktop: ReturnType<typeof useDesktopState>; mode: Mode; count: number;
  canStart: boolean; onStart: () => void; onChange: () => void;
}) {
  const { redirect, settingsDraft, settings, updateSettings, status, busy, fresh, runAction } = desktop;
  const mac = redirect.platform === "macos";
  const windows = redirect.platform === "windows";
  const tun = mode === "tun";
  const active = redirect.running || redirect.starting;
  const guard = redirect.application_guard;
  const enabled = !!(mac ? settingsDraft.macos_app_guard : settingsDraft.windows_app_guard);
  const title = !fresh ? t("Нет свежих данных") : redirect.starting ? mac ? t("Ждём разрешения macOS") : t("Запускаем перехват")
    : !redirect.running ? t("Перехват выключен") : status.state !== "running" ? t("Без SSH")
    : tun ? t("TUN включён") : mode === "all_apps" ? t("Перехват всех приложений включён") : t("Перехват включён · {0}", count);
  const stop = () => runAction("redirect", () => invoke<string>("stop_redirect"));
  function changeMode(value: Mode) {
    onChange();
    settings.update(current => ({
      ...current, windows_route_mode: value,
      ...(value !== "selected" ? { ssh_engine: "embedded" } : {}),
      ...(value === "all_apps" ? { windows_system_dns: true } : {}),
      ...(value === "tun" ? { windows_system_dns: false, windows_app_guard: false } : {}),
    }));
  }

  return <div className="appPolicyBar">
    <div className="appsControl">
      {windows && <label className="appRoutingMode">
        <select aria-label={t("Режим перехвата")} value={mode}
          disabled={busy !== null || active || redirect.system_dns_protected || !!guard?.active}
          onChange={event => changeMode(event.target.value as Mode)}>
          <option value="selected">{t("Выбранные приложения")}</option>
          <option value="all_apps">{t("Все приложения (WinDivert)")}</option>
          <option value="tun">{t("Весь интернет (TUN)")}</option>
        </select>
      </label>}
      <strong role="status" className={fresh && redirect.running && status.state === "running" ? "confirmed" : ""}>{title}</strong>
      {!active && <button className="primary" disabled={!canStart} onClick={onStart}
        title={status.state !== "running" ? t("Сначала подключите туннель") : undefined}>
        <Play size={15}/>{t("Включить перехват")}
      </button>}
      {guard?.active || (windows && guard && !tun) ?
        <button className="quietDanger" disabled={!!busy} onClick={stop}><CircleStop size={16}/>{t("Остановить защиту приложений")}</button>
        : active && <button disabled={!!busy} onClick={stop}><CircleStop size={16}/>{redirect.starting ? t("Отменить") : t("Выключить")}</button>}
    </div>
    {(mac || (windows && !tun)) && <div className="appGuardSettings">
      <label className="checkboxLine">
        <input type="checkbox" checked={enabled} disabled={!!busy || active || (mac && !!guard?.active)}
          onChange={event => {
            onChange();
            const checked = event.target.checked;
            if (mac) updateSettings("macos_app_guard", checked);
            else settings.update(current => ({ ...current, windows_app_guard: checked,
              ...(checked ? { windows_system_dns: true, ssh_engine: "embedded" } : {}) }));
          }}/>
        {mac ? t("Сохранять защиту приложений после выхода") : mode === "all_apps"
          ? t("Блокировать трафик всех приложений при сбое туннеля") : t("Блокировать выбранные приложения при сбое туннеля")}
      </label>
      <details className="appGuardHelp">
        <summary>{t("Как работает блокировка")}</summary>
        {mac ? <>
          <p>{t("После включения перехвата выбранные TCP/UDP-соединения остаются направлены в SSH при его обрыве и после закрытия приложения. Без работающего туннеля они не открываются. Явная остановка защиты разрешает прямой выход.")}</p>
          <p>{t("Системный DNS macOS не входит в эту защиту. После перезагрузки Mac или отключения расширения запустите приложение и включите перехват заново.")}</p>
        </> : <p>{t("Служба сохраняет защиту после выхода из программы. Остановить её можно здесь. DNS всего компьютера идёт через SSH и блокируется при его обрыве. При сбое перехватчика весь TCP/UDP блокируется до восстановления или явной остановки защиты. Требуются права администратора.")}</p>}
      </details>
      {fresh && guard?.active && !guard.error && <p className="fieldNote" role="status">{mac
        ? guard.ready ? t("Расширение подтвердило сохранённые правила") : t("Правила запрошены, состояние расширения пока не подтверждено")
        : guard.ready ? t("Служба защиты активна") : t("Служба удерживает трафик и восстанавливает перехватчик")}</p>}
      {fresh && guard?.error && <p className="connectionError" role="alert">{translateMessage(guard.error)}</p>}
    </div>}
  </div>;
}
