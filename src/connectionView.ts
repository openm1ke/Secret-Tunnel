import { selectedServer, serverChain, type AppConfig, type BusyAction, type TunnelStatus } from "./appModel";
import type { TrafficPoint } from "./components";
import { t } from "./i18n";

export const sampleLifetime = 10_000;
export const probeLifetime = 120_000;

// A report in the start second could belong to the previous session.
export function currentProbeAge(checked: number | undefined, started: number | null, now: number) {
  if (!checked || !started || Math.floor(checked) <= started) return null;
  const age = now - checked * 1000;
  return age >= -5000 && age <= probeLifetime ? Math.max(0, age) : null;
}

export function sessionInProgress(state: string) {
  return ["running", "starting", "reconnecting", "stopping"].includes(state);
}

export function tunnelCommand(action?: BusyAction) {
  return action === "connect" || action === "restart" || action === "disconnect";
}

/** The controller can acknowledge a command before the next status sample. */
export function connectionView(status: TunnelStatus, busy: BusyAction, fresh: boolean) {
  if (busy === "disconnect") return { phase: "stopping", title: t("Останавливаем…") };
  if (busy === "restart") return { phase: "starting", title: t("Перезапускаем…") };
  if (busy === "connect") return { phase: "starting", title: t("Подключаемся") };
  if (!fresh) return { phase: "unknown", title: t("Нет свежих данных") };
  if (status.state === "reconnecting" && (status.failover?.retry_in_ms ?? 0) > 0)
    return { phase: "waiting", title: t("Ждём повтора") };
  if (status.state === "reconnecting" || (status.state === "running" && status.recovery?.stage === "waiting_ssh"))
    return { phase: "recovering", title: t("Восстанавливаем…") };
  switch (status.state) {
    case "starting": return { phase: "starting", title: t("Подключаемся") };
    case "running": return { phase: "running", title: t("Подключено") };
    case "stopping": return { phase: "stopping", title: t("Останавливаем…") };
    case "failed": return { phase: "error", title: t("Не удалось подключиться") };
    case "stopped": return status.last_error
      ? { phase: "error", title: t("Соединение прервано") }
      : { phase: "stopped", title: t("Отключено") };
    default: return { phase: "unknown", title: t("Проверяем") };
  }
}

// A running plan can differ from the saved profile, including after an automatic switch.
export function connectionRoute(status: TunnelStatus, config: AppConfig) {
  const selected = selectedServer(config);
  const active = sessionInProgress(status.state);
  const live = active && (status.state === "running" || status.state === "stopping");
  const target = (live && status.server_name) || (active && status.failover?.target_name) || selected.name;
  if (live && status.ssh_route?.length) return { target, route: status.ssh_route };
  if (live && status.server_name) return { target, route: [target] };
  const id = active && status.failover?.backup ? config.settings.backup_server_id : selected.id;
  const planned = config.servers.find(item => item.id === id && item.name === target);
  return { target, route: planned ? serverChain(planned, config.servers) : [target] };
}

// The native sampler runs every second and desktop polls every 2.5 seconds.
// Neither a previous session nor a frozen sample should animate a live lane.
export function currentPoint(point: TrafficPoint | undefined, startedAt: number | null, now: number) {
  if (!point || !startedAt || point.ts < startedAt) return;
  const age = now / 1000 - point.ts;
  if (age >= -1 && age < 4) return point;
}

export function connectionHelp(error: string) {
  if (/AGENT_(INCOMPATIBLE|MISSING|NOT_FOUND)/i.test(error))
    return t("Проверьте версию агента в профиле сервера. Для подключения нужен совместимый агент.");
  if (/HOST_KEY|host key|known_hosts|отпечаток|ключ хоста/i.test(error))
    return t("Сверьте отпечаток ключа хоста с данными сервера перед повторной попыткой.");
  if (/AUTH|permission denied|private key|ключ|аутентификац/i.test(error))
    return t("Проверьте имя пользователя и приватный ключ SSH в профиле сервера.");
  if (/timeout|timed out|refused|unreachable|тайм-аут|время ожидания|недоступен/i.test(error))
    return t("Проверьте доступ к сети, адрес сервера и порт SSH.");
  return t("Откройте профиль сервера и запустите проверку SSH.");
}
