import { useEffect, useState } from "react";
import { RefreshCcw, ShieldCheck } from "lucide-react";
import type { RedirectStatus, TunnelStatus } from "./appModel";
import { formatBitRate } from "./components";
import { windowsSystemDnsStatus } from "./DnsSettings";
import RecoveryStatus from "./RecoveryStatus";
import { t, translateMessage } from "./i18n";

export type SshSecurity = {
  bootstrap_dns: boolean;
  hops: { name: string; trust: "pinned" | "known_hosts" | "accepted_new" | "unverified";
    algorithms: { kex: string; cipher: string; host_key: string; strict_kex: boolean } | null }[];
};
const SAMPLE_TTL = 10_000;
const PROBE_TTL = 120_000;

function Trust({ value }: { value: SshSecurity["hops"][number]["trust"] }) {
  return <span className={value === "pinned" || value === "known_hosts" ? "privacyConfirmed" : "privacyCaution"}>
    {value === "pinned" ? t("Ключ хоста совпал с закреплённым") : value === "known_hosts" ? t("Ключ хоста проверен по known_hosts")
      : value === "accepted_new" ? t("Ключ принят при первом подключении") : t("Ключ хоста не проверен")}
  </span>;
}
function Encryption({ label, security }: { label: string; security?: SshSecurity | null }) {
  return <section className="privacyEncryption" aria-label={label}>
    <h3>{label}</h3>
    {!security?.hops.length ? <p>{t("Нет наблюдаемых параметров SSH")}</p> : security.hops.map((hop, index) => <div className="privacyHop" key={index}>
      <h4>{index + 1}. {hop.name}</h4><Trust value={hop.trust} />
      {hop.algorithms ? <dl>
        <div><dt>{t("Шифр сеанса")}</dt><dd>{hop.algorithms.cipher}</dd></div>
        <div><dt>{t("Обмен ключами")}</dt><dd>{hop.algorithms.kex}</dd></div>
        <div><dt>{t("Алгоритм ключа хоста")}</dt><dd>{hop.algorithms.host_key}</dd></div>
      </dl> : <p>{t("Нет наблюдаемых параметров SSH")}</p>}
    </div>)}
  </section>;
}
function Card({ title, value, note, caution = false }: { title: string; value: string; note: string; caution?: boolean }) {
  return <section className="privacyCard"><h3>{title}</h3><p className={`privacyValue${caution ? " privacyCaution" : ""}`}>{value}</p><p>{note}</p></section>;
}

export default function PrivacyPanel({ status, redirect, sampledAt, rxBps, txBps, onCheck, onApplications, onSettings }: {
  status: TunnelStatus; redirect: RedirectStatus; sampledAt: number | null; rxBps?: number; txBps?: number;
  onCheck: () => void; onApplications: () => void; onSettings: () => void;
}) {
  const [tick, setTick] = useState(() => ({ wall: Date.now(), mono: performance.now() }));
  useEffect(() => { const timer = window.setInterval(() => setTick({ wall: Date.now(), mono: performance.now() }), 1000); return () => clearInterval(timer); }, []);
  const age = sampledAt === null ? Infinity : Math.max(0, tick.mono - sampledAt);
  const fresh = age <= SAMPLE_TTL;
  const connected = fresh && status.state === "running";
  const dns = connected ? status.dns : null;
  const security = connected ? status.ssh_security : null;
  const guard = fresh ? redirect.application_guard : null;
  const checks = connected ? status.checks : null;
  const report = checks?.report;
  const probeAge = report ? tick.wall - report.checked_at * 1000 : Infinity;
  const currentReport = probeAge >= -5000 && probeAge <= PROBE_TTL;
  const interception = fresh && redirect.running;
  const checking = !!checks?.running;
  const route = security?.hops.map(hop => hop.name).join(" → ");
  return <article className="privacyPanel" aria-label={t("Приватность")}>
    <header className="privacyHero">
      <div><span className="privacyEyebrow"><ShieldCheck size={18}/>{t("Состояние компонентов")}</span>
        <h2>{t("Приватность")}</h2><p>{t("Что работает сейчас и что подтверждено проверками.")}</p></div>
      <button className="primary" disabled={!connected || checking} onClick={onCheck}><RefreshCcw size={16}/>{checking ? t("Проверяем…") : t("Проверить соединение")}</button>
    </header>
    <p className={`privacyFreshness${!fresh ? " privacyCaution" : ""}`} role="status">{!fresh ? t("Нет свежих данных от приложения")
      : t("Состояние обновлено {0} с назад", Math.floor(age / 1000))}</p>
    {fresh && <RecoveryStatus recovery={status.recovery}/>}
    <div className="privacyGrid privacyOverview">
      <Card title={t("Туннель SSH")} value={!fresh ? t("Нет свежих данных") : connected ? t("Подключён") : t("Не подключён")}
        note={connected ? route || t("Маршрут SSH не подтверждён телеметрией") : t("Подключите туннель, чтобы проверить действующий маршрут.")}/>
      <Card title={t("Перехват приложений")} value={!fresh ? t("Нет свежих данных") : interception ? t("Работает") : t("Выключен")}
        note={t("Это состояние перехватчика. Передачу конкретного приложения проверяйте в наблюдаемых соединениях.")}/>
      <Card title={t("DNS текущего сеанса")} value={dns ? dns.resolver : t("Нет данных в этом сеансе")}
        note={dns ? dns.domains === "selected" ? t("Домены SOCKS и захваченный DNS используют выбранный резолвер на VPS.")
          : t("Захваченный DNS использует выбранный резолвер; домены SOCKS — системный DNS выхода.") : t("Настройка DNS сама по себе не подтверждает путь запроса.")}/>
      <Card title={t("При обрыве туннеля")} value={!fresh ? t("Нет свежих данных") : guard?.active ? redirect.platform === "macos"
        ? guard.ready ? t("Расширение подтвердило сохранённые правила") : t("Правила запрошены, состояние расширения пока не подтверждено")
        : guard.ready ? t("Служба блокировки активна") : t("Служба удерживает блокировку") : t("Строгая блокировка не подтверждена")}
        caution={fresh && (!guard?.active || (redirect.platform === "macos" && !guard.ready))} note={guard?.active ? redirect.platform === "macos"
          ? t("Правила сохраняются после выхода. Системный DNS macOS не входит в эту защиту.") : t("Состояние службы Windows. Это не результат внешнего теста утечек.")
          : t("При остановке перехвата трафик может пойти напрямую. Проверьте возможности защиты вашей платформы.")}/>
    </div>
    <div className="privacyChecksRow">
    <section className="privacyCard privacyDns">
      <h3>{t("Шифрование DNS")}</h3>
      <dl><div><dt>{t("Устройство → VPS")}</dt><dd>{dns ? t("Захваченный DNS внутри SSH") : t("Не проверено")}</dd></div>
        <div><dt>{t("DNS агента → резолвер")}</dt><dd>{!dns ? t("Не проверено") : dns.tls ? "DNS over TLS" : t("Обычный DNS, без DoH/DoT")}</dd></div></dl>
      {dns && <p>{dns.tls ? t("DoT до {0}:{1}; сертификат проверяется по имени, обычный DNS при ошибке не включается.", dns.tls.server_name, dns.tls.port) : t("Агент использует обычный DNS к выбранному резолверу. Системный DNS VPS и DoH/DoT приложений имеют собственные настройки.")}</p>}
      {fresh && redirect.platform === "windows" && <p>{windowsSystemDnsStatus(redirect)}</p>}
      {fresh && redirect.platform === "macos" && <p className="privacyCaution">{t("DoT шифрует запросы агента на VPS. Системный DNS macOS может идти мимо SSH, даже если приложение выбрано для перехвата.")}</p>}
      {security?.bootstrap_dns && <p className="privacyCaution">{t("Имя первого SSH-сервера разрешается на устройстве до подключения туннеля.")}</p>}
    </section>
    <section className="privacyCard" aria-label={t("Результаты проверок")}>
      <div className="privacySectionHeading"><h3>{t("Результаты проверок")}</h3><span>{!report ? t("Нет проверки") : !currentReport ? t("Результат устарел") : t("Проверено {0} с назад", Math.max(0, Math.floor(probeAge / 1000)))}</span></div>
      <div className="privacyProbes">{(["tcp", "udp", "dns", "ipv6"] as const).map(key => {
        const outcome = report?.[key];
        const confirmed = currentReport && outcome?.status === "passed" && !checking;
        return <div key={key}><h4>{key === "ipv6" ? "IPv6" : key.toUpperCase()}</h4><strong className={confirmed ? "privacyConfirmed" : currentReport && outcome?.status === "failed" ? "privacyCaution" : ""}>
          {checking ? t("Проверяем…") : !outcome ? t("Нет проверки") : !currentReport ? t("Результат устарел") : outcome.status === "passed" ? t("{0} мс", outcome.ms)
            : outcome.status === "unverified" ? t("Не подтверждено") : outcome.status === "failed" ? t("Ошибка проверки") : t("Не поддерживается")}</strong>
          {currentReport && (outcome?.status === "failed" || outcome?.status === "unverified") && <p>{translateMessage(outcome.detail)}</p>}</div>;
      })}</div>
      <p>{t("Пробы идут через SOCKS. Успешный ответ не доказывает отсутствие DNS/IP-утечек или захват выбранного приложения.")}</p>
    </section>
    </div>
    <div className="privacyGrid">
      <section className="privacyCard"><Encryption label={t("Основной SSH")} security={security}/></section>
      <section className="privacyCard"><h3>{t("Отдельный SSH для UDP")}</h3><p className="privacyValue">{!connected ? t("Нет данных в этом сеансе") : status.priority_udp_ssh?.separate ? t("Работает") : t("Основной SSH")}</p>
        {connected && status.priority_udp_ssh?.separate && <Encryption label={t("Параметры второго SSH")} security={status.priority_udp_security}/>}
        {connected && status.priority_udp_ssh?.error && <p className="privacyCaution">{t("Второй SSH недоступен. UDP использует основной туннель.")}</p>}
      </section>
      <Card title={t("Скорость сейчас")} value={connected ? `↓ ${formatBitRate(rxBps || 0)} · ↑ ${formatBitRate(txBps || 0)}` : "—"}
        note={t("Текущий трафик, без запуска теста скорости. Нулевой трафик при простое — нормальное состояние.")}/>
      <Card title={t("Ответ агента")} value={!connected ? t("Нет данных в этом сеансе") : status.transport_health?.heartbeat === "confirmed" ? t("Есть свежее подтверждение")
        : status.transport_health?.heartbeat === "stale" ? t("Нет свежего подтверждения") : t("Ожидаем подтверждение")}
        note={(connected && status.transport_health?.ack_age_ms != null ? t("Последний ответ {0} с назад", Math.floor(status.transport_health.ack_age_ms / 1000)) + ". " : "") + t("Heartbeat проверяет ответ агента, а не доступность сайтов.")}/>
    </div>
    <footer><button className="ghost" onClick={onApplications}>{t("Приложения")}</button><button className="ghost" onClick={onSettings}>{t("Настройки")}</button></footer>
  </article>;
}
