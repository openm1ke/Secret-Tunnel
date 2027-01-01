import type { ReactNode } from "react";
import { ChevronRight, Gamepad2, Globe, Headset, LayoutGrid, Monitor, Shield } from "lucide-react";
import type { RedirectStatus, TunnelStatus } from "./appModel";
import { maskAddresses } from "./components";
import { t, translateMessage } from "./i18n";
import { windowsSystemDnsStatus } from "./DnsSettings";

export type AppCounts = {
  total: number; games: number; voice: number; mode: "selected" | "all_apps" | "tun";
};

function ApplicationCounts({ counts, open }: { counts: AppCounts; open: () => void }) {
  const { total, games, voice, mode } = counts;
  const other = total - games - voice;
  const labels = [
    mode === "selected" ? t("Выбрано: {0}", total) : t("Все приложения"),
    mode === "tun" ? "TUN" : [t("Игры"), games, t("Голос и видео"), voice].join(" "),
    mode === "selected" && [t("Обычные"), other].join(" "),
  ].filter(Boolean).join(" · ");
  return <button className="appCounts" onClick={open} aria-label={labels} title={labels}>
    {mode === "selected" ? <span>{t("Всего")} <b>{total}</b></span>
      : <span>{t("Все приложения")}{mode === "tun" && " · TUN"}</span>}
    {mode !== "tun" && <>
      <span title={t("Игры")}><Gamepad2 size={16}/><b>{games}</b></span>
      <span title={t("Голос и видео")}><Headset size={15}/><b>{voice}</b></span>
      {mode === "selected" && <span title={t("Обычные")}><Monitor size={15}/><b>{other}</b></span>}
    </>}
  </button>;
}

/** A running SSH session alone says nothing about interception or fail-closed rules. */
export default function OverviewSummary({ status, redirect, fresh, hideAddresses, guardRequested, appCounts, onApplications, onPrivacy, children }: {
  status: TunnelStatus; redirect: RedirectStatus; fresh: boolean; hideAddresses: boolean; guardRequested: boolean;
  appCounts?: AppCounts;
  onApplications: () => void; onPrivacy: () => void; children: ReactNode;
}) {
  const errorText = (text: string) => hideAddresses ? maskAddresses(translateMessage(text)) : translateMessage(text);
  const connected = fresh && status.state === "running";
  const guard = fresh ? redirect.application_guard : null;
  const mac = redirect.platform === "macos";
  const dns = connected ? status.dns : null;
  const guardPending = fresh && (guard?.active ? mac && !guard.ready : guardRequested);
  const guardLabel = !fresh ? t("Нет свежих данных") : !guard?.active || guard.error
    ? guardRequested || guard?.error ? t("Строгая блокировка не подтверждена") : t("Выключена")
    : mac ? guard.ready ? t("Расширение подтвердило сохранённые правила")
      : t("Правила запрошены, состояние расширения пока не подтверждено")
    : guard.ready ? t("Служба блокировки активна") : t("Служба удерживает блокировку");
  const interception = !fresh ? t("Нет свежих данных") : redirect.starting ? t("Запускается")
    : redirect.last_error ? t("Проверьте перехват")
    : redirect.running ? connected ? t("Работает") : t("Без SSH") : t("Выключен");
  return <section className="overviewSummary" aria-label={t("Состояние защиты")}>
    <div className="protectionRow">
      <button className="rowLink" onClick={onApplications} title={t("Настроить")}>
        <LayoutGrid size={18}/>{t("Перехват приложений")}<ChevronRight size={15}/>
      </button>
      <span className={fresh && redirect.running && !redirect.starting && !redirect.last_error && connected ? "confirmed" : ""}>{interception}</span>
      {children}
      {connected && !redirect.running && !redirect.starting && !redirect.last_error &&
        <p className="overviewWarning">{t("Сервер подключён. Перехват приложений выключен.")}</p>}
      {fresh && redirect.last_error && <p className="overviewWarning" role="alert">{errorText(redirect.last_error)}</p>}
    </div>
    <div className="protectionRow">
      <button className="rowLink" onClick={onApplications} title={t("Настроить")}>
        <Shield size={18}/>{t("Блокировка при обрыве")}<ChevronRight size={15}/>
      </button>
      <span className={guardPending || guard?.error ? "caution" : guard?.active ? "confirmed" : ""}>{guardLabel}</span>
      {appCounts && <ApplicationCounts counts={appCounts} open={onApplications}/>}
      {guard?.error && <p className="overviewWarning" role="alert">{errorText(guard.error)}</p>}
    </div>
    <div className="protectionRow">
      <button className="rowLink" onClick={onPrivacy} title={t("Подробнее")}>
        <Globe size={18}/>{t("DNS текущего сеанса")}<ChevronRight size={15}/>
      </button>
      <div>
        <span>{!fresh ? t("Нет свежих данных") : dns ? dns.tls ? "DNS over TLS" : t("Обычный DNS, без DoH/DoT") : t("Нет данных в этом сеансе")}</span>
        {dns && <span className="dnsAddress"> · {dns.resolver}</span>}
        {fresh && mac && <p>{t("Системный DNS macOS не входит в эту защиту.")}</p>}
        {fresh && redirect.platform === "windows" && <p>{windowsSystemDnsStatus(redirect)}</p>}
      </div>
    </div>
  </section>;
}
