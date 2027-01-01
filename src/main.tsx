import { AppSettings, InstalledApp, Leak, Followed, Tab, selectedServer, selectedProxy, serverChain, maskValue } from "./appModel";
import SettingsPanel, { type Appearance, type Accent } from "./SettingsPanel";
import ServerProfilesPanel from "./ServerProfilesPanel";
import { AppDetails, AppInfoButton, SetupProgress } from "./ApplicationStatus";
import ApplicationControls from "./ApplicationControls";
import ProxyProfilesPanel from "./ProxyProfilesPanel";
import { useDesktopState } from "./hooks/useDesktopState";
import { useProfileEditors } from "./hooks/useProfileEditors";
import { t, translateMessage, formatLocale, getLanguage, useLanguage } from "./i18n";
import DomainsPanel from "./DomainsPanel";
import SetupWizard from "./SetupWizard";
import HostingCatalog from "./HostingCatalog";
import ProfileTransfer from "./ProfileTransfer";
import StatsPanel, { SessionRecord, knownAppMatcher } from "./StatsPanel";
import SpeedPanel, { SpeedLive, SpeedRun, emptyLive } from "./SpeedPanel";
import AboutPanel, { Release, UpdateDownload } from "./AboutPanel";
import PrivacyPanel from "./PrivacyPanel";
import FilesPanel from "./FilesPanel";
import ServerMonitorPanel from "./ServerMonitorPanel";
import ConnectionHealth from "./ConnectionHealth";
import OverviewPanel from "./OverviewPanel";
import { connectionRoute, connectionView, sessionInProgress, tunnelCommand } from "./connectionView";
import { WorkspaceNavigation, WorkspaceSubnav, workspaceTitle } from "./WorkspaceNavigation";
import React, { lazy, Suspense, useCallback, useEffect, useLayoutEffect, useMemo, useRef, useState } from "react";
import ReactDOM from "react-dom/client";
import { invoke } from "@tauri-apps/api/core";
import { listen } from "@tauri-apps/api/event";
import { open } from "@tauri-apps/plugin-dialog";
import { getCurrentWindow } from "@tauri-apps/api/window";
import {
  ArrowDown,
  ArrowLeft,
  ArrowUp,
  ScrollText,
  Columns2,
  Table2,
  Check,
  CircleStop,
  Copy,
  Eye,
  EyeOff,
  FolderOpen,
  LayoutGrid,
  Play,
  Plus,
  RefreshCcw,
  Save,
  Search,
} from "lucide-react";
import TunnelMark from "./TunnelMark";
import {
  Flag,
  LogDock,
  TrafficChart,
  countryName,
  formatBytes,
  maskAddresses,
} from "./components";
import "./styles.css";
import "./overview.css";

const TerminalPanel = lazy(() => import("./TerminalPanel"));
const appearanceKey = "secret-tunnel.appearance";

function readAppearance(): Appearance {
  try {
    const saved = localStorage.getItem(appearanceKey);
    if (saved === "light" || saved === "dark") return saved;
  } catch { /* use the system appearance when storage is unavailable */ }
  return "system";
}

const normalizeAppPattern = (value: string) => value.trim().replace(/\//g, "\\").toLowerCase();
/** Every rule an application contributes, including its helpers. */
const appAliases = (app: InstalledApp) => (app.source === "macos" ? app.patterns : [...app.patterns, app.executable.split(/[\\/]/).pop() || ""]).map(normalizeAppPattern);
/** Rules that mean the application itself is selected. On macOS helper IDs
 * such as Sparkle's or Mozilla's are shared by many applications, so only the
 * bundle's own identifier counts. */
const appOwnKeys = (app: InstalledApp) => (app.source === "macos" && app.primary ? [normalizeAppPattern(app.primary)] : appAliases(app));
type CopyField = "proxy-ip" | "server-host" | "ipinfo-token" | "logs" | null;
function dedupePatterns(patterns: string[]) {
  return [...new Map(patterns.filter((pattern) => pattern.trim()).map((pattern) => [normalizeAppPattern(pattern), pattern.trim()])).values()];
}

function plural(count: number, one: string, few: string, many: string) {
  if (getLanguage() === "en") return count === 1 ? one : few;
  const mod10 = count % 10;
  const mod100 = count % 100;
  if (mod10 === 1 && mod100 !== 11) return one;
  if (mod10 >= 2 && mod10 <= 4 && (mod100 < 12 || mod100 > 14)) return few;
  return many;
}

type AppView = "tiles" | "table" | "cards";
const appViews: { id: AppView; title: string; hint: string }[] = [
  { id: "tiles", get title() { return t("Плитки"); }, get hint() { return t("Компактные плитки: значок, название, папка"); } },
  { id: "table", get title() { return t("Таблица"); }, get hint() { return t("Путь, число процессов, трафик и дата включения в одну строку"); } },
  { id: "cards", get title() { return t("Карточки"); }, get hint() { return t("Крупные карточки с путём, трафиком за 30 дней и датой включения"); } },
];
const formatDay = (epoch: number) => new Date(epoch * 1000).toLocaleDateString(formatLocale(), { day: "numeric", month: "short", year: "numeric" });

function appSubtitle(app: InstalledApp) {
  if (app.source === "manual") return t("добавлено вручную");
  const helpers = app.patterns.length - 1;
  const place = app.executable.startsWith("/System/") ? t("Системное") : app.executable.startsWith("/Applications/") ? t("Программы") : app.executable.replace(/[\\/][^\\/]+$/, "");
  return helpers > 0 ? `${place} · +${helpers} ${plural(helpers, t("процесс"), t("процесса"), t("процессов"))}` : place;
}

function AppIcon({ app, icon }: { app: InstalledApp; icon?: string }) {
  if (icon) return <img className="appIcon" src={icon} alt="" />;
  return <span className="appIcon letter" aria-hidden="true">{app.name.slice(0, 1).toUpperCase()}</span>;
}

function App() {
  const [language] = useLanguage();
  useEffect(() => {
    document.documentElement.lang = language;
    invoke("set_ui_language", { language }).catch(() => undefined);
  }, [language]);
  const [terminalVisited, setTerminalVisited] = useState(false);
  const [activeTab, showTab] = useState<Tab>("connect");
  type Visit = { tab: Tab; scroll: number };
  const [trail, setTrail] = useState<Visit[]>([]);
  const restoreScroll = useRef(0);
  const setActiveTab = useCallback((tab: Tab) => {
    setTrail([]);
    showTab(tab);
  }, []);
  function openDetail(tab: Tab) {
    const visit = { tab: activeTab, scroll: workspace.current?.scrollTop ?? 0 };
    setTrail(previous => [...previous, visit]);
    showTab(tab);
  }
  function goBack() {
    const visit = trail[trail.length - 1];
    if (!visit) return;
    restoreScroll.current = visit.scroll;
    setTrail(trail.slice(0, -1));
    showTab(visit.tab);
  }
  const [journalOpen, setJournalOpen] = useState(false);
  const workspace = useRef<HTMLDivElement>(null);
  useLayoutEffect(() => {
    workspace.current?.scrollTo(0, restoreScroll.current);
    restoreScroll.current = 0;
  }, [activeTab]);
  useEffect(() => {
    const updateVisibility = () => document.documentElement.toggleAttribute("data-hidden", document.hidden);
    updateVisibility();
    document.addEventListener("visibilitychange", updateVisibility);
    return () => document.removeEventListener("visibilitychange", updateVisibility);
  }, []);
  useEffect(() => { if (activeTab === "terminal") setTerminalVisited(true); }, [activeTab]);
  const [filesAvailable, setFilesAvailable] = useState(false);
  const [filesOperating, setFilesOperating] = useState(false);
  useEffect(() => {
    invoke<boolean>("desktop_files_available").then(setFilesAvailable).catch(() => undefined);
  }, []);

  const [appearance, setAppearance] = useState<Appearance>(readAppearance);
  const [accent, setAccent] = useState<Accent>(() => {
    try { const value=localStorage.getItem("secret-tunnel.accent"); if(value==="graphite" || value==="warm")return value; } catch { /* session-only preference */ }
    return "blue";
  });
  useLayoutEffect(() => {
    document.documentElement.dataset.accent=accent;
    try { localStorage.setItem("secret-tunnel.accent",accent); } catch { /* session-only preference */ }
  },[accent]);

  useLayoutEffect(() => {
    const system = window.matchMedia("(prefers-color-scheme: dark)");
    const apply = () => {
      document.documentElement.dataset.theme = appearance === "system" ? (system.matches ? "dark" : "light") : appearance;
    };
    apply();
    system.addEventListener("change", apply);
    return () => system.removeEventListener("change", apply);
  }, [appearance]);

  useEffect(() => {
    try {
      localStorage.setItem(appearanceKey, appearance);
    } catch { /* the appearance still applies for this session */ }
    // Web previews don't have a native title bar.
    try {
      getCurrentWindow().setTheme(appearance === "system" ? null : appearance).catch(() => undefined);
    } catch { /* Tauri window metadata is unavailable */ }
  }, [appearance]);

  const desktop = useDesktopState();
  const { config, status, sampledAt, traffic, logs, redirect, fresh, busy, message, setMessage, notify,
    settingsDraft, settings: settingsEditor, updateSettings, persistSettings, persistApplications,
    getConfig, mutateConfig, reloadConfig, refreshAll, runAction } = desktop;
  const profiles = useProfileEditors(desktop);
  const openServerDraft = profiles.server.open;
  const [scannedApps, setScannedApps] = useState<InstalledApp[]>([]);
  const [addedApps, setAddedApps] = useState<InstalledApp[]>([]);
  const [appIcons, setAppIcons] = useState<Record<string, string>>({});
  const [appsScanning, setAppsScanning] = useState(false);
  const [appsError, setAppsError] = useState("");
  const [appSearch, setAppSearch] = useState("");
  const [appEditEpoch, setAppEditEpoch] = useState(0);
  const [appApplyState, setAppApplyState] = useState<"idle" | "saving" | "saved" | "error">("idle");
  const [appApplyError, setAppApplyError] = useState("");
  const [routeEditSession, setRouteEditSession] = useState<number | null>(null);
  const latestAppEdit = useRef(0);
  function applicationChanged() { setAppApplyState("saving"); setAppEditEpoch(value => value + 1); }
  const [sessions, setSessions] = useState<SessionRecord[]>([]);
  const [speedLive, setSpeedLive] = useState<SpeedLive>(emptyLive);
  const [speedHistory, setSpeedHistory] = useState<SpeedRun[]>([]);
  const [leaks, setLeaks] = useState<Leak[]>([]);
  const [followed, setFollowed] = useState<Followed[]>([]);
  const [selectedAppsOnly, setSelectedAppsOnly] = useState(false);
  const [appView, setAppView] = useState<AppView>(() => {
    try { const saved = localStorage.getItem("secret-tunnel.app-view"); return saved === "table" || saved === "cards" ? saved : "tiles"; } catch { return "tiles"; }
  });
  const [appMenu, setAppMenu] = useState<{ app: InstalledApp; x: number; y: number } | null>(null);
  const appMenuRef = useRef<HTMLDivElement>(null);
  const [appTip, setAppTip] = useState<{ app: InstalledApp; x: number; y: number } | null>(null);
  const appTipTimer = useRef<number>();
  const [release, setRelease] = useState<Release | null>(null);
  const [updatePrompt, setUpdatePrompt] = useState<Release | null>(null);
  const [setupServer, setSetupServer] = useState("");
  const [detailApp, setDetailApp] = useState<InstalledApp | null>(null);
  const [historyAt, setHistoryAt] = useState<number | null>(null);
  const [setupOpen, setSetupOpen] = useState(false);
  const [setupPurchased, setSetupPurchased] = useState(false);
  const [transfer, setTransfer] = useState<{ serverId: string | null; invitationOnly?: boolean; driveTarget?: string } | null>(null);
  const [driveServerSelection, setDriveServerSelection] = useState<string | null>(null);
  const [copiedField, setCopiedField] = useState<CopyField>(null);
  const appScanInFlightRef = useRef(false);
  const appsLoadedRef = useRef(false);
  const iconRequestsRef = useRef(new Set<string>());

  const installedApps = useMemo(() => {
    const scannedIds = new Set(scannedApps.map((app) => app.id));
    return [...scannedApps, ...addedApps.filter((app) => !scannedIds.has(app.id))];
  }, [scannedApps, addedApps]);
  const currentServer = useMemo(() => selectedServer(config), [config]);
  const chain = serverChain(currentServer, config.servers) ?? [currentServer.name];
  const currentProxy = useMemo(() => selectedProxy(config), [config]);
  const { phase, title: connectionTitle } = connectionView(status, busy, fresh);
  const { target } = connectionRoute(status, config);
  const connected = fresh && status.state === "running";
  const pendingRoutes = connected && routeEditSession === (status.started_at ?? 0);
  const sessionActive = sessionInProgress(status.state);
  const isMac = redirect.platform === "macos";
  // Before the first status arrives the browser's guess names the device.
  const deviceLabel = isMac || (redirect.platform === "unknown" && navigator.userAgent.includes("Mac")) ? t("Этот Mac")
    : redirect.platform === "windows" || navigator.userAgent.includes("Windows") ? t("Этот ПК") : t("Этот компьютер");
  const redirectActive = redirect.running || redirect.starting;
  const windowsRouteMode = redirect.platform === "windows" ? settingsDraft.windows_route_mode ?? "selected" : "selected";
  const windowsTun = windowsRouteMode === "tun";
  const redirectComponentReady = windowsTun ? redirect.tun_available === true : redirect.component_available;
  const systemDnsRequested = redirect.platform === "windows" && Boolean(settingsDraft.windows_system_dns);
  const systemDnsProtected = Boolean(redirect.system_dns_protected);
  const redirectSupported = isMac || redirect.platform === "windows";
  const showPriorityChoices = redirectSupported && !windowsTun;
  const canRedirect = redirectSupported && connected && !redirectActive && redirectComponentReady &&
    (!redirect.requires_administrator || redirect.administrator);
  const showSensitive = !config.settings.hide_sensitive;
  const displayMessage = (text: string) => showSensitive ? translateMessage(text) : maskAddresses(translateMessage(text));
  const inlineError = message?.error && (
    (activeTab === "connect" && tunnelCommand(message.action)) ||
    (activeTab === "applications" && message.text === appApplyError)
  );
  const visibleIp = showSensitive ? status.ip || "—" : maskValue(status.ip);
  const country = countryName(status.country_code, status.country_name);
  const latest = traffic[traffic.length - 1];
  const latestPing = [...traffic].reverse().find((point) => point.latency_ms !== null)?.latency_ms ?? null;
  const selectedPatterns = new Set(settingsDraft.redirect_processes.map(normalizeAppPattern));
  const isAppSelected = (app: InstalledApp) => appOwnKeys(app).some((pattern) => selectedPatterns.has(pattern));
  const appChoices = useMemo(() => {
    const known = new Set(installedApps.flatMap(appAliases));
    const custom = settingsDraft.redirect_processes.filter((pattern) => pattern && !known.has(normalizeAppPattern(pattern)))
      .map((pattern) => ({ id: normalizeAppPattern(pattern), name: pattern.split(/[\\/]/).pop()?.replace(/\.exe$/i, "") || pattern,
        executable: pattern, patterns: [pattern], source: "manual" }));
    return [...installedApps, ...custom].sort((a, b) => a.name.localeCompare(b.name));
  }, [installedApps, settingsDraft.redirect_processes]);
  // Keep the row under the pointer while saving. The selected filter remains explicit.
  const searchTerm = appSearch.trim().toLowerCase();
  const visibleApps = appChoices.filter(app => (!selectedAppsOnly || isAppSelected(app)) &&
    (!searchTerm || `${app.name} ${app.executable}`.toLowerCase().includes(searchTerm)));
  const selectedApps = appChoices.filter(isAppSelected);
  const appRoutes = settingsDraft.app_udp_routes?.length ? settingsDraft.app_udp_routes :
    (settingsDraft.priority_udp_ssh ? settingsDraft.priority_udp_processes ?? [] : []).map(pattern => ({ patterns: [pattern], game: false }));
  const appMode = (app: InstalledApp) => {
    const own = new Set(appOwnKeys(app));
    return appRoutes.find(route => route.patterns.some(p => own.has(normalizeAppPattern(p))))?.game;
  };
  function countApplications() {
    let games = 0, voice = 0;
    for (const app of selectedApps) {
      const mode = appMode(app);
      if (mode === true) games++;
      if (mode === false) voice++;
    }
    return { total: selectedApps.length, games, voice };
  }
  const domainRulesOn = (settingsDraft.domain_rules || []).some((rule) => rule.enabled);
  const canStartInterception = busy === null && canRedirect && (windowsRouteMode !== "selected" || selectedApps.length > 0 || domainRulesOn || systemDnsRequested) && !(isMac && domainRulesOn);
  const emptyAppsHint = appsScanning ? t("Ищем установленные программы…") : selectedAppsOnly ? t("Пока ничего не выбрано. Переключитесь на «Все» и отметьте программы.") : t("Ничего не найдено. Измените запрос или добавьте {0} вручную.", isMac ? ".app" : ".exe");
  // Traffic of each listed program over 30 days, matched the way the statistics match it.
  const appTraffic = useMemo(() => {
    const match = knownAppMatcher(appChoices);
    const from = Math.floor(Date.now() / 1000) - 30 * 86400;
    const totals = new Map<string, { rx: number; tx: number; sessions: number }>();
    for (const session of sessions) {
      if (session.ended_at < from && !session.active) continue;
      const seen = new Set<string>();
      for (const usage of session.apps) {
        const app = match(usage.name);
        if (!app) continue;
        const entry = totals.get(app.id) ?? { rx: 0, tx: 0, sessions: 0 };
        entry.rx += usage.rx; entry.tx += usage.tx;
        if (!seen.has(app.id)) { entry.sessions += 1; seen.add(app.id); }
        totals.set(app.id, entry);
      }
    }
    return totals;
  }, [sessions, appChoices]);
  const setupTarget = config.servers.find(item => item.id === setupServer);
  const openAppDetails = (app: InstalledApp) => { hideAppTip(); setDetailApp(app); };
  const liveSession = connected && status.started_at && historyAt !== null && performance.now() - historyAt <= 10_000
    ? sessions.find(item => item.active && item.started_at === status.started_at && item.server === status.server_name)
    : undefined;
  const liveUsage = useMemo(() => {
    const totals = new Map<string, { rx: number; tx: number }>();
    if (!liveSession) return totals;
    const match = knownAppMatcher(appChoices);
    for (const row of liveSession.apps) {
      const app = match(row.name);
      if (!app || !(row.rx > 0 || row.tx > 0)) continue;
      const total = totals.get(app.id) ?? { rx: 0, tx: 0 };
      total.rx += row.rx;
      total.tx += row.tx;
      totals.set(app.id, total);
    }
    return totals;
  }, [liveSession, appChoices]);
  const trackSetup = !!setupTarget && activeTab === "connect" && connected && status.server_id === setupTarget.id;
  const setupProgress = setupTarget && <SetupProgress fresh={fresh} status={status} redirect={redirect}
    observed={trackSetup && selectedApps.some(app => liveUsage.has(app.id))}
    choosing={activeTab === "applications"} server={setupTarget.name}
    matches={(sessionActive ? status.server_id : currentServer.id) === setupTarget.id}
    picked={(selectedApps.length > 0 || windowsRouteMode !== "selected") && appApplyState !== "saving" && appApplyState !== "error"}
    onNext={() => setActiveTab(activeTab === "applications" ? "connect" : "privacy")}
    onClose={() => setSetupServer("")}/>;
  // Include idle channels before their first flow appears in history.
  const liveChannels = connected ? status.priority_udp_ssh?.channels : undefined;
  const statsKnownApps = useMemo(() => {
    const match = knownAppMatcher(appChoices);
    const names = new Set(sessions.flatMap((session) => session.apps.map((app) => app.name)));
    liveChannels?.forEach(({ app }) => { if (app) names.add(app); });
    const found = new Map<string, InstalledApp>();
    names.forEach((name) => {
      const app = match(name);
      if (app) found.set(app.executable, app);
    });
    return [...found.values()];
  }, [appChoices, sessions, liveChannels?.map(c => c.app).join("|")]);
  const statsApps = useMemo(() => statsKnownApps.map(app => ({ ...app, icon: appIcons[app.executable] })), [statsKnownApps, appIcons]);

  const scanApplications = useCallback(async (manual = false) => {
    if (appScanInFlightRef.current) {
      if (manual) setAppsScanning(true);
      return;
    }
    appScanInFlightRef.current = true;
    if (manual || !appsLoadedRef.current) setAppsScanning(true);
    try {
      setScannedApps(await invoke<InstalledApp[]>("scan_installed_applications"));
      setAppsError("");
    } catch (error) {
      setAppsError(String(error));
    } finally {
      appScanInFlightRef.current = false;
      appsLoadedRef.current = true;
      setAppsScanning(false);
    }
  }, []);

  // Icons load in the background for the apps on screen, a batch at a time:
  // .app bundles on macOS, programs and shortcuts by full path on Windows.
  useEffect(() => {
    if (activeTab !== "applications" && activeTab !== "stats") return;
    const source = activeTab === "stats" ? statsKnownApps : visibleApps;
    const hasIcon = (path: string) => (isMac ? path.endsWith(".app") : /^[a-z]:\\|^\\\\/i.test(path));
    const wanted = source.map((app) => app.executable)
      .filter((path) => hasIcon(path) && !iconRequestsRef.current.has(path)).slice(0, 48);
    if (!wanted.length) return;
    wanted.forEach((path) => iconRequestsRef.current.add(path));
    invoke<Record<string, string>>("application_icons", { paths: wanted })
      .then((icons) => setAppIcons((current) => ({ ...current, ...icons })))
      .catch(() => undefined);
  }, [activeTab, isMac, visibleApps.map((app) => app.id).join("|"), statsKnownApps.map((app) => app.executable).join("|"), appIcons]);

  function markAdded(app: InstalledApp, added: boolean) {
    const dates = { ...(settingsDraft.app_added_at ?? {}) };
    if (added) dates[app.id] = Math.floor(Date.now() / 1000); else delete dates[app.id];
    updateSettings("app_added_at", dates);
  }

  function toggleApplication(app: InstalledApp, checked: boolean) {
    applicationChanged();
    const current = settingsDraft.redirect_processes;
    markAdded(app, checked);
    if (checked) {
      updateSettings("redirect_processes", dedupePatterns([...current, ...app.patterns]));
      return;
    }
    // Keep helpers another selected application still needs.
    const stillNeeded = new Set(appChoices.filter((other) => other.id !== app.id && isAppSelected(other)).flatMap(appAliases));
    const remove = new Set([...appAliases(app).filter((pattern) => !stillNeeded.has(pattern)), ...appOwnKeys(app)]);
    updateSettings("redirect_processes", current.filter((pattern) => !remove.has(normalizeAppPattern(pattern))));
    if (appMode(app) !== undefined) togglePriorityApplication(app, undefined);
  }

  function togglePriorityApplication(app: InstalledApp, game: boolean | undefined) {
    const own = new Set(appOwnKeys(app));
    const remaining = appRoutes.filter(r => !r.patterns.some(p => own.has(normalizeAppPattern(p))));
    if (game !== undefined) {
      if (remaining.length >= 8) {
        setMessage({ text: t("Можно выбрать до 8 приложений с отдельным SSH."), error: true });
        return;
      }
      remaining.push({ patterns: app.patterns, game });
    }
    applicationChanged();
    setRouteEditSession(connected ? status.started_at ?? 0 : null);
    updateSettings("priority_udp_processes", []);
    updateSettings("app_udp_routes", remaining);
  }

  function priorityCheckbox(app: InstalledApp) {
    return <>{[false, true].map(game => (
      <label key={String(game)} className="checkboxLine appPriority">
        <input type="checkbox" checked={appMode(app) === game} disabled={busy !== null}
          aria-label={game ? t("Игра · {0}", app.name) : t("Голос и видео · {0}", app.name)}
          onChange={event => togglePriorityApplication(app, event.target.checked ? game : undefined)} />
        <span>{game ? t("Игра") : t("Голос и видео")}</span>
      </label>
    ))}</>;
  }

  function chooseAppView(view: AppView) {
    setAppView(view);
    try { localStorage.setItem("secret-tunnel.app-view", view); } catch { /* the choice just is not remembered */ }
  }

  // The full path shows after a short hover, above the list so scrolling does not clip it.
  function showAppTip(event: React.MouseEvent, app: InstalledApp) {
    const box = (event.currentTarget as HTMLElement).getBoundingClientRect();
    window.clearTimeout(appTipTimer.current);
    appTipTimer.current = window.setTimeout(() => {
      const below = box.bottom + 6 + 110 < window.innerHeight;
      setAppTip({ app, x: Math.max(8, Math.min(box.left, window.innerWidth - 440)), y: below ? box.bottom + 6 : Math.max(8, box.top - 116) });
    }, 450);
  }

  function hideAppTip() {
    window.clearTimeout(appTipTimer.current);
    setAppTip(null);
  }

  function openAppMenu(event: React.MouseEvent, app: InstalledApp) {
    hideAppTip();
    event.preventDefault();
    setAppMenu({ app, x: event.clientX, y: event.clientY });
  }

  // The keyboard's menu key and Shift+F10 open the same menu.
  function appMenuKey(event: React.KeyboardEvent, app: InstalledApp) {
    if (event.key !== "ContextMenu" && !(event.shiftKey && event.key === "F10")) return;
    event.preventDefault();
    const box = (event.currentTarget as HTMLElement).getBoundingClientRect();
    setAppMenu({ app, x: box.left + 24, y: box.bottom - 8 });
  }

  function appMenuItems(app: InstalledApp): ({ label: string; run: () => void; disabled?: boolean; danger?: boolean } | "-")[] {
    const selected = isAppSelected(app);
    const fileMissing = app.source === "manual" && !/^([A-Za-z]:[\\/]|\/)/.test(app.executable);
    return [
      { label: isMac ? t("Показать в Finder") : t("Показать в проводнике"), disabled: fileMissing,
        run: () => invoke("reveal_path", { path: app.executable }).catch((error) => notify(String(error), true)) },
      { label: t("Запустить"), disabled: fileMissing,
        run: () => invoke("launch_application", { path: app.executable }).then(() => notify(t("{0} запускается", app.name))).catch((error) => notify(String(error), true)) },
      { label: t("Копировать путь"), run: () => copyText(app.executable, "logs").then(() => notify(t("Путь скопирован"))) },
      "-",
      { label: selected ? t("Не направлять через туннель") : t("Направлять через туннель"), disabled: busy !== null, run: () => toggleApplication(app, !selected) },
      { label: t("Только эта программа через туннель"), disabled: busy !== null, run: () => {
        applicationChanged();
        const others = new Set(appChoices.filter((other) => other.id !== app.id).flatMap(appAliases));
        const own = new Set(appAliases(app));
        updateSettings("redirect_processes", dedupePatterns([...settingsDraft.redirect_processes.filter((pattern) => own.has(normalizeAppPattern(pattern)) || !others.has(normalizeAppPattern(pattern))), ...app.patterns]));
        updateSettings("app_added_at", { [app.id]: settingsDraft.app_added_at?.[app.id] ?? Math.floor(Date.now() / 1000) });
      } },
      { label: t("Трафик в статистике"), run: () => setActiveTab("stats") },
      ...(app.source === "manual" ? ["-" as const, { label: t("Убрать из списка"), danger: true, run: () => {
        toggleApplication(app, false);
        setAddedApps((current) => current.filter((other) => other.id !== app.id));
      } }] : []),
    ];
  }

  async function addApplicationFile() {
    try {
      const chosen = await open({ multiple: true, filters: [{ name: isMac ? t("Приложения macOS") : t("Программы Windows"), extensions: [isMac ? "app" : "exe"] }] });
      const paths = typeof chosen === "string" ? [chosen] : chosen || [];
      if (!paths.length) return;
      const entries = isMac ? await invoke<InstalledApp[]>("resolve_application_paths", { paths }) : paths.map((path) => installedApps.find((app) => normalizeAppPattern(app.executable) === normalizeAppPattern(path)) ||
        ({ id: normalizeAppPattern(path), name: path.split(/[\\/]/).pop()?.replace(/\.exe$/i, "") || path, executable: path, patterns: [path], source: "manual" }));
      applicationChanged();
      setAddedApps((current) => [...current.filter((app) => !entries.some((entry) => entry.id === app.id)), ...entries]);
      updateSettings("redirect_processes", [...new Set([...settingsDraft.redirect_processes, ...entries.flatMap((app) => app.patterns)])]);
      const now = Math.floor(Date.now() / 1000);
      updateSettings("app_added_at", { ...(settingsDraft.app_added_at ?? {}), ...Object.fromEntries(entries.map((app) => [app.id, now])) });
    } catch (error) {
      notify(String(error), true);
    }
  }

  function applicationSettings() {
    // Exactly the rules of the selected applications, with their helpers,
    // plus manual rules that belong to no found application. Leftovers of
    // deselected applications (shared helper IDs) are dropped.
    const known = new Set(installedApps.flatMap(appAliases));
    const manual = settingsDraft.redirect_processes.filter((pattern) => pattern.trim() && !known.has(normalizeAppPattern(pattern)));
    const selected = installedApps.filter(isAppSelected).flatMap((app) => app.patterns);
    const routes = appChoices.filter(isAppSelected).flatMap(app => {
      const game = appMode(app);
      return game === undefined ? [] : [{ patterns: app.patterns, game }];
    });
    return {
      ...settingsDraft,
      redirect_processes: dedupePatterns([...selected, ...manual]),
      priority_udp_processes: [],
      app_udp_routes: routes,
    };
  }

  useEffect(() => {
    if (!appEditEpoch) return;
    const epoch = appEditEpoch;
    latestAppEdit.current = epoch;
    const request = settingsEditor.snapshot();
    const value = applicationSettings();
    const keys = ["redirect_processes", "priority_udp_processes", "app_udp_routes", "app_added_at", "windows_route_mode", "windows_app_guard", "macos_app_guard"] as const;
    const patch: Partial<AppSettings> = Object.fromEntries(keys.map(key => [key, value[key]]));
    // These are derived requirements of the routing controls, not unrelated drafts.
    if (value.windows_app_guard || value.windows_route_mode === "all_apps") {
      patch.windows_system_dns = true; patch.ssh_engine = "embedded";
    }
    if (value.windows_route_mode === "tun") { patch.windows_system_dns = false; patch.windows_app_guard = false; patch.ssh_engine = "embedded"; }
    let failed = false;
    void runAction("save", async () => {
      try {
        const next = await persistApplications(request, patch);
        if (redirectActive || systemDnsProtected) {
          const saved = next.settings;
          if ((saved.windows_route_mode ?? "selected") !== "selected" || saved.redirect_processes.length || saved.domain_rules?.some(rule => rule.enabled) || saved.windows_system_dns)
            await invoke("restart_redirect");
          else await invoke("stop_redirect");
        }
        if (latestAppEdit.current === epoch) { setAppApplyState("saved"); setAppApplyError(""); }
      } catch (error) {
        failed = true;
        if (latestAppEdit.current === epoch) { setAppApplyState("error"); setAppApplyError(String(error)); }
        throw error;
      }
    }).then(() => { if (!failed && latestAppEdit.current === epoch) setAppApplyState("saved"); });
  // Each epoch represents an explicit user change; polling never initiates saves.
  }, [appEditEpoch]);

  /** Saves the picked programs and starts interception; used on «Приложения» and «Подключение». */
  function startInterception() {
    return runAction("redirect", async () => {
      const settings = applicationSettings();
      await persistSettings(settingsEditor.snapshot(), settings);
      return invoke<string>("start_redirect");
    });
  }

  async function setSensitiveVisible(visible: boolean) {
    await runAction("save", async () => {
      await mutateConfig("save_settings", { settings: { ...getConfig().settings, hide_sensitive: !visible } });
    });
  }

  async function copyText(value: string, field: CopyField) {
    if (!value) return;
    try {
      if (navigator.clipboard?.writeText) {
        await navigator.clipboard.writeText(value);
      } else {
        const textarea = document.createElement("textarea");
        textarea.value = value;
        textarea.style.position = "fixed";
        textarea.style.opacity = "0";
        document.body.appendChild(textarea);
        textarea.select();
        document.execCommand("copy");
        document.body.removeChild(textarea);
      }
      setCopiedField(field);
      window.setTimeout(() => setCopiedField(null), 1200);
      if (field === "logs") notify(t("Журнал скопирован"));
    } catch (error) {
      notify(String(error), true);
    }
  }

  useEffect(() => {
    if (activeTab !== "applications") return;
    const refresh = () => {
      if (document.visibilityState === "visible") void scanApplications();
    };
    refresh();
    window.addEventListener("focus", refresh);
    document.addEventListener("visibilitychange", refresh);
    const timer = window.setInterval(() => {
      if (document.hasFocus()) refresh();
    }, 15000);
    return () => {
      window.removeEventListener("focus", refresh);
      document.removeEventListener("visibilitychange", refresh);
      window.clearInterval(timer);
    };
  }, [activeTab, scanApplications]);

  // Group saved helper rules under their app even on a disconnected launch.
  const overviewNeedsApps = activeTab === "connect" && redirectSupported &&
    !windowsTun && settingsDraft.redirect_processes.length > 0;
  useEffect(() => {
    if ((overviewNeedsApps || activeTab === "stats" || redirect.running) && !appsLoadedRef.current) void scanApplications();
  }, [overviewNeedsApps, activeTab, redirect.running, scanApplications]);

  // Programs the selected applications start under their own signing
  // identifier go direct until they have a rule of their own.
  useEffect(() => {
    if (activeTab !== "applications" || !redirect.running || !isMac) {
      setLeaks([]);
      setFollowed([]);
      return;
    }
    const load = () => {
      invoke<Leak[]>("redirect_leaks").then(setLeaks).catch(() => undefined);
      invoke<Followed[]>("redirect_followed").then(setFollowed).catch(() => undefined);
    };
    load();
    const timer = window.setInterval(load, 4000);
    return () => window.clearInterval(timer);
  }, [activeTab, redirect.running, isMac]);

  // The tray menu connects, disconnects and opens tabs without the window.
  useEffect(() => {
    const stops = [
      listen<{ text: string; error: boolean }>("tray-result", (event) => setMessage({ text: event.payload.text, error: event.payload.error })),
      listen<string>("tray-open", (event) => setActiveTab(event.payload as Tab)),
    ];
    return () => { stops.forEach((stop) => stop.then((unlisten) => unlisten())); };
  }, []);

  // Speed tests: the gauges follow a running test closely, history reloads
  // when one finishes.
  useEffect(() => {
    if (activeTab !== "speed") return;
    invoke<SpeedRun[]>("speedtest_history").then(setSpeedHistory).catch(() => undefined);
  }, [activeTab]);
  useEffect(() => {
    if (activeTab !== "speed" && !speedLive.running) return;
    let stopped = false;
    let timer = 0;
    const poll = async () => {
      try {
        const next = await invoke<SpeedLive>("speedtest_status");
        if (stopped) return;
        setSpeedLive((previous) => {
          if (previous.running && !next.running) invoke<SpeedRun[]>("speedtest_history").then(setSpeedHistory).catch(() => undefined);
          return next;
        });
        timer = window.setTimeout(poll, next.running ? 300 : 2000);
      } catch {
        timer = window.setTimeout(poll, 2000);
      }
    };
    poll();
    return () => { stopped = true; window.clearTimeout(timer); };
  }, [activeTab, speedLive.running]);

  useEffect(() => {
    if (!appMenu) return;
    const restore = document.activeElement;
    appMenuRef.current?.querySelector<HTMLButtonElement>("button:not(:disabled)")?.focus({ preventScroll: true });
    const close = (event: Event) => { if (!appMenuRef.current?.contains(event.target as Node)) setAppMenu(null); };
    const escape = (event: KeyboardEvent) => {
      if (event.key === "Escape") {
        setAppMenu(null);
        if (restore instanceof HTMLElement) restore.focus({ preventScroll: true });
      }
    };
    window.addEventListener("mousedown", close);
    window.addEventListener("scroll", close, true);
    window.addEventListener("keydown", escape);
    return () => { window.removeEventListener("mousedown", close); window.removeEventListener("scroll", close, true); window.removeEventListener("keydown", escape); };
  }, [appMenu]);

  const updateFailureChecked = useRef(false);
  useEffect(() => {
    if (updateFailureChecked.current || redirect.platform !== "windows") return;
    updateFailureChecked.current = true;
    invoke<UpdateDownload>("update_status").then((state) => {
      if (state.error) notify(state.error, true);
    }).catch(() => undefined);
  }, [redirect.platform]);

  // Once per launch: a newer release is offered unless the user skipped it.
  const updateChecked = useRef(false);
  useEffect(() => {
    if (updateChecked.current || !status.app_version || config.settings.check_updates === false) return;
    const timer = window.setTimeout(() => {
      updateChecked.current = true;
      invoke<Release>("check_update").then((found) => {
        setRelease(found);
        let skipped = "";
        try { skipped = localStorage.getItem("secret-tunnel.skip-version") ?? ""; } catch { /* nothing skipped */ }
        if (found.newer && skipped !== found.version) setUpdatePrompt(found);
      }).catch(() => undefined);
    }, 4000);
    return () => window.clearTimeout(timer);
  }, [status.app_version, config.settings.check_updates]);

  // The first-run guide also needs per-process counters, only while verifying its own session.
  useEffect(() => {
    if (activeTab !== "stats" && activeTab !== "applications" && !trackSetup) return;
    let revision = 0;
    setHistoryAt(null);
    const load = () => {
      const current = ++revision;
      const at = performance.now();
      void invoke<SessionRecord[]>("session_history").then(rows => {
        if (revision !== current) return;
        setSessions(rows);
        setHistoryAt(at);
      }).catch(() => { if (revision === current) setHistoryAt(null); });
    };
    load();
    const timer = window.setInterval(load, 3000);
    return () => { revision++; window.clearInterval(timer); };
  }, [activeTab, trackSetup]);

  const ipActions = (light: boolean) => (
    <span className="inlineActions">
      <button type="button" className={light ? "tinyButton light" : "tinyButton"} title={showSensitive ? t("Скрыть IP") : t("Показать IP")}
        aria-label={showSensitive ? t("Скрыть IP") : t("Показать IP")} onClick={() => setSensitiveVisible(!showSensitive)}>
        {showSensitive ? <EyeOff size={13} /> : <Eye size={13} />}
      </button>
      <button type="button" className={light ? "tinyButton light" : "tinyButton"} title={t("Скопировать IP")} aria-label={t("Скопировать IP")}
        disabled={!status.ip} onClick={() => copyText(status.ip, "proxy-ip")}>
        {copiedField === "proxy-ip" ? <Check size={13} /> : <Copy size={13} />}
      </button>
    </span>
  );


  return (
    <main className="app">
      <aside className="sidebar">
        <div className="brand">
          <TunnelMark state={phase}/>
          <div>
            <h1>Secret Tunnel</h1>
            <p>{status.app_version ? t("Версия {0}", status.app_version) : t("SSH-туннель")}</p>
          </div>
        </div>

        <WorkspaceNavigation activeTab={activeTab} onNavigate={setActiveTab} filesAvailable={filesAvailable} updateAvailable={!!release?.newer}/>
        <section className={`workspaceSession phase-${phase}`} aria-live="polite">
          <div className="sideState"><span className="pulse" aria-hidden="true"/>{sampledAt === null && !desktop.unavailable ? t("Проверяем") : connectionTitle}</div>
          <p title={target}>{target || t("Сервер не выбран")}</p>
        </section>
      </aside>

      <section className="workspace">
        <div ref={workspace} className={activeTab === "terminal" ? "workspaceContent fill" : "workspaceContent"} data-tab={activeTab}>
          <header className="workspaceHeader">
            <div className="workspaceHeading">
              <h2>{workspaceTitle(activeTab)}</h2>
              <WorkspaceSubnav activeTab={activeTab} onNavigate={setActiveTab}/>
              <div className="workspaceHeaderActions">
                {trail.length > 0 && <button className="ghost" onClick={goBack}>
                  <ArrowLeft size={16}/>{t("Назад")}
                </button>}
                <button className="ghost" onClick={() => setJournalOpen(value => !value)} aria-expanded={journalOpen}>
                  <ScrollText size={16}/>{t("Журнал")}
                </button>
              </div>
            </div>
          </header>
          {activeTab === "privacy" && <PrivacyPanel
            help={{ configured: config.servers.length > 0, filesAvailable, onNavigate: setActiveTab,
              noApps: windowsRouteMode === "selected" && !settingsDraft.redirect_processes.length && !domainRulesOn && !systemDnsRequested }}
            status={status} redirect={redirect} sampledAt={sampledAt} latest={latest}
            onCheck={() => invoke("check_connection").then(() => refreshAll()).catch(error => notify(String(error), true))}
            onApplications={() => openDetail("applications")} onSettings={() => openDetail("settings")}/>}
          {activeTab === "connect" && setupProgress}
          {activeTab === "connect" && (
            <OverviewPanel desktop={desktop} device={deviceLabel} onSetup={() => setSetupOpen(true)}
              onImport={() => setTransfer({serverId: null})}
              onNavigate={tab => {
                if (tab === "servers" && !profiles.server.dirty && currentServer.id) openServerDraft(currentServer);
                openDetail(tab);
              }}
              appCounts={redirectSupported ? { ...countApplications(), mode: windowsRouteMode } : undefined}
              interceptionAction={redirectSupported && (windowsRouteMode !== "selected" || selectedApps.length > 0 || redirectActive || systemDnsRequested || domainRulesOn) && (!redirectActive ? (
                    <button className="ghost" disabled={!canStartInterception} onClick={startInterception}
                      title={!connected ? t("Сначала подключите туннель") : !redirectComponentReady ? t("Компонент перехвата не найден — подробности на вкладке «Приложения»") : undefined}>
                      <LayoutGrid size={15} />{windowsRouteMode === "selected" ? <>{t("Включить перехват · ")}{selectedApps.length}</> : t("Включить перехват")}
                    </button>
                  ) : (
                    <button className="ghost" disabled={busy !== null} onClick={() => runAction("redirect", () => invoke<string>("stop_redirect"))}>
                      <CircleStop size={15} />{redirect.application_guard?.active ? t("Остановить защиту приложений")
                        : redirect.starting ? t("Отменить перехват") : t("Выключить перехват")}
                    </button>
                  ))}>
              <div className="detailHeading">
                <h3>{t("Состояние соединения")}</h3>
                {!sessionActive && <button className="ghost" onClick={() => setSetupOpen(true)}>{t("Настроить подключение")}</button>}
              </div>
              <ConnectionHealth
                ssh={connectionTitle}
                connected={connected}
                interception={!fresh ? t("Нет свежих данных") : redirect.running ? (connected ? t("Включён") : t("Без SSH")) : redirect.starting ? t("Запускается")
                  : redirect.last_error ? t("Ошибка") : redirect.platform === "unknown" ? t("Проверяем")
                  : !redirectSupported || !redirectComponentReady ? t("Компонент недоступен") : t("Выключен")}
                interceptionError={fresh && redirect.last_error ? displayMessage(redirect.last_error) : ""}
                directWarning={fresh && isMac && redirect.component_available
                  ? redirect.application_guard?.active && redirect.application_guard.ready && !redirect.application_guard.error ? t("Правила сохраняются после выхода. Системный DNS macOS не входит в эту защиту.")
                    : t("При остановке или сбое перехвата новые соединения могут идти напрямую.") : ""}
                checks={status.checks}
                dnsResolver={fresh ? status.dns?.resolver : undefined} dnsDomains={status.dns?.domains}
                onCopyObservations={text=>void copyText(text,"logs")}
                transportHealth={status.transport_health}
                priorityHealth={status.priority_udp_health}
                route={status.ssh_route?.length ? status.ssh_route : [status.server_name].filter(Boolean)}
                priorityUdp={connected ? status.priority_udp_ssh : null}
                interceptionRunning={redirect.running}
                onCheck={() => invoke("check_connection").then(() => refreshAll()).catch((error) => notify(String(error), true))}
              />

              {fresh && redirect.platform === "windows" && systemDnsProtected && !redirectActive && !redirect.application_guard?.active && <div className="fieldNote">
                <button className="ghost" disabled={busy !== null}
                  onClick={() => runAction("redirect", () => invoke<string>("stop_redirect"))}>{t("Выключить защиту DNS")}</button>
              </div>}

              <div className="pickers">

                <label>
                  <span>{t("Локальный прокси для приложений")}</span>
                  <select value={config.selected_proxy_id} disabled={sessionActive || systemDnsProtected}
                    onChange={event => { const id = event.target.value; void runAction("save", async () => { await mutateConfig("select_proxy", { id }); }); }}>
                    {config.proxies.map((proxy) => <option key={proxy.id} value={proxy.id}>{proxy.name} — {proxy.host}:{proxy.port}</option>)}
                  </select>
                </label>
                {sessionActive && <p className="pickerNote">{t("Чтобы сменить сервер или прокси, отключите туннель.")}</p>}
              </div>

              <div className="metrics">
                <div className="metric">
                  <span>{t("Внешний IP")}</span>
                  <strong className="withActions"><span className="mono">{connected ? visibleIp : "—"}</span>{connected && ipActions(true)}</strong>
                </div>
                <div className="metric">
                  <span>{t("Страна выхода")}</span>
                  <strong title={country}>{connected && status.country_code ? <><Flag code={status.country_code} label={country} /> {country}</> : "—"}</strong>
                </div>
                <div className="metric">
                  <span>{t("Пинг до сервера")}</span>
                  <strong>{connected && latestPing !== null ? t("{0} мс", latestPing) : "—"}</strong>
                </div>
                <div className="metric">
                  <span>{t("За сеанс")}</span>
                  <strong className="totals"><span><ArrowDown size={12} />{formatBytes(status.rx_total)}</span><span><ArrowUp size={12} />{formatBytes(status.tx_total)}</span></strong>
                </div>
                <div className="metric">
                  <span>{t("Локальный прокси")}</span>
                  <strong className="mono" title={t("Адрес SOCKS5 для браузера и приложений")}>{currentProxy.host}:{currentProxy.port}</strong>
                </div>
                <div className="metric">
                  <span>{t("Движок")}</span>
                  <strong>{t("Встроенный SSH")}</strong>
                </div>
              </div>

              <TrafficChart points={traffic}/>
            </OverviewPanel>
          )}

          {/* Keep the owner of the native transfer while navigating, without opening a second SSH session. */}
          {filesAvailable && (activeTab === "files" || filesOperating) &&
            <FilesPanel active={activeTab === "files"} operating={filesOperating} setOperating={setFilesOperating} notify={notify}
              servers={config.servers} defaultServer={currentServer.id} preferredServer={driveServerSelection}
              onImportProfile={id => setTransfer({serverId:null,driveTarget:id})}
              onEditServer={id => {
                const server = config.servers.find(item => item.id === id);
                if (server) { openServerDraft(server); setActiveTab("servers"); }
              }}/>}
          {terminalVisited && <div className="terminalWorkspace" hidden={activeTab !== "terminal"}>
            <Suspense fallback={<p>{t("SSH-терминал")}…</p>}>
              <TerminalPanel servers={config.servers} defaultServer={currentServer.id} active={activeTab === "terminal"}/>
            </Suspense>
          </div>}
          {activeTab === "monitor" && <ServerMonitorPanel servers={config.servers} defaultServer={currentServer.id}/>}
          {activeTab === "catalog" && <HostingCatalog tunnelActive={sessionActive} onPurchased={() => { setSetupPurchased(true); setSetupOpen(true); }}/>}
          {activeTab === "servers" && <ServerProfilesPanel config={config} editor={profiles} busy={busy}
            sessionActive={sessionActive} showSensitive={showSensitive} copiedField={copiedField}
            onCopy={value => copyText(value, "server-host")}
            onSetup={() => setSetupOpen(true)} onTransfer={(serverId, invitationOnly) => setTransfer({ serverId, invitationOnly })} />}
          {activeTab === "proxies" && <ProxyProfilesPanel config={config} editor={profiles} busy={busy} sessionActive={sessionActive || systemDnsProtected} />}

          {activeTab === "applications" && (
            <section className="panel appsPanel">
              {setupProgress}
              {detailApp && <AppDetails app={detailApp} fresh={fresh} status={status} redirect={redirect}
                selected={isAppSelected(detailApp)} editing={appApplyState} usage={appTraffic.get(detailApp.id)}
                current={liveUsage.get(detailApp.id)} onClose={() => setDetailApp(null)}
                onCheck={() => { setDetailApp(null); setActiveTab("privacy"); }}/>}
              <ApplicationControls desktop={desktop} count={selectedApps.length}
                mode={windowsRouteMode} canStart={canStartInterception}
                onStart={startInterception} onChange={applicationChanged} />
              <div className="notices">

                {windowsTun && !redirect.tun_available && <div className="notice">{t("Для режима TUN нужен компонент Wintun из Windows-сборки.")}</div>}
                {windowsTun && <div className="notice info">{t("TUN использует один SSH для TCP и UDP. Правила приложений и доменов применяются в режиме WinDivert.")}</div>}
                {followed.length > 0 && (
                  <div className="notice info followNotice">
                    <strong>{t("Подхвачены на ходу, без перезапуска перехвата:")}</strong>
                    <span className="followList">
                      {followed.map((item) => <span key={item.rule} className="followChip" title={item.rule}><code>{item.process}</code> {t(" из ")}{item.app}</span>)}
                    </span>
                  </div>
                )}
                {leaks.length > 0 && (
                  <div className="notice leakNotice">
                    <strong>{t("Мимо туннеля идут программы, которые запустили выбранные приложения.")}</strong>
                    <span> {t(" macOS опознаёт их по собственной подписи, поэтому правило приложения на них не действует.")}</span>
                    <ul className="leakList">
                      {leaks.slice(0, 8).map((leak) => (
                        <li key={leak.rule} title={leak.path}><code>{leak.process}</code> {t(" из ")}{leak.app} · {leak.flows} {leak.flows === 1 ? t("соединение") : leak.flows < 5 ? t("соединения") : t("соединений")}</li>
                      ))}
                    </ul>
                    <button className="primary" disabled={busy !== null} onClick={() => runAction("save", async () => {
                      const settings = { ...applicationSettings() };
                      settings.redirect_processes = dedupePatterns([...settings.redirect_processes, ...leaks.map((leak) => leak.rule)]);
                      await persistSettings(settingsEditor.snapshot(), settings);
                      setLeaks([]);
                      await invoke<string>("restart_redirect");
                      return t("Через туннель пойдут ещё {0} {1}. Перехват перезапущен", leaks.length, leaks.length === 1 ? t("программа") : leaks.length < 5 ? t("программы") : t("программ"));
                    })}><Play size={15} />{t("Направить через туннель")}</button>
                  </div>
                )}
                {!connected && redirectSupported && <div className="notice info connectFirst">
                  <span>{t("Чтобы включить перехват, сначала запустите туннель.")}</span>
                  <button className="ghost" onClick={() => setActiveTab("connect")}>{t("К обзору")}</button>
                </div>}
                {!redirectSupported && redirect.platform !== "unknown" && <div className="notice">{t("Перехват приложений доступен на macOS и Windows.")}</div>}
                {redirect.requires_administrator && !redirect.administrator && <div className="notice">{t("Для перехвата запустите Secret Tunnel от имени администратора.")}</div>}
                {!windowsTun && !redirect.component_available && <div className="notice">{isMac ? <>{t("Установите ")}<a href="https://github.com/InterceptSuite/ProxyBridge/releases" target="_blank" rel="noreferrer">{t("ProxyBridge 4.1.2 или новее")}</a> {t(" в «Программы» и разрешите его сетевое расширение в системных настройках. Окно ProxyBridge должно быть закрыто.")}</> : t("Компонент перехвата не установлен. Укажите путь к нему в разделе «Дополнительно» ниже.")}</div>}
                {isMac && (settingsDraft.domain_rules || []).some((r) => r.enabled) && <div className="notice">{t("Отключите доменные правила: на macOS они пока не применяются.")}</div>}
                {isMac && settingsDraft.redirect_processes.some((id) => ["shipit", "chrome_crashpad_handler"].includes(id.toLowerCase())) && <div className="notice">{t("ShipIt и chrome_crashpad_handler есть во многих Electron-приложениях: правило направит в туннель и их одноимённые утилиты.")}</div>}
                {isMac && redirectActive && redirect.setup_message && <div className="notice info" role="status">{redirect.setup_message}</div>}
                {redirect.last_error && <div className="notice bad" role="alert">{displayMessage(redirect.last_error)}</div>}
              </div>

              <div className="appPickerHead">
              <div className="appToolbar">
                <label className="search">
                  <Search size={15} />
                  <input type="search" aria-label={t("Поиск программы")} placeholder={t("Найти программу")} value={appSearch} onChange={(event) => setAppSearch(event.target.value)} />
                </label>
                <div className="segmented" role="group" aria-label={t("Показать")}>
                  <button aria-pressed={!selectedAppsOnly} className={!selectedAppsOnly ? "on" : ""} onClick={() => setSelectedAppsOnly(false)}>{t("Все · ")}{appChoices.length}</button>
                  <button aria-pressed={selectedAppsOnly} className={selectedAppsOnly ? "on" : ""} onClick={() => setSelectedAppsOnly(true)}>{t("Выбранные · ")}{selectedApps.length}</button>
                </div>
                <button className="iconButton" disabled={appsScanning} aria-label={appsScanning ? t("Ищем…") : t("Обновить")}
                  onClick={() => scanApplications(true)} title={t("Найти установленные программы заново")}><RefreshCcw size={16} className={appsScanning ? "spin" : ""}/></button>
                <button className="ghost" disabled={busy !== null} onClick={addApplicationFile}><Plus size={15} />{t("Добавить ")}{isMac ? ".app" : ".exe"}</button>
                <div className="segmented viewSwitch" role="group" aria-label={t("Вид списка")}>
                  {appViews.map((view) => (
                    <button key={view.id} className={appView === view.id ? "on" : ""} aria-label={view.title} title={view.hint} aria-pressed={appView === view.id} onClick={() => chooseAppView(view.id)}>
                      {view.id === "tiles" ? <LayoutGrid size={16}/> : view.id === "table" ? <Table2 size={16}/> : <Columns2 size={16}/>}
                    </button>
                  ))}
                </div>
              </div>
              {appsError && <div className="notice bad" role="alert">{translateMessage(appsError)}</div>}
              <div className="appApplyState" data-state={appApplyState} role="status">
                <span>{appApplyState === "saving" ? t("Применяем изменения…") : appApplyState === "error" ? t("Не удалось применить изменения")
                  : pendingRoutes ? t("Правила сохранены. Для смены SSH переподключите туннель.")
                  : appApplyState === "saved" ? t("Изменения применены") : t("Выбор применяется автоматически")}</span>
                {appApplyState === "error" ? <>
                  <span>{displayMessage(appApplyError)}</span>
                  <button disabled={busy !== null} onClick={applicationChanged}>{t("Повторить применение")}</button>
                </> : redirect.running && !pendingRoutes && <span>{t("Правила действуют для новых соединений.")}</span>}
              </div>

              {showPriorityChoices && (
                <p className="fieldNote">{t("«Голос и видео» и «Игра» выделяют каждому приложению свой SSH для TCP и UDP. До 8 приложений. После изменения переподключите туннель.")}</p>
              )}
              </div>
              {appView === "table" ? (
                <div className="appTableWrap" aria-busy={appsScanning}>
                  <table className="appTable" aria-label={t("Установленные программы")}>
                    <thead><tr><th>{t("Программа")}</th><th>{t("Путь")}</th><th className="num">{t("Процессов")}</th><th className="num">{t("Трафик, 30 дней")}</th><th>{t("Через туннель с")}</th><th aria-label={t("Через туннель")} /></tr></thead>
                    <tbody>
                      {visibleApps.map((app) => {
                        const selected = isAppSelected(app);
                        const usage = appTraffic.get(app.id);
                        const added = settingsDraft.app_added_at?.[app.id];
                        return (
                          <tr key={app.id} className={selected ? "selected" : undefined} onContextMenu={(event) => openAppMenu(event, app)} onKeyDown={(event) => appMenuKey(event, app)}>
                            <td><span className="appName"><AppIcon app={app} icon={appIcons[app.executable]} /><strong title={app.name}>{app.name}</strong><AppInfoButton app={app} open={openAppDetails}/></span></td>
                            <td className="path" title={app.executable}>{app.executable}</td>
                            <td className="num">{app.patterns.length}</td>
                            <td className="num">{usage ? formatBytes(usage.rx + usage.tx) : "—"}</td>
                            <td>{selected && added ? formatDay(added) : "—"}</td>
                            <td><input type="checkbox" className="switch" checked={selected} disabled={busy !== null} onChange={(event) => toggleApplication(app, event.target.checked)} aria-label={t("Направлять {0} через туннель", app.name)} />{selected && showPriorityChoices && priorityCheckbox(app)}</td>
                          </tr>
                        );
                      })}
                    </tbody>
                  </table>
                  {!visibleApps.length && <p className="emptyHint">{emptyAppsHint}</p>}
                </div>
              ) : (
                <div className={appView === "cards" ? "appGrid large" : "appGrid"} aria-label={t("Установленные программы")} aria-busy={appsScanning}>
                  {visibleApps.map((app) => {
                    const selected = isAppSelected(app);
                    const usage = appTraffic.get(app.id);
                    const added = settingsDraft.app_added_at?.[app.id];
                    return (
                      <div key={app.id} className={selected ? "appTile selected" : "appTile"} onContextMenu={(event) => openAppMenu(event, app)} onKeyDown={(event) => appMenuKey(event, app)}
                        onMouseEnter={(event) => showAppTip(event, app)} onMouseLeave={hideAppTip}>
                        <label htmlFor={`app-tunnel-${app.id}`}><AppIcon app={app} icon={appIcons[app.executable]} /></label>
                        <span className="appText">
                          <label htmlFor={`app-tunnel-${app.id}`} title={app.name}><strong>{app.name}</strong>
                            {(appView === "cards" || app.patterns.length > 1) && <small>{appSubtitle(app)}</small>}
                          </label>
                          {appView === "cards" && (
                            <span className="appFacts">
                              <span className="path">{app.executable}</span>
                              <span>{usage ? t("{0} за 30 дней · {1} {2}", formatBytes(usage.rx + usage.tx), usage.sessions, plural(usage.sessions, t("сеанс"), t("сеанса"), t("сеансов"))) : t("Нет данных за 30 дней")}</span>
                              <span>{selected ? (added ? t("Выбрано с {0}", formatDay(added)) : t("Выбрано для туннеля")) : t("Нет отдельного правила")} · {app.patterns.length} {plural(app.patterns.length, t("процесс"), t("процесса"), t("процессов"))}</span>
                            </span>
                          )}
                          {selected && showPriorityChoices && priorityCheckbox(app)}
                        </span>
                        <AppInfoButton app={app} open={openAppDetails}/>
                        <input id={`app-tunnel-${app.id}`} type="checkbox" className="switch" checked={selected} disabled={busy !== null} onChange={(event) => toggleApplication(app, event.target.checked)}
                          aria-label={t("Направлять {0} через туннель", app.name)} />
                      </div>
                    );
                  })}
                  {!visibleApps.length && <p className="emptyHint">{emptyAppsHint}</p>}
                </div>
              )}
              {appTip && !appMenu && (
                <div className="appTip" role="tooltip" style={{ left: appTip.x, top: appTip.y }}>
                  <span className="path">{appTip.app.executable}</span>
                  <span>{appTip.app.patterns.length > 1 ? t("Правила: {0}", appTip.app.patterns.map((pattern) => pattern.split(/[\\/]/).pop()).join(", ")) : t("Правило: сама программа")}</span>
                  <span className="tipHint">{t("Правая кнопка — действия с программой")}</span>
                </div>
              )}
              {appMenu && (
                <div className="contextMenu" role="menu" aria-label={appMenu.app.name} style={{ left: Math.max(6, Math.min(appMenu.x, window.innerWidth - 298)), top: Math.max(6, Math.min(appMenu.y, window.innerHeight - 326)) }} ref={appMenuRef}
                  onKeyDown={(event) => { if (event.key === "Escape") setAppMenu(null); }}>
                  <strong>{appMenu.app.name}</strong>
                  {appMenuItems(appMenu.app).map((item,index) => item === "-" ? <hr key={index} /> : (
                    <button key={item.label} role="menuitem" className={item.danger ? "danger" : undefined} disabled={item.disabled} onClick={() => { setAppMenu(null); item.run(); }}>{item.label}</button>
                  ))}
                </div>
              )}

              <footer className="appsFooter">
                <details className="advanced">
                  <summary>{t("Дополнительно: правила вручную и компонент перехвата")}</summary>
                  <label>
                    <span>{isMac ? t("Bundle ID или идентификаторы подписи через запятую") : t("Имена exe или полные пути через запятую")}</span>
                    <input disabled={redirectActive} value={settingsDraft.redirect_processes.join(", ")}
                      onChange={(event) => updateSettings("redirect_processes", event.target.value.split(",").map((name) => name.trim()))} />
                  </label>
                  <label>
                    <span>{t("Компонент перехвата")}</span>
                    <div className="fileField">
                      <input disabled={redirectActive} value={settingsDraft.redirect_cli_path} onChange={(event) => updateSettings("redirect_cli_path", event.target.value)}
                        placeholder={isMac ? "/Applications/ProxyBridge.app/Contents/MacOS/ProxyBridge" : t("Путь к ProxyBridge_CLI.exe")} />
                      <button className="iconButton" disabled={redirectActive} title={t("Выбрать компонент")} aria-label={t("Выбрать компонент")} onClick={async () => {
                        try {
                          const selected = await open({ multiple: false, ...(isMac ? {} : { filters: [{ name: "ProxyBridge CLI", extensions: ["exe"] }] }) });
                          if (typeof selected === "string") updateSettings("redirect_cli_path", selected);
                        } catch (error) { notify(String(error), true); }
                      }}><FolderOpen size={16} /></button>
                    </div>
                  </label>
                  <p className="fieldNote">{isMac ? t("Программы сопоставляются по точным идентификаторам подписи: самого приложения, вложенных .app, .xpc, .appex и программ внутри него. Захваченные DNS-запросы выбранных приложений идут к резолверу из настроек через туннель.") : t("Нужен проверенный комплект ProxyBridge с WinDivert. Системный DNS может идти напрямую.")} {(isMac ? !settingsDraft.macos_app_guard : !settingsDraft.windows_app_guard) && t(" При аварии перехвата прямой выход не блокируется.")}</p>
                <button disabled={busy !== null} onClick={() => runAction("save", async () => {
                  const settings = applicationSettings();
                  await persistSettings(settingsEditor.snapshot(), settings);
                  if (redirectActive || systemDnsProtected) {
                    if (windowsRouteMode !== "selected" || settings.redirect_processes.length || (settings.domain_rules || []).some((r) => r.enabled) || settings.windows_system_dns) return invoke<string>("restart_redirect");
                    await invoke<string>("stop_redirect");
                    return t("Выбор очищен, перехват выключен");
                  }
                  return t("Выбор приложений сохранён");
                })}><Save size={15} />{redirectActive ? t("Применить выбор") : t("Сохранить выбор")}</button>
                </details>
              </footer>
            </section>
          )}

          {activeTab === "domains" && (
            <>
              <div className="notice" hidden={redirect.supports_domains}>{t("Доменные правила применяются только в Windows. На macOS используйте выбор приложений и отключите ранее сохранённые доменные правила.")}</div>
              <DomainsPanel rules={settingsDraft.domain_rules || []} stats={redirect.domain_stats}
                running={redirect.running} busy={busy !== null} canStart={canRedirect && redirect.supports_domains && !windowsTun}
                onChange={(rules) => updateSettings("domain_rules", rules)}
                onSave={() => runAction("save", async () => {
                  await persistSettings(settingsEditor.snapshot(), settingsDraft);
                  if (redirect.running || systemDnsProtected) {
                    return invoke<string>("restart_redirect");
                  }
                  return t("Правила доменов сохранены. Включите перехват, чтобы применить их");
                })}
                onStart={() => runAction("redirect", async () => {
                  await persistSettings(settingsEditor.snapshot(), settingsDraft);
                  return invoke<string>("start_redirect");
                })}
                onStop={() => runAction("redirect", () => invoke<string>("stop_redirect"))} />
            </>
          )}

          {activeTab === "speed" && (
            <SpeedPanel deviceLabel={deviceLabel} connected={connected} live={speedLive} history={speedHistory} serverPing={connected ? latestPing : null}
              tunnelRoute={connected && status.ssh_route?.length ? status.ssh_route : chain.length > 1 ? chain : []} tunnelServer={target}
              tunnelCountry={connected ? status.country_code : ""} hideAddresses={config.settings.hide_sensitive}
              onStart={(kind, direct, provider) => invoke("speedtest_start", { kind, direct, provider }).then(() => invoke<SpeedLive>("speedtest_status").then(setSpeedLive)).catch((error) => setMessage({ text: String(error), error: true }))}
              onCancel={() => invoke("speedtest_cancel").catch(() => undefined)}
              onClear={() => invoke<SpeedRun[]>("speedtest_clear").then(setSpeedHistory).catch(() => undefined)} />
          )}

          {activeTab === "stats" && (
            <StatsPanel sessions={sessions} known={statsApps} channels={liveChannels}
              onClear={() => runAction("save", async () => {
                setSessions(await invoke<SessionRecord[]>("clear_session_history"));
                return t("История сеансов очищена");
              })} />
          )}

          {activeTab === "about" && (
            <AboutPanel platform={redirect.platform} version={status.app_version || "—"} checkUpdates={config.settings.check_updates ?? true}
              onCheckUpdates={(value) => runAction("save", async () => {
                const settings = { ...getConfig().settings, check_updates: value };
                await mutateConfig("save_settings", { settings });
                return value ? t("Обновления будут проверяться при запуске") : t("Проверка обновлений при запуске выключена");
              })}
              servers={config.servers.map((server) => ({ id: server.id, name: server.name }))}
              selectedServerId={config.selected_server_id} release={release} onRelease={setRelease} />
          )}

          {activeTab === "settings" && (
            <SettingsPanel desktop={desktop} appearance={appearance} setAppearance={setAppearance} accent={accent}
              setAccent={setAccent} copiedToken={copiedField === "ipinfo-token"} copyToken={() => copyText(settingsDraft.ipinfo_token, "ipinfo-token")}/>
          )}
        </div>

        {updatePrompt && (
          <div className="modalBackdrop" role="presentation" onMouseDown={(event) => { if (event.target === event.currentTarget) setUpdatePrompt(null); }}>
            <div className="modal" role="dialog" aria-modal="true" aria-labelledby="update-title" onKeyDown={(event) => { if (event.key === "Escape") setUpdatePrompt(null); }}>
              <h2 id="update-title">{t("Доступна версия ")}{updatePrompt.version}</h2>
              <p>{t("Установлена ")}{updatePrompt.current}. {updatePrompt.app && updatePrompt.installable ? t("После загрузки и проверки SHA256 можно установить обновление.") : t("Сборки доступны на странице релиза.")}</p>
              <div className="actions">
                {updatePrompt.app && updatePrompt.installable ? (
                  <button className="primary" autoFocus onClick={() => {
                    setUpdatePrompt(null);
                    invoke("start_update_download", { version: updatePrompt.version })
                      .catch((error) => notify(String(error), true))
                      .finally(() => setActiveTab("about"));
                  }}>{t("Скачать обновление")}</button>
                ) : (
                  <button className="primary" autoFocus onClick={() => {
                    setUpdatePrompt(null);
                    invoke("open_external", { url: updatePrompt.page }).catch((error) => notify(String(error), true));
                  }}>{t("Открыть страницу релиза")}</button>
                )}
                <button onClick={() => setUpdatePrompt(null)}>{t("Позже")}</button>
                <button className="ghost" onClick={() => { try { localStorage.setItem("secret-tunnel.skip-version", updatePrompt.version); } catch { /* asks again next time */ } setUpdatePrompt(null); }}>{t("Пропустить эту версию")}</button>
              </div>
            </div>
          </div>
        )}
        {setupOpen && <SetupWizard serverPurchased={setupPurchased} onContinue={id => {
          setSetupOpen(false); setSetupPurchased(false); setSetupServer(id);
          setSelectedAppsOnly(false); setAppSearch(""); setActiveTab("applications");
        }} onClose={() => { setSetupOpen(false); setSetupPurchased(false); }} onSaved={id => {
          const request = profiles.server.snapshot();
          void reloadConfig().then(next => {
            if (!next || !profiles.server.isCurrent(request)) return;
            const saved = next.servers.find(server => server.id === id);
            if (saved) openServerDraft(saved);
          }).catch(error => notify(String(error), true));
          setActiveTab("servers");
        }}/>}
        {transfer && <ProfileTransfer invitationOnly={transfer.invitationOnly} serverId={transfer.serverId} servers={config.servers} onClose={() => setTransfer(null)} onImported={ids => {
          const request = profiles.server.snapshot();
          const driveTarget = transfer.driveTarget && config.servers.find(server => server.id===transfer.driveTarget);
          void reloadConfig().then(async next => {
            if (!next) return;
            if (driveTarget) {
              const imported = next.servers.find(server => ids.includes(server.id) && server.host===driveTarget.host && server.port===driveTarget.port && server.user===driveTarget.user);
              if (imported) {
                // Import the original final-hop key, retaining this PC's working
                // relay path. Never rewrite the active/original profile.
                if (imported.jump_server_id !== driveTarget.jump_server_id) {
                  await mutateConfig("save_server", {server:{...imported,jump_server_id:driveTarget.jump_server_id}});
                }
                setDriveServerSelection(imported.id);setActiveTab("files");
              }
              else notify(t("Выберите импортированный сервер в разделе «Файлы»."));
              return;
            }
            if(!profiles.server.isCurrent(request))return;
            const imported = next.servers.find(server => server.id === ids[0]);
            if (imported) openServerDraft(imported);
          }).catch(error => notify(String(error), true));
          if (!driveTarget) setActiveTab("servers");
        }}/>}
        {/* Messages sit above the journal, clear of the buttons at the top right. */}
        <div className="toastLane">
          {message && !inlineError && (
            <div className={message.error ? "toast error" : "toast"} role={message.error ? "alert" : "status"}>
              <span>{displayMessage(message.text)}</span>
              <button onClick={() => setMessage(null)} aria-label={t("Скрыть сообщение")}>×</button>
            </div>
          )}
        </div>
        {journalOpen && <LogDock onClose={() => setJournalOpen(false)} logs={logs} busy={busy !== null} hideAddresses={config.settings.hide_sensitive}
          onClear={() => runAction("logs", async () => { await invoke<void>("clear_logs"); return t("Журнал очищен"); })}
          onCopied={(text) => copyText(text, "logs")} />}
      </section>
    </main>
  );
}

ReactDOM.createRoot(document.getElementById("root")!).render(<App />);
