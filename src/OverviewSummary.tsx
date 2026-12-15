import { ArrowRight, LayoutGrid, LockKeyhole, ShieldCheck } from "lucide-react";
import type { RedirectStatus, TunnelStatus } from "./appModel";
import { t, translateMessage } from "./i18n";
import { windowsSystemDnsStatus } from "./DnsSettings";

/** Observed component state, never a promise that an individual flow was captured. */
export default function OverviewSummary({ status, redirect, sampledAt, guardRequested, onApplications, onPrivacy }: {
  status: TunnelStatus; redirect: RedirectStatus; sampledAt: number | null; guardRequested: boolean;
  onApplications: () => void; onPrivacy: () => void;
}) {
  const fresh = sampledAt !== null && performance.now() - sampledAt <= 10_000;
  const connected = fresh && status.state === "running";
  const guard = fresh ? redirect.application_guard : null;
  const dns = connected ? status.dns : null;
  const guardConfirmed = guard?.active && (redirect.platform !== "macos" || guard.ready);
  return <div className="overviewSummary">
    <section className="overviewCard" aria-label={t("Перехват и блокировка")}>
      <header><h3><LayoutGrid size={18}/>{t("Перехват приложений")}</h3>
        <button className="ghost" onClick={onApplications}>{t("Настроить")}<ArrowRight size={14}/></button></header>
      <p className="overviewValue">{!fresh ? t("Нет свежих данных") : redirect.starting ? t("Запускается")
        : redirect.running ? connected ? t("Работает") : t("Без SSH") : t("Выключен")}</p>
      <p className="overviewNote">{t("Правила приложений и дочерних процессов — в разделе «Приложения».")}</p>
      {redirect.last_error && <p className="overviewWarning" role="alert">{translateMessage(redirect.last_error)}</p>}
      <div className={`overviewGuard${!guardConfirmed ? guardRequested ? " caution" : " neutral" : ""}`}>
        <ShieldCheck size={17}/><div><strong>{t("Блокировка при обрыве")}</strong>
          <p>{!fresh ? t("Нет свежих данных") : !guard?.active ? guardRequested ? t("Строгая блокировка не подтверждена") : t("Выключена")
            : redirect.platform === "macos" ? guard.ready ? t("Расширение подтвердило сохранённые правила")
              : t("Правила запрошены, состояние расширения пока не подтверждено")
            : guard.ready ? t("Служба блокировки активна") : t("Служба удерживает блокировку")}</p></div>
      </div>
      {guard?.error && <p className="overviewWarning" role="alert">{translateMessage(guard.error)}</p>}
    </section>
    <section className="overviewCard" aria-label={t("DNS текущего сеанса")}>
      <header><h3><LockKeyhole size={18}/>{t("DNS текущего сеанса")}</h3>
        <button className="ghost" onClick={onPrivacy}>{t("Подробнее")}<ArrowRight size={14}/></button></header>
      <p className="overviewValue">{dns ? dns.tls ? "DNS over TLS" : t("Обычный DNS, без DoH/DoT") : t("Нет данных в этом сеансе")}</p>
      <p className="overviewNote">{dns ? `${dns.resolver}${dns.tls ? ` · ${dns.tls.server_name}` : ""}` : t("Подключите туннель, чтобы проверить действующий маршрут.")}</p>
      <div className="overviewGuard neutral"><LockKeyhole size={17}/><div><strong>{t("Область защиты DNS")}</strong>
        <p>{t("Настройка DNS сама по себе не подтверждает путь запроса.")}</p>
        {fresh && redirect.platform === "windows" && <p>{windowsSystemDnsStatus(redirect)}</p>}
        {fresh && redirect.platform === "macos" && <p>{t("Системный DNS macOS не входит в эту защиту.")}</p>}
      </div></div>
    </section>
  </div>;
}
