import { useCallback, useEffect, useRef, useState } from "react";
import { invoke } from "@tauri-apps/api/core";
import type { TrafficPoint } from "../components";
import { AppConfig, AppSettings, BusyAction, RedirectStatus, TunnelStatus, emptyConfig, emptyRedirect, emptyStatus } from "../appModel";
import { sampleLifetime } from "../connectionView";
import { messageText } from "../desktopMessages";
import { DraftSnapshot, useDraft } from "./useDraft";

type ConfigCommand = "save_application_settings" | "save_server" | "delete_server" | "select_server" | "save_proxy" | "delete_proxy" | "select_proxy" | "save_settings";

/** Native data and command ordering live outside the app's presentation. */
export function useDesktopState() {
  const [config, setConfig] = useState(emptyConfig);
  const [sampledAt, setSampledAt] = useState<number | null>(null);
  const [status, setStatus] = useState<TunnelStatus>(emptyStatus);
  const [traffic, setTraffic] = useState<TrafficPoint[]>([]);
  const [logs, setLogs] = useState<string[]>([]);
  const [redirect, setRedirect] = useState<RedirectStatus>(emptyRedirect);
  const [pollError, setPollError] = useState("");
  const [expired, setExpired] = useState(false);
  const [busy, setBusy] = useState<BusyAction>(null);
  const [message, setMessage] = useState<{ text: string; error: boolean; action?: BusyAction } | null>(null);
  const settings = useDraft<AppSettings>(emptyConfig.settings);
  const alive = useRef(true);
  const lifetime = useRef(0);
  const canonical = useRef(emptyConfig);
  const configEpoch = useRef(0);
  const writesPending = useRef(0);
  const writeTail = useRef(Promise.resolve());
  const actionTail = useRef(Promise.resolve());
  const actionsPending = useRef(0);
  const poll = useRef<Promise<void> | null>(null);
  const refreshAgain = useRef(false);

  const notify = useCallback((text: string, error = false, action?: BusyAction) => {
    if (alive.current) setMessage({ text: messageText[text] ?? text, error, action });
  }, []);
  const getConfig = useCallback(() => canonical.current, []);

  const commitConfig = useCallback((next: AppConfig) => {
    canonical.current = next;
    setConfig(next);
    settings.reconcile(next.settings);
  }, [settings.reconcile]);

  const applyConfig = useCallback((next: AppConfig) => {
    if (!alive.current) return;
    configEpoch.current += 1;
    commitConfig(next);
  }, [commitConfig]);

  const mutateConfig = useCallback((command: ConfigCommand, args: Record<string, unknown>) => {
    // Invalidate a poll at submission, including time spent waiting in the queue.
    configEpoch.current += 1;
    writesPending.current += 1;
    const owner = lifetime.current;
    const work = writeTail.current.then(async () => {
      if (!alive.current || owner !== lifetime.current) throw new Error("Window closed");
      const epoch = ++configEpoch.current;
      const next = await invoke<AppConfig>(command, args);
      if (alive.current && owner === lifetime.current && epoch === configEpoch.current) applyConfig(next);
      return next;
    }).finally(() => { writesPending.current -= 1; });
    writeTail.current = work.then(() => undefined, () => undefined);
    return work;
  }, [applyConfig]);

  const reloadConfig = useCallback(async () => {
    await writeTail.current;
    if (!alive.current) return null;
    const owner = lifetime.current;
    const epoch = ++configEpoch.current;
    const next = await invoke<AppConfig>("get_config");
    if (!alive.current || owner !== lifetime.current || epoch !== configEpoch.current || writesPending.current) return null;
    applyConfig(next);
    return next;
  }, [applyConfig]);

  const refreshAll = useCallback(async () => {
    if (!alive.current) return;
    if (poll.current) {
      // A command's refresh must not be lost behind an already running poll.
      refreshAgain.current = true;
      return poll.current;
    }
    const owner = lifetime.current;
    const work = async () => {
      do {
        refreshAgain.current = false;
        const epoch = configEpoch.current;
        try {
          const [nextConfig, nextStatus, nextTraffic, nextLogs, nextRedirect] = await Promise.all([
            invoke<AppConfig>("get_config"), invoke<TunnelStatus>("tunnel_status"),
            invoke<TrafficPoint[]>("traffic_history"), invoke<string[]>("get_logs"), invoke<RedirectStatus>("redirect_status"),
          ]);
          if (!alive.current || owner !== lifetime.current) return;
          setSampledAt(performance.now()); setStatus(nextStatus); setTraffic(nextTraffic); setLogs(nextLogs); setRedirect(nextRedirect); setExpired(false); setPollError("");
          if (epoch === configEpoch.current && !writesPending.current) commitConfig(nextConfig);
        } catch (error) {
          if (alive.current && owner === lifetime.current) setPollError(String(error));
        }
      } while (refreshAgain.current && alive.current && owner === lifetime.current);
    };
    poll.current = work();
    try { await poll.current; } finally {
      poll.current = null;
      if (refreshAgain.current && alive.current) void refreshAll();
    }
  }, [commitConfig]);

  const runAction = useCallback((action: BusyAction, callback: () => Promise<string | void>) => {
    const owner = lifetime.current;
    if (!alive.current) return Promise.resolve();
    actionsPending.current += 1;
    setBusy(action);
    const work = actionTail.current.then(async () => {
      if (!alive.current || owner !== lifetime.current) return;
      setBusy(action); setMessage(null);
      try {
        const output = await callback();
        if (output && owner === lifetime.current) notify(output);
      } catch (error) {
        if (owner === lifetime.current) notify(String(error), true, action);
      } finally {
        if (alive.current && owner === lifetime.current) await refreshAll();
      }
    }).finally(() => {
      actionsPending.current -= 1;
      if (alive.current && owner === lifetime.current && actionsPending.current === 0) setBusy(null);
    });
    actionTail.current = work.then(() => undefined, () => undefined);
    return work;
  }, [notify, refreshAll]);

  const persistSettings = useCallback(async (request: DraftSnapshot<AppSettings>, value = request.value) => {
    const next = await mutateConfig("save_settings", { settings: value });
    if (alive.current) settings.saved(request, next.settings);
    return next;
  }, [mutateConfig, settings.saved]);

  const persistApplications = useCallback(async (request: DraftSnapshot<AppSettings>, patch: Partial<AppSettings>) => {
    const next = await mutateConfig("save_application_settings", { patch });
    if (alive.current) settings.savedFields(request, next.settings, Object.keys(patch) as (keyof AppSettings)[]);
    return next;
  }, [mutateConfig, settings.savedFields]);

  const updateSettings = useCallback(<K extends keyof AppSettings>(key: K, value: AppSettings[K]) => {
    settings.update(previous => ({ ...previous, [key]: value }));
  }, [settings.update]);

  useEffect(() => {
    alive.current = true;
    let timer: number | undefined;
    const syncVisibility = () => {
      window.clearInterval(timer);
      if (document.visibilityState === "hidden") return;
      void refreshAll();
      timer = window.setInterval(() => { if (!poll.current) void refreshAll(); }, 2500);
    };
    syncVisibility();
    document.addEventListener("visibilitychange", syncVisibility);
    return () => {
      alive.current = false;
      lifetime.current += 1;
      document.removeEventListener("visibilitychange", syncVisibility);
      window.clearInterval(timer);
    };
  }, [refreshAll]);

  // IPC can stall without another render. Expire the last sample even then.
  useEffect(() => {
    const timeout = window.setTimeout(() => setExpired(true), sampleLifetime);
    return () => window.clearTimeout(timeout);
  }, [sampledAt]);

  useEffect(() => {
    if (!message || message.error) return;
    const timer = window.setTimeout(() => setMessage(null), 4500);
    return () => window.clearTimeout(timer);
  }, [message]);

  const fresh = sampledAt !== null && !expired;
  const unavailable = !fresh && (expired || !!pollError);
  return { config, status, sampledAt, traffic, logs, redirect, fresh, unavailable, pollError, busy, message, setMessage, notify,
    settings, settingsDraft: settings.value, updateSettings, persistSettings, persistApplications,
    applyConfig, getConfig, mutateConfig, reloadConfig, refreshAll, runAction };
}
