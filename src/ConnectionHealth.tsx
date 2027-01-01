import { useState } from "react";
import { probeLifetime } from "./connectionView";
import { t, translateMessage, formatLocale } from "./i18n";
import { RefreshCcw } from "lucide-react";
import TransportHealth, { TransportHealthSnapshot } from "./TransportHealth";
import ConnectionObservations from "./ConnectionObservations";
import RecoveryStatus, { type WindowsRecoveryStatus } from "./RecoveryStatus";

type Outcome =
  | { status: "passed"; ms: number }
  | { status: "failed"; detail: string }
  | { status: "unsupported" }
  | { status: "unverified"; detail:string };

export type ConnectionChecks = {
  running: boolean;
  report: { tcp: Outcome; udp: Outcome; dns: Outcome; ipv6: Outcome; checked_at: number; dns_resolver?: string } | null;
};

type Props = {
  ssh: string;
  connected: boolean;
  interception: string;
  interceptionError: string;
  directWarning: string;
  checks: ConnectionChecks;
  recovery?: WindowsRecoveryStatus | null;
  dnsResolver?: string;
  dnsDomains?: "system" | "selected";
  priorityUdp?: { separate: boolean; connected?: number; requested?: number; error: string | null } | null;
  interceptionRunning: boolean;
  onCheck: () => Promise<void>;
  transportHealth?: TransportHealthSnapshot | null;
  priorityHealth?: TransportHealthSnapshot | null;
  route?: string[];
  onCopyObservations: (text: string) => void;
};

export default function ConnectionHealth({
  ssh, connected, interception, interceptionError, directWarning, checks, priorityUdp, interceptionRunning, onCheck,
  transportHealth, priorityHealth, route, onCopyObservations, dnsResolver, dnsDomains, recovery,
}: Props) {
  const [requested, setRequested] = useState(false);
  const report = connected ? checks?.report : null;
  const age = report ? Date.now() - report.checked_at * 1000 : 0;
  const expired = age < -5000 || age > probeLifetime;
  const running = requested || (connected && checks?.running);
  async function check() {
    setRequested(true);
    try { await onCheck(); } finally { setRequested(false); }
  }
  const results = [
    ["TCP", report?.tcp], ["UDP", report?.udp], ["DNS", report?.dns], ["IPv6", report?.ipv6],
  ] as const;

  return (
    <section className="connectionHealth" aria-label={t("Состояние соединения")}>
      <div className="connectionLayers" role="status">
        <span>SSH <strong>{ssh}</strong></span>
        <span>{t("Перехват ")}<strong>{interception}</strong></span>
        {priorityUdp && <span>{t("TCP и UDP приложений ")}<strong>{!interceptionRunning ? t("Включите перехват")
          : !priorityUdp.separate && !priorityUdp.error ? t("Подключаем отдельный SSH…")
          : (priorityUdp.requested ?? 0) > 1 ? t("Отдельные SSH · {0} из {1}", priorityUdp.connected ?? 0, priorityUdp.requested ?? 0)
          : priorityUdp.separate ? t("Отдельный SSH") : t("Основной SSH")}</strong></span>}
      </div>
      <RecoveryStatus recovery={recovery}/>
      {priorityUdp?.error && <p className="fieldNote" title={priorityUdp.error}>{(priorityUdp.requested ?? 0) > 1 ? t("У части приложений новые TCP-соединения и UDP временно идут через основной SSH. Восстанавливаем отдельные соединения.") : t("Восстанавливаем отдельный SSH. Новые TCP-соединения и UDP временно идут через основной SSH.")}</p>}
      {interceptionError && <p className="connectionError">{translateMessage(interceptionError)}</p>}
      {directWarning && <p className="fieldNote">{translateMessage(directWarning)}</p>}
      {connected && transportHealth && <TransportHealth main={transportHealth} priority={priorityHealth} route={route || []} />}
      <ConnectionObservations onCopy={onCopyObservations}/>
      {connected && dnsResolver && <p className="fieldNote">{t("DNS текущего сеанса: {0}", dnsResolver)} · {t("Доменные адреса SOCKS: {0}", dnsDomains === "selected" ? t("Выбранный DNS") : t("Системный DNS выхода"))}</p>}
      <div className="connectionProbes">
        <dl aria-label={t("Проверки через SOCKS")}>
          {results.map(([label, outcome]) => (
            <div key={label}>
              <dt>{label}</dt>
              <dd className={expired || running ? undefined : outcome?.status}>
                {running ? t("Проверяем…") : expired ? t("Результат устарел") : outcome?.status === "passed" ? t("{0} мс", outcome.ms)
                  : outcome?.status === "failed" ? translateMessage(outcome.detail)
                  : outcome?.status === "unverified" ? t("Не подтверждено") : outcome?.status === "unsupported" ? (label === "IPv6" ? t("Недоступен на этом маршруте") : t("Проверка недоступна")) : t("Нет проверки")}
              </dd>
            </div>
          ))}
        </dl>
        <button className="ghost" disabled={!connected || running} onClick={check}>
          <RefreshCcw size={15} />{running ? t("Проверяем…") : t("Проверить соединение")}
        </button>
      </div>
      <p className="fieldNote">
        {t("Проверки TCP, UDP и DNS идут через SOCKS. Они не подтверждают захват приложений или отсутствие системных DNS-утечек. В режиме DoT UDP проверяется отдельным пакетом NTP.")}{report && t(" Проверено в {0}.", new Date(report.checked_at * 1000).toLocaleTimeString(formatLocale()))}
      </p>
    </section>
  );
}
