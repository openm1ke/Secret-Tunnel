import { t } from "./i18n";
import { formatBytes } from "./components";

type Queues = { send_bytes: number; send_budget: number; receive_bytes: number; receive_budget: number };
export type TransportHealthSnapshot = {
  heartbeat: "unavailable" | "checking" | "confirmed" | "stale";
  ack_age_ms: number | null; rtt_ms: number | null; pending_ms: number | null; timeout_ms: number;
  payload_age_ms: number | null; active_flows: number; flow_limit: number; rejected_total: number;
  queues: Queues; peer: { fresh: boolean; sample_age_ms: number | null; queues: Queues } | null;
};

function age(ms: number | null) {
  return ms === null ? t("Нет данных в этом сеансе") : ms < 1000 ? t("Менее секунды назад") : t("{0} с назад", Math.floor(ms / 1000));
}
function confirmation(snapshot: TransportHealthSnapshot) {
  switch (snapshot.heartbeat) {
    case "confirmed": return t("Получены");
    case "checking": return t("Ожидаем первое");
    case "stale": return t("Нет свежего подтверждения");
    default: return t("Недоступны");
  }
}
function queue(q: Queues) {
  return t("отправка {0} / {1}, приём {2} / {3}", formatBytes(q.send_bytes), formatBytes(q.send_budget), formatBytes(q.receive_bytes), formatBytes(q.receive_budget));
}
function Channel({ label, snapshot }: { label: string; snapshot: TransportHealthSnapshot }) {
  return <section className="transportChannel" aria-label={label}>
    <h4>{label}</h4>
    <dl>
      <div><dt>{t("Подтверждения heartbeat")}</dt><dd className={snapshot.heartbeat === "stale" ? "connectionError" : ""}>{confirmation(snapshot)}
        {snapshot.rtt_ms !== null && t(" · RTT {0} мс", snapshot.rtt_ms)}</dd></div>
      {snapshot.ack_age_ms !== null && <div><dt>{t("Последнее подтверждение")}</dt><dd>{age(snapshot.ack_age_ms)}</dd></div>}
      <div><dt>{t("Последние данные")}</dt><dd>{age(snapshot.payload_age_ms)}</dd></div>
      <div><dt>{t("Соединения")}</dt><dd>{t("{0} из {1}", snapshot.active_flows, snapshot.flow_limit)}</dd></div>
      <div><dt>{t("Очередь клиента")}</dt><dd>{queue(snapshot.queues)}</dd></div>
      <div><dt>{t("Очередь агента")}</dt><dd>{snapshot.peer?.fresh ? queue(snapshot.peer.queues)
        : snapshot.peer ? t("Показатели агента устарели") : t("Ещё не получены")}</dd></div>
      {snapshot.rejected_total > 0 && <div><dt>{t("Отказов по лимиту за сеанс")}</dt><dd>{snapshot.rejected_total}</dd></div>}
    </dl>
  </section>;
}

export default function TransportHealth({ main, priority, route }: {
  main: TransportHealthSnapshot; priority?: TransportHealthSnapshot | null; route: string[];
}) {
  return <details className="transportHealth">
    <summary>{t("Диагностика туннеля")} · {confirmation(main)}</summary>
    {route.length > 0 && <p className="fieldNote">{t("Маршрут сеанса: {0}", route.join(" → "))}</p>}
    <div className="transportChannels">
      <Channel label={t("Основной SSH")} snapshot={main} />
      {priority && <Channel label={t("Отдельный SSH приложения")} snapshot={priority} />}
    </div>
    <p className="fieldNote">{t("Heartbeat проверяет ответ агента, а не доступность сайтов. Время данных учитывает все потоки туннеля, включая проверки. Простой без данных — нормальное состояние.")}</p>
  </details>;
}
