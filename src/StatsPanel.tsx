import { t, formatLocale } from "./i18n";
import { useMemo, useState } from "react";
import { ArrowDown, ArrowUp, Trash2 } from "lucide-react";
import { Flag, countryName, formatBitRate, formatBytes } from "./components";

type ChannelTraffic = { app: string | null; rx: number; tx: number };
export type LiveChannel = ChannelTraffic & { rx_bps: number | null; tx_bps: number | null };
export type AppUsage = { name: string; rx: number; tx: number; flows: number };
export type SessionRecord = {
  id: string;
  started_at: number;
  ended_at: number;
  server: string;
  route: string[];
  country: string;
  rx: number;
  tx: number;
  apps: AppUsage[];
  channels?: ChannelTraffic[];
  active: boolean;
};
export type KnownApp = { name: string; executable: string; icon?: string; patterns?: string[] };

const UNATTRIBUTED = "Без перехвата (SOCKS)";
type Period = "today" | "week" | "month" | "all";
const periods: { id: Period; label: string }[] = [
  { id: "today", get label() { return t("Сегодня"); } },
  { id: "week", get label() { return t("7 дней"); } },
  { id: "month", get label() { return t("30 дней"); } },
  { id: "all", get label() { return t("Всё время"); } },
];

function periodStart(period: Period) {
  const now = new Date();
  if (period === "today") return new Date(now.getFullYear(), now.getMonth(), now.getDate()).getTime() / 1000;
  if (period === "week") return Date.now() / 1000 - 7 * 86400;
  if (period === "month") return Date.now() / 1000 - 30 * 86400;
  return 0;
}

export function formatDuration(seconds: number) {
  const s = Math.max(0, Math.round(seconds));
  const days = Math.floor(s / 86400);
  const hours = Math.floor((s % 86400) / 3600);
  const minutes = Math.floor((s % 3600) / 60);
  if (days) return t("{0} д {1} ч", days, hours);
  if (hours) return t("{0} ч {1} мин", hours, minutes);
  if (minutes) return t("{0} мин", minutes);
  return t("{0} с", s);
}

function sessionWhen(session: SessionRecord) {
  const start = new Date(session.started_at * 1000);
  const end = new Date(session.ended_at * 1000);
  const day = start.toLocaleDateString(formatLocale(), { day: "numeric", month: "short" });
  const time = (date: Date) => date.toLocaleTimeString(formatLocale(), { hour: "2-digit", minute: "2-digit" });
  return `${day}, ${time(start)}–${session.active ? t("сейчас") : time(end)}`;
}

/** Engine process names ("Discord Helper (Renderer)", "firefox") matched to
 * the installed application they belong to, the longest name first. */
export function knownAppMatcher<T extends KnownApp>(known: T[]) {
  const normalize = (pattern: string) => (pattern.split(/[\\/]/).pop() || "").toLowerCase().replace(/\.(app|exe)$/, "");
  const entries = known
    .map((app) => ({ app, keys: [app.name.toLowerCase(), normalize(app.executable)] }))
    .sort((a, b) => b.app.name.length - a.app.name.length);
  const exact = new Map<string, T>();
  for (const { app, keys } of entries) {
    for (const key of [...keys, ...(app.patterns ?? []).map(normalize)]) {
      if (key && !exact.has(key)) exact.set(key, app);
    }
  }
  const find = (name: string) => {
    const lower = normalize(name);
    return exact.get(lower) ?? entries.find(({ keys }) => keys.some((key) =>
      key && (lower.startsWith(`${key} `) || lower.startsWith(`${key}.`))))?.app;
  };
  return (name: string): T | undefined => find(name) ?? find(parentName(name));
}

/** Child processes that do not carry their application's name. */
function parentName(name: string) {
  return /^plugin-container$/i.test(name) ? "Firefox" : name.replace(/ Helper( \(.*\))?$/, "").replace(/ \([^()]*\)$/, "");
}

function useAppResolver(known: KnownApp[]) {
  return useMemo(() => {
    const match = knownAppMatcher(known);
    return (name: string): { label: string; icon?: string } => {
      if (name === UNATTRIBUTED) return { label: t("Без привязки к приложению") };
      const app = match(name);
      return app ? { label: app.name, icon: app.icon } : { label: parentName(name) };
    };
  }, [known]);
}

function AppGlyph({ label, icon }: { label: string; icon?: string }) {
  if (icon) return <img className="appIcon small" src={icon} alt="" />;
  return <span className="appIcon small letter" aria-hidden="true">{label.slice(0, 1).toUpperCase()}</span>;
}

function ChannelTable({ channels, resolve }: { channels: LiveChannel[]; resolve: ReturnType<typeof useAppResolver> }) {
  const rate = (value: number | null) => value == null ? "—" : formatBitRate(value);
  return (
    <section className="panel sshChannels">
      <header className="panelHead">
        <h3>{t("Каналы SSH")}</h3>
        <span className="chip">{t("Текущий сеанс")}</span>
      </header>
      <div className="channelScroll">
        <table className="statsTable">
          <thead><tr>
            <th>{t("Канал")}</th>
            <th className="num">{t("Приём сейчас")}</th><th className="num">{t("Отправка сейчас")}</th>
            <th className="num">{t("Скачано")}</th><th className="num">{t("Отправлено")}</th>
          </tr></thead>
          <tbody>
            {channels.map(({ app, rx, tx, rx_bps, tx_bps }, i) => {
              const { label, icon } = app ? resolve(app) : { label: t("Основной SSH"), icon: undefined };
              return (
                <tr key={i} title={app ?? label}>
                  <td><span className="statsApp">
                    <AppGlyph label={label} icon={icon} />
                    <span className="statsAppText"><strong>{label}</strong></span>
                  </span></td>
                  <td className={rx_bps ? "num rx" : "num"}>{rate(rx_bps)}</td>
                  <td className={tx_bps ? "num tx" : "num"}>{rate(tx_bps)}</td>
                  <td className="num">{formatBytes(rx)}</td><td className="num">{formatBytes(tx)}</td>
                </tr>
              );
            })}
          </tbody>
        </table>
      </div>
      <p className="panelIntro">{t("При сбое выделенного канала трафик программы учитывается в основном SSH. В общих итогах каждый байт учтён один раз.")}</p>
    </section>
  );
}

export default function StatsPanel({ sessions, known, channels, onClear }: { sessions: SessionRecord[]; known: KnownApp[]; channels?: LiveChannel[]; onClear: () => void }) {
  const [period, setPeriod] = useState<Period>("week");
  const [confirming, setConfirming] = useState(false);
  const resolve = useAppResolver(known);
  const from = periodStart(period);
  const shown = sessions.filter((session) => session.ended_at >= from || session.active).sort((a, b) => b.started_at - a.started_at);
  const totals = shown.reduce((sum, s) => ({ rx: sum.rx + s.rx, tx: sum.tx + s.tx, time: sum.time + Math.max(0, s.ended_at - s.started_at) }), { rx: 0, tx: 0, time: 0 });

  const apps = useMemo(() => {
    const byApp = new Map<string, { label: string; icon?: string; rx: number; tx: number; flows: number; sessions: number; raw: Set<string> }>();
    for (const session of shown) {
      const seen = new Set<string>();
      for (const usage of session.apps) {
        const { label, icon } = resolve(usage.name);
        const entry = byApp.get(label) ?? { label, icon, rx: 0, tx: 0, flows: 0, sessions: 0, raw: new Set<string>() };
        entry.rx += usage.rx;
        entry.tx += usage.tx;
        entry.flows += usage.flows;
        entry.raw.add(usage.name);
        if (!seen.has(label)) {
          entry.sessions += 1;
          seen.add(label);
        }
        byApp.set(label, entry);
      }
    }
    return [...byApp.values()].sort((a, b) => b.rx + b.tx - (a.rx + a.tx));
  }, [shown.map((s) => `${s.id}:${s.rx}:${s.tx}`).join("|"), resolve]);
  const topApp = apps.find((app) => !app.raw.has(UNATTRIBUTED));
  const maxApp = Math.max(1, ...apps.map((app) => app.rx + app.tx));

  return (
    <section className="statsPage">
      <header className="panelHead">
        <div>
          <p className="panelIntro">{t("История сеансов, названия программ и объёмы трафика хранятся только на этом компьютере.")}</p>
        </div>
        <div className="segmented" role="group" aria-label={t("Период")}>
          {periods.map((item) => (
            <button key={item.id} aria-pressed={period === item.id} className={period === item.id ? "on" : ""} onClick={() => setPeriod(item.id)}>{item.label}</button>
          ))}
        </div>
      </header>

      <div className="metrics statsTotals">
        <div className="metric"><span>{t("Скачано")}</span><strong className="rx">{formatBytes(totals.rx)}</strong></div>
        <div className="metric"><span>{t("Отправлено")}</span><strong className="tx">{formatBytes(totals.tx)}</strong></div>
        <div className="metric"><span>{t("Сеансов")}</span><strong>{shown.length}</strong></div>
        <div className="metric"><span>{t("Время в туннеле")}</span><strong>{formatDuration(totals.time)}</strong></div>
      </div>

      {channels && channels.length > 1 && <ChannelTable channels={channels} resolve={resolve} />}

      <div className="statsColumns">
        <section className="panel">
          <header className="panelHead">
            <h3>{t("Приложения")}</h3>
            {topApp && <span className="chip">{t("Больше всего: ")}{topApp.label}</span>}
          </header>
          {apps.length === 0 ? (
            <p className="emptyHint">{t("За этот период трафика по приложениям нет. Он появится, когда программы пойдут через туннель: с перехватом приложений или через прокси в их настройках.")}</p>
          ) : (
            <table className="statsTable">
              <thead><tr><th>{t("Программа")}</th><th className="num">{t("Скачано")}</th><th className="num">{t("Отправлено")}</th><th className="num">{t("Соединений")}</th></tr></thead>
              <tbody>
                {apps.map((app) => (
                  <tr key={app.label} title={[...app.raw].join(", ")}>
                    <td>
                      <span className="statsApp">
                        <AppGlyph label={app.label} icon={app.icon} />
                        <span className="statsAppText">
                          <strong>{app.label}</strong>
                          <i className="share" style={{ width: `${Math.max(2, ((app.rx + app.tx) / maxApp) * 100)}%` }} aria-hidden="true" />
                          {app.raw.has(UNATTRIBUTED) && <small>{t("Прямой SOCKS или неизвестная программа")}</small>}
                        </span>
                      </span>
                    </td>
                    <td className="num rx">{formatBytes(app.rx)}</td>
                    <td className="num tx">{formatBytes(app.tx)}</td>
                    <td className="num">{app.flows}</td>
                  </tr>
                ))}
              </tbody>
            </table>
          )}
        </section>

        <section className="panel">
          <header className="panelHead">
            <h3>{t("Сеансы")}</h3>
            {sessions.some((session) => !session.active) && (
              confirming ? (
                <span className="confirmRow">
                  <span>{t("Удалить историю?")}</span>
                  <button className="danger" onClick={() => { setConfirming(false); onClear(); }}><Trash2 size={14} />{t("Удалить")}</button>
                  <button className="ghost" onClick={() => setConfirming(false)}>{t("Отмена")}</button>
                </span>
              ) : (
                <button className="ghost" onClick={() => setConfirming(true)}><Trash2 size={14} />{t("Очистить историю")}</button>
              )
            )}
          </header>
          {shown.length === 0 ? (
            <p className="emptyHint">{t("За этот период сеансов не было.")}</p>
          ) : (
            <ol className="sessionList" tabIndex={0} aria-label={t("Сеансы")}>
              {shown.map((session) => {
                const grouped = new Map<string, { label: string; icon?: string; rx: number; tx: number }>();
                for (const usage of session.apps) {
                  if (usage.name === UNATTRIBUTED) continue;
                  const { label, icon } = resolve(usage.name);
                  const entry = grouped.get(label) ?? { label, icon, rx: 0, tx: 0 };
                  entry.rx += usage.rx;
                  entry.tx += usage.tx;
                  grouped.set(label, entry);
                }
                const top = [...grouped.values()].sort((a, b) => b.rx + b.tx - (a.rx + a.tx)).slice(0, 3);
                const route = session.route.length > 1 ? session.route.join(" → ") : session.server;
                const country = countryName(session.country, "");
                return (
                  <li key={session.id} className={session.active ? "session live" : "session"}>
                    <div className="sessionTop">
                      <span className="sessionWhen">{sessionWhen(session)}</span>
                      {session.active && <span className="chip good">{t("идёт сейчас")}</span>}
                      <span className="sessionDuration">{formatDuration(session.ended_at - session.started_at)}</span>
                    </div>
                    <div className="sessionRoute">
                      {route}{session.country && <> · <Flag code={session.country} label={country} /> {country}</>}
                    </div>
                    <div className="sessionBottom">
                      <span className="totals"><span><ArrowDown size={12} />{formatBytes(session.rx)}</span><span><ArrowUp size={12} />{formatBytes(session.tx)}</span></span>
                      <span className="sessionApps">
                        {top.map((app) => (
                          <span key={app.label} className="sessionApp" title={`${app.label}: ↓ ${formatBytes(app.rx)} ↑ ${formatBytes(app.tx)}`}><AppGlyph label={app.label} icon={app.icon} />{app.label}</span>
                        ))}
                      </span>
                    </div>
                    {!session.active && session.channels && session.channels.length > 1 && (
                      <details className="sessionChannels">
                        <summary>{t("Трафик по каналам SSH")}</summary>
                        {session.channels.map(({ app, rx, tx }, i) => (
                          <div key={i}>
                            <span>{app ? resolve(app).label : t("Основной SSH")}</span>
                            <span className="rx">↓ {formatBytes(rx)}</span>
                            <span className="tx">↑ {formatBytes(tx)}</span>
                          </div>
                        ))}
                      </details>
                    )}
                  </li>
                );
              })}
            </ol>
          )}
        </section>
      </div>
    </section>
  );
}
