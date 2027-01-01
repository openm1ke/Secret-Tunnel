import { useEffect, useState, type ReactNode } from "react";
import { invoke } from "@tauri-apps/api/core";
import {
  ArrowDownLeft, ArrowUpRight, ChevronDown, Clock3, Play, RotateCw, Server, Square, WandSparkles,
} from "lucide-react";
import { selectedProxy, selectedServer, serverChain, type Tab } from "./appModel";
import { formatBitRate, maskAddresses, RouteRibbon, type RouteNode } from "./components";
import type { useDesktopState } from "./hooks/useDesktopState";
import { connectionHelp, connectionRoute, connectionView, currentPoint, sessionInProgress, tunnelCommand } from "./connectionView";
import { t, translateMessage } from "./i18n";
import OverviewSummary, { type AppCounts } from "./OverviewSummary";
import RecoveryStatus from "./RecoveryStatus";
import TunnelScene from "./TunnelScene";

type Props = {
  desktop: ReturnType<typeof useDesktopState>;
  device: string;
  onNavigate: (tab: Tab) => void;
  onSetup: () => void;
  onImport: () => void;
  appCounts?: AppCounts;
  interceptionAction: ReactNode;
  children: ReactNode;
};

function useSessionClock(running: boolean) {
  const [now, setNow] = useState(Date.now);
  useEffect(() => {
    if (!running) return;
    let timer: number | undefined;
    function resume() {
      window.clearInterval(timer);
      if (document.hidden) return;
      setNow(Date.now());
      timer = window.setInterval(() => setNow(Date.now()), 1000);
    }
    resume();
    document.addEventListener("visibilitychange", resume);
    return () => {
      window.clearInterval(timer);
      document.removeEventListener("visibilitychange", resume);
    };
  }, [running]);
  return now;
}

function duration(seconds: number) {
  const total = Math.max(0, Math.floor(seconds));
  return [Math.floor(total / 3600), Math.floor(total / 60) % 60, total % 60]
    .map(n => String(n).padStart(2, "0")).join(":");
}

export default function OverviewPanel({ desktop, device, onNavigate, onSetup, onImport, appCounts, interceptionAction, children }: Props) {
  const { config, status, busy, fresh, sampledAt, redirect, runAction, mutateConfig, traffic,
    message, unavailable, refreshAll } = desktop;
  const [detailsOpen, setDetailsOpen] = useState(false);
  const selected = selectedServer(config);
  const proxy = selectedProxy(config);
  const active = sessionInProgress(status.state);
  const { phase, title } = connectionView(status, busy, fresh);
  const running = phase === "running";
  const now = useSessionClock(running || phase === "waiting");
  const point = running ? currentPoint(traffic[traffic.length - 1], status.started_at, now) : undefined;
  const failover = active && status.failover?.enabled ? status.failover : null;
  const { target, route } = connectionRoute(status, config);
  const retryMs = phase === "waiting" ? status.failover?.retry_in_ms : 0;
  const nextTry = retryMs && sampledAt != null
    ? Math.max(1, Math.ceil((retryMs - (performance.now() - sampledAt)) / 1000)) : null;
  const nodes: RouteNode[] = [
    { label: device, kind: "device" },
    ...(route ?? []).filter(Boolean).map((label, index, all) =>
      ({ label, kind: index === all.length - 1 ? "exit" as const : "hop" as const })),
    { label: t("Интернет"), kind: "internet" },
  ];
  const pending = tunnelCommand(busy);
  const commandError = message?.error && tunnelCommand(message.action) ? message.text : "";
  const failure = (phase === "error" && status.last_error) || commandError;
  const explain = (text: string) => config.settings.hide_sensitive ? maskAddresses(translateMessage(text)) : translateMessage(text);
  const ready = sampledAt !== null;
  const noServer = fresh && !selected.id && !active;
  const noProxy = fresh && !proxy.id && !active;
  function request(action: "connect" | "disconnect" | "restart") {
    const command = { connect: "start_tunnel", disconnect: "stop_tunnel", restart: "restart_tunnel" }[action];
    void runAction(action, async () => {
      // Acknowledgements describe a request. Only the next snapshot can show success.
      await invoke(command);
    });
  }
  return <section className="connect">
    <div className="connectionPanel">
      <div className="hero" data-phase={phase}>
        <TunnelScene phase={phase} receiving={!!point && point.rx_bps > 0} sending={!!point && point.tx_bps > 0}/>
        <div className="heroMain">
          <h2 role="status">{!ready && !unavailable ? t("Проверяем") : noServer ? t("Добавьте сервер") : title}</h2>
          {noServer ? <>
            <p>{t("Начните с настройки SSH или импортируйте готовый профиль.")}</p>
            <div className="heroActions">
              <button className="primary" onClick={onSetup}><WandSparkles size={18}/>{t("Мастер настройки")}</button>
              <button onClick={onImport}>{t("Импортировать")}</button>
            </div>
          </> : <>
            <div className="routePicker">
              <label className="overviewServerPicker" title={active ? t("Чтобы сменить сервер, остановите туннель.") : selected.name}>
                <Server size={17} aria-hidden="true"/>
                <select aria-label={t("Сервер")} value={active ? "current" : selected.id} disabled={active || busy !== null || !fresh}
                  onChange={event => {
                    const id = event.target.value;
                    void runAction("save", async () => { await mutateConfig("select_server", { id }); });
                  }}>
                  {active ? <option value="current">{target}</option> : config.servers.map(server => {
                    const path = serverChain(server, config.servers);
                    return <option key={server.id} value={server.id}>{server.name}{path && path.length > 1 ? " · " + t("через ") + path.slice(0, -1).join(" → ") : ""}</option>;
                  })}
                </select>
                {!active && <ChevronDown size={16} aria-hidden="true"/>}
              </label>
              {route ? <RouteRibbon nodes={nodes} state={running ? "up" : "down"}/> :
                <button className="quietDanger" onClick={() => onNavigate("servers")}>{t("Проверьте цепочку SSH")}</button>}
            </div>
            <div className="heroActions">
              <button className="primary tunnelAction" disabled={busy !== null || !ready || (!fresh && !active) || status.state === "stopping" || noProxy}
                onClick={() => request(active ? "disconnect" : "connect")}>
                {active ? <Square size={16} fill="currentColor"/> : <Play size={18} fill="currentColor"/>}
                {active ? t("Стоп") : t("Старт")}
              </button>
              <button className="restartButton" title={t("Перезапуск")} aria-label={t("Перезапуск")}
                disabled={busy !== null || !fresh || !selected.id || !proxy.id || status.state === "stopping"}
                onClick={() => request("restart")}><RotateCw size={19}/></button>
            </div>
          </>}
        </div>
      </div>
      <div className="overviewRates" aria-label={t("Трафик сейчас")}>
        <div><span><ArrowDownLeft size={17}/>{t("Приём")}</span><strong>{point ? formatBitRate(point.rx_bps) : "—"}</strong></div>
        <div><span><ArrowUpRight size={17}/>{t("Отправка")}</span><strong>{point ? formatBitRate(point.tx_bps) : "—"}</strong></div>
        <div><span><Clock3 size={16}/>{t("Время соединения")}</span>
          <strong>{running && status.started_at ? duration(now / 1000 - status.started_at) : "—"}</strong></div>
      </div>
    </div>
    {noProxy && !noServer && <div className="connectionFeedback notice">
      {t("Для запуска добавьте локальный прокси.")}
      <button onClick={() => onNavigate("proxies")}>{t("Локальный прокси")}</button>
    </div>}
    {unavailable && <div className="connectionFeedback notice" role="status">
      <div>
        <span>{t("Не удалось обновить состояние. Проверьте его ещё раз.")}</span>
        {desktop.pollError && <details><summary>{t("Подробности")}</summary>{explain(desktop.pollError)}</details>}
      </div>
      <button onClick={() => void refreshAll()}>{t("Повторить")}</button>
    </div>}
    {(phase === "error" || commandError) && !pending && <div className="connectionFeedback notice bad" role="alert">
      <div>
        <span>{message?.action === "disconnect" && commandError ? t("Не удалось остановить туннель. Проверьте состояние и повторите попытку.")
          : connectionHelp(failure)}</span>
        {failure && <details><summary>{t("Подробности")}</summary>{explain(failure)}</details>}
      </div>
      {message?.action !== "disconnect" && <button onClick={() => onNavigate("servers")}>{t("Проверить профиль")}</button>}
    </div>}
    {fresh && (failover || nextTry) && <div className="connectionFeedback notice info" role="status">
      {failover && <strong>{failover.backup ? t("Резервный маршрут") : t("Основной маршрут")}: {failover.target_name}</strong>}
      {nextTry && <span>{t("Следующая попытка через {0} с", nextTry)}</span>}
      {failover && <span>{t("Переключений: {0}", failover.switches)}</span>}
    </div>}
    {fresh && <RecoveryStatus recovery={status.recovery}/>}
    <OverviewSummary appCounts={appCounts} status={status} redirect={redirect} fresh={fresh} hideAddresses={config.settings.hide_sensitive}
      guardRequested={Boolean(redirect.platform === "macos" ? config.settings.macos_app_guard : config.settings.windows_app_guard)}
      onApplications={() => onNavigate("applications")} onPrivacy={() => onNavigate("privacy")}>
      {interceptionAction}
    </OverviewSummary>
    <details className="overviewDetails" onToggle={event => setDetailsOpen(event.currentTarget.open)}>
      <summary>{t("Технические сведения и проверки")}</summary>
      {detailsOpen && children}
    </details>
  </section>;
}
