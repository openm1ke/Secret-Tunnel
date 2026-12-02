import { useCallback, useEffect, useLayoutEffect, useRef, useState } from "react";
import { invoke } from "@tauri-apps/api/core";
import { open } from "@tauri-apps/plugin-dialog";
import { ProxyProfile, ServerProfile, emptyProxy, emptyServer, nextId, selectedProxy, selectedServer } from "../appModel";
import { t } from "../i18n";
import { messageText } from "../desktopMessages";
import { DraftSnapshot, useDraft } from "./useDraft";
import type { useDesktopState } from "./useDesktopState";

type DesktopState = ReturnType<typeof useDesktopState>;
type ServerCheck = { id: string; state: "running" | "ok" | "error"; text: string; at: number;
  draft: DraftSnapshot<ServerProfile>; environment: string };

/** Hooks stay mounted with App; switching tabs must not discard a draft. */
export function useProfileEditors(state: DesktopState) {
  const { config, mutateConfig, runAction, notify } = state;
  const server = useDraft(emptyServer);
  const proxy = useDraft(emptyProxy);
  const [showServerHost, setShowServerHost] = useState(false);
  const [check, setCheck] = useState<ServerCheck | null>(null);
  const checkRunning = useRef(false);
  const checkTimer = useRef<number>();
  const alive = useRef(true);
  const lifetime = useRef(0);
  const environment = JSON.stringify({ servers: config.servers, engine: config.settings.ssh_engine,
    tuning: config.settings.ssh_tuning, dns: config.settings.dns, bypass: config.settings.bypass_vpn_for_ssh });
  const currentEnvironment = useRef(environment);
  currentEnvironment.current = environment;

  useLayoutEffect(() => {
    const editedServer = server.snapshot().value;
    const editedProxy = proxy.snapshot().value;
    const nextServer = config.servers.find(item => item.id === editedServer.id) ?? selectedServer(config);
    const nextProxy = config.proxies.find(item => item.id === editedProxy.id) ?? selectedProxy(config);
    server.reconcile(nextServer, editedServer.id !== nextServer.id);
    proxy.reconcile(nextProxy, editedProxy.id !== nextProxy.id);
  }, [config, server.reconcile, server.snapshot, proxy.reconcile, proxy.snapshot]);

  useEffect(() => {
    alive.current = true;
    return () => { alive.current = false; lifetime.current += 1; checkRunning.current = false; window.clearTimeout(checkTimer.current); };
  }, []);

  const updateServer = useCallback(<K extends keyof ServerProfile>(key: K, value: ServerProfile[K]) => {
    server.update(current => ({ ...current, [key]: value,
      host_key_sha256: key === "host" || key === "port" ? null : current.host_key_sha256,
      id: nextId(key, value, current, config.servers) }));
  }, [server.update, config.servers]);

  const updateProxy = useCallback(<K extends keyof ProxyProfile>(key: K, value: ProxyProfile[K]) => {
    proxy.update(current => ({ ...current, [key]: value, id: nextId(key, value, current, config.proxies) }));
  }, [proxy.update, config.proxies]);

  function saveServer() {
    const request = server.snapshot();
    return runAction("save", async () => {
      const next = await mutateConfig("save_server", { server: request.value });
      if (alive.current) server.saved(request, next.servers.find(item => item.id === request.value.id) ?? request.value);
      return t("Сервер «{0}» сохранён", request.value.name);
    });
  }

  function deleteServer() {
    const request = server.snapshot();
    return runAction("delete", async () => {
      const next = await mutateConfig("delete_server", { id: request.value.id });
      if (alive.current && server.isCurrent(request)) server.open(selectedServer(next));
      return t("Сервер удалён");
    });
  }

  function saveProxy() {
    const request = proxy.snapshot();
    return runAction("save", async () => {
      const next = await mutateConfig("save_proxy", { proxy: request.value });
      if (alive.current) proxy.saved(request, next.proxies.find(item => item.id === request.value.id) ?? request.value);
      return t("Прокси «{0}» сохранён", request.value.name);
    });
  }

  function deleteProxy() {
    const request = proxy.snapshot();
    return runAction("delete", async () => {
      const next = await mutateConfig("delete_proxy", { id: request.value.id });
      if (alive.current && proxy.isCurrent(request)) proxy.open(selectedProxy(next));
      return t("Прокси удалён");
    });
  }

  function selectServer() {
    const { value } = server.snapshot();
    return runAction("save", async () => {
      await mutateConfig("select_server", { id: value.id });
      return t("Подключение пойдёт через {0}", value.name);
    });
  }

  function selectProxy() {
    const { value } = proxy.snapshot();
    return runAction("save", async () => {
      await mutateConfig("select_proxy", { id: value.id });
      return t("Туннель будет слушать {0}:{1}", value.host, value.port);
    });
  }

  async function choosePrivateKey() {
    const request = server.snapshot();
    try {
      const selected = await open({ multiple: false, directory: false, title: t("Выберите приватный ключ SSH") });
      if (alive.current && server.isCurrent(request, true) && server.snapshot().value.key_path === request.value.key_path
        && typeof selected === "string" && selected.trim()) updateServer("key_path", selected);
    } catch (error) {
      if (alive.current && server.isCurrent(request, true)) notify(String(error), true);
    }
  }

  // Match requires_embedded_ssh in the backend: OpenSSH cannot enforce a profile's pin.
  const usesEmbeddedCheck = (value: ServerProfile) => Boolean(value.jump_server_id || value.host_key_sha256) || config.settings.ssh_engine === "embedded";
  const checksAgent = (value: ServerProfile) => usesEmbeddedCheck(value) && !config.servers.some(item => item.jump_server_id === value.id);

  async function checkServer() {
    if (checkRunning.current) return;
    checkRunning.current = true;
    const requestLifetime = lifetime.current;
    let timer: number | undefined;
    const draft = server.snapshot();
    const owner = currentEnvironment.current;
    const base = { id: draft.value.id, draft, environment: owner };
    const timeout = usesEmbeddedCheck(draft.value) ? (draft.value.jump_server_id ? 45 : 35) : draft.value.connect_timeout + 10;
    setCheck({ ...base, state: "running", at: Math.floor(Date.now() / 1000),
      text: checksAgent(draft.value) ? t("Проверяем вход по ключу и совместимость агента.") : t("Проверяем вход на сервер по ключу.") });
    const ownsLifetime = () => alive.current && requestLifetime === lifetime.current;
    const ownsResult = () => ownsLifetime() && server.isCurrent(draft) && owner === currentEnvironment.current;
    try {
      const output = await Promise.race([
        invoke<string>("test_server", { server: draft.value }),
        new Promise<never>((_, reject) => {
          timer = window.setTimeout(() => reject(t("Проверка SSH не вернула ответ вовремя. Повторите проверку.")), timeout * 1000);
          checkTimer.current = timer;
        }),
      ]);
      if (ownsLifetime()) setCheck(ownsResult() ? { ...base, state: "ok", at: Math.floor(Date.now() / 1000), text: messageText[output] ?? output } : null);
    } catch (error) {
      if (ownsLifetime()) setCheck(ownsResult() ? { ...base, state: "error", at: Math.floor(Date.now() / 1000), text: String(error) } : null);
    } finally { window.clearTimeout(timer); if (ownsLifetime()) checkRunning.current = false; }
  }

  const serverCheck = check && server.isCurrent(check.draft) && check.environment === environment ? check : null;
  return { server, proxy, updateServer, updateProxy, saveServer, deleteServer, saveProxy, deleteProxy,
    selectServer, selectProxy, choosePrivateKey, checkServer, checksAgent,
    checkingServer: check?.state === "running", serverCheck, showServerHost, setShowServerHost };
}

export type ProfileEditors = ReturnType<typeof useProfileEditors>;
