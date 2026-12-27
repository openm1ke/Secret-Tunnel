import { useEffect, useRef } from "react";
import { CircleHelp, X } from "lucide-react";
import type { InstalledApp, RedirectStatus, TunnelStatus } from "./appModel";
import { formatBytes } from "./components";
import { probeLifetime } from "./connectionView";
import { t } from "./i18n";

export function AppInfoButton({ app, open }: { app: InstalledApp; open: (app: InstalledApp) => void }) {
  const title = t("Как работает {0}", app.name);
  return <button className="appInfoButton" aria-label={title} title={title} aria-haspopup="dialog"
    onClick={() => open(app)}><CircleHelp size={17}/></button>;
}

type State = { status: TunnelStatus; redirect: RedirectStatus; fresh: boolean };
type Traffic = { rx: number; tx: number };

export function AppDetails({ app, status, redirect, fresh, selected, editing, usage, current, onClose, onCheck }: State & {
  app: InstalledApp; selected: boolean; editing: string; usage?: Traffic; current?: Traffic;
  onClose: () => void; onCheck: () => void;
}) {
  const ref = useRef<HTMLDialogElement>(null);
  useEffect(() => {
    const dialog = ref.current!;
    dialog.showModal();
    return () => dialog.close();
  }, []);
  const connected = fresh && status.state === "running";
  const guard = redirect.application_guard;
  const route = connected ? status.ssh_route?.join(" → ") || status.server_name : "";
  const live = connected && redirect.running && !redirect.starting && !redirect.last_error;
  const rule = editing === "error" ? t("Не удалось применить изменения")
    : editing === "saving" ? t("Применяем изменения…")
    : selected ? t("Выбрано для туннеля") : t("Нет отдельного правила");
  const hint = !fresh ? t("Нет свежих данных")
    : !connected ? t("Подключите туннель на экране «Обзор».")
    : redirect.starting ? t("Запускаем перехват")
    : redirect.last_error ? t("Проверьте ошибку перехвата в разделе «Приложения».")
    : !redirect.running ? t("Сервер подключён. Перехват приложений выключен.")
    : !selected ? t("На маршрут могут влиять правила для доменов и других процессов.")
    : t("Перехват включён. Перезапустите приложение и попробуйте загрузить страницу.");
  // A rule, a global guard and a proxy probe cannot establish where every flow went.
  const protection = !fresh ? t("Нет свежих данных")
    : !selected ? t("Нет отдельного правила")
    : editing !== "saving" && editing !== "error" && guard?.active && guard.ready && !guard.error
    ? t("Блокировка включена для действующих правил.")
    : t("Блокировка при обрыве не подтверждена.");
  return <dialog ref={ref} className="confirmationDialog appDetails" aria-labelledby="app-details-title" onCancel={onClose}>
    <h2 id="app-details-title">{app.name}</h2>
    <strong>{rule}</strong>
    <p>{hint}</p>
    <dl>
      {route && <><dt>{t("Маршрут туннеля")}</dt><dd>{route}</dd></>}
      <dt>{t("Блокировка при обрыве")}</dt><dd>{protection}</dd>
      <dt>{t("Трафик за сеанс")}</dt>
      <dd>{live && current ? t("↓ {0} · ↑ {1}", formatBytes(current.rx), formatBytes(current.tx)) : t("Нет подтверждённых данных")}</dd>
      {usage && <><dt>{t("Трафик, 30 дней")}</dt><dd>{formatBytes(usage.rx + usage.tx)}</dd></>}
    </dl>
    <p className="fieldNote">{t("Статистика объединяет процессы приложения. Проверка туннеля не проверяет все его соединения.")}</p>
    <div><button onClick={onClose}>{t("Закрыть")}</button><button className="primary" onClick={onCheck}>{t("Диагностика")}</button></div>
  </dialog>;
}

export function SetupProgress({ fresh, status, redirect, server, matches, choosing, observed, picked, onNext, onClose }: State & {
  server: string; matches: boolean; choosing: boolean; observed: boolean; picked: boolean; onNext: () => void; onClose: () => void;
}) {
  const captured = fresh && matches && status.state === "running" && redirect.running && !redirect.starting && !redirect.last_error;
  const report = status.checks?.report;
  const age = report ? Date.now() - report.checked_at * 1000 : Infinity;
  const recent = report && status.started_at && report.checked_at >= status.started_at && age >= -5000 && age <= probeLifetime;
  const probes = (["tcp", "udp", "dns"] as const).map(key => report?.[key]?.status);
  const result = status.checks?.running ? t("Проверяем соединение")
    : !recent ? t("Проверьте соединение")
    : probes.every(state => state === "passed") ? t("TCP, UDP и DNS отвечают")
    : probes.includes("failed") ? t("Есть ошибки. Откройте диагностику.") : t("Некоторые проверки не завершены");
  const hint = choosing ? t("Выберите приложения и решите, нужна ли блокировка при обрыве.")
    : !fresh ? t("Нет свежих данных")
    : !matches ? t("Для проверки выберите сервер «{0}» в обзоре.", server)
    : status.state !== "running" ? t("Подключитесь к серверу. Затем включите перехват приложений.")
    : !captured ? t("Включите перехват и перезапустите выбранные приложения.")
    : observed ? t("Замечен трафик выбранных приложений. Подробности доступны в разделе «Приложения».")
    : t("Откройте приложение и загрузите страницу. Проверьте трафик в его карточке и соединение в диагностике.");
  return <aside className="setupProgress">
    <span>{captured && !choosing && <><strong>{result}</strong><br/></>}{hint}</span>
    {choosing && <button disabled={!picked} onClick={onNext}>{t("Далее к подключению")}</button>}
    {captured && !choosing && <button onClick={onNext}>{t("Диагностика")}</button>}
    <button className="iconButton" aria-label={t("Закрыть подсказку")} onClick={onClose}><X size={16}/></button>
  </aside>;
}
