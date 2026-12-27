import { useState } from "react";
import { ChevronDown, CircleHelp } from "lucide-react";
import catalog from "../locales/troubleshooting.json";
import { t } from "./i18n";
import type { Tab, RedirectStatus, TunnelStatus } from "./appModel";
import { currentProbeAge } from "./connectionView";

export type HelpContext = {
  configured: boolean; filesAvailable: boolean; noApps: boolean; onNavigate: (tab: Tab) => void;
};

type Props = HelpContext & {
  status: TunnelStatus; redirect: RedirectStatus; fresh: boolean; now: number;
  checking: boolean; onCheck: () => void;
};

function guidance(topic: string, { configured, noApps, status, redirect, fresh, checking, now }: Props) {
  const running = fresh && status.state === "running";
  const report = running ? status.checks?.report : null;
  const age = currentProbeAge(report?.checked_at, status.started_at, now);
  const health = running ? status.transport_health : null;
  const rtt = health?.heartbeat === "confirmed" ? health.rtt_ms : null;
  const facts = new Set([topic]);
  if (!configured && !running && fresh && status.state === "stopped") facts.add("empty");
  if (!fresh) facts.add("stale");
  if (status.state === "reconnecting" || status.recovery?.stage === "waiting_ssh") facts.add("recovering");
  if (status.state === "failed" || (status.state === "stopped" && status.last_error)) {
    facts.add("failed");
    if (status.diagnostics?.phase === "failed" && status.diagnostics.error) facts.add("error." + status.diagnostics.error);
  }
  if (status.state === "starting" || status.state === "stopping") facts.add("busy");
  if (!running) facts.add("offline");
  if (redirect.application_guard?.error) facts.add("guardError");
  if (redirect.starting) facts.add("startingCapture");
  if (redirect.last_error) facts.add("captureError");
  if (!redirect.running) facts.add("captureOff");
  if (!redirect.running && !redirect.last_error && !redirect.starting && noApps) facts.add("noApps");
  if (health?.heartbeat === "stale") facts.add("agentLate");
  if (rtt != null && rtt >= 300) facts.add("high");
  if (checking) facts.add("checking");
  else if (age === null || !report) facts.add("missing");
  else {
    const keys = ["tcp", "udp", "dns"] as const;
    for (const key of keys) {
      const result = report[key]?.status;
      if (result === "failed") facts.add(key);
      else if (result !== "passed") facts.add("incomplete");
    }
    if (keys.every(key => facts.has(key))) facts.add("failedAll");
  }
  const rule = catalog.rules.find(item => item.when.every(key => facts.has(key)));
  return { rule, rtt, age: age !== null && !checking ? Math.floor(age / 1000) : null,
    canProbe: running && !facts.has("recovering") && topic !== "files" && topic !== "server" };
}

export default function Troubleshooter(props: Props) {
  const [topic, choose] = useState("");
  const { rule, rtt, age, canProbe } = guidance(topic, props);
  const links: Record<string, [Tab, string]> = {
    apps: ["applications", t("Открыть приложения")], home: ["connect", t("Перейти к подключению")],
    settings: ["settings", t("Открыть настройки")], files: ["files", t("Открыть файлы")],
    servers: ["servers", t("Открыть серверы")], speed: ["speed", t("Перейти к замеру скорости")],
  };
  const link = rule && links[rule.action];
  return <details className="privacyCard troubleshoot">
    <summary><CircleHelp size={18}/>{t("Что-то не работает?")}<ChevronDown size={17}/></summary>
    <p>{t("Выберите, что случилось")}</p>
    <div className="symptoms">{Object.entries(catalog.topics).map(([id, name]) =>
      (id !== "files" || props.filesAvailable) && <button key={id} aria-pressed={topic === id}
        onClick={() => choose(id)}>{t(name)}</button>)}</div>
    {topic && rule && <section className="advice">
      <div role="status"><h3>{t(rule.title)}</h3><p>{t(rule.step)}</p></div>
      {canProbe && !props.checking && <p>{age === null ? t("Проверка отправит тестовые запросы через туннель. Настройки останутся прежними.")
        : t("Проверено {0} с назад", age) + " · " + t("Ответы через туннель не подтверждают работу конкретного приложения.")}
        {rtt != null && <> {t("Задержка до агента · {0} мс", rtt)}</>}</p>}
      <div className="helpActions">
        {link && <button className="primary" onClick={() => props.onNavigate(link[0])}>{link[1]}</button>}
        {canProbe && <button className={link ? "" : "primary"} disabled={props.checking} onClick={props.onCheck}>
          {props.checking ? t("Проверяем TCP, UDP и DNS…") : age === null ? t("Запустить проверку") : t("Проверить ещё раз")}
        </button>}
      </div>
    </section>}
  </details>;
}
