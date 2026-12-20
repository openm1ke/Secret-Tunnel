import { invoke } from "@tauri-apps/api/core";
import { useState } from "react";
import { t, translateMessage } from "./i18n";
import type { RedirectStatus } from "./appModel";

export function windowsSystemDnsStatus(redirect: RedirectStatus) {
  if (redirect.system_dns_protected) {
    return redirect.system_dns_blocking
      ? t("Защита DNS включена: прямые запросы заблокированы, ожидаем SSH и перехват.")
      : t("Защита DNS включена: обычный DNS направляется через SSH.");
  }
  if (redirect.application_guard?.error || redirect.system_dns_protected === undefined) {
    return t("Состояние защиты системного DNS Windows не подтверждено.");
  }
  return t("Защита системного DNS Windows выключена.");
}

export type DnsPolicy = { resolver: string; domains?: "system" | "selected"; tls?: { server_name: string; port: number } | null };
export const defaultDns = "1.1.1.1";
export const adGuardDns: DnsPolicy = { resolver: "94.140.14.14", domains: "selected", tls: { server_name: "dns.adguard-dns.com", port: 853 } };
export function isAdGuardDns(value?: DnsPolicy) {
  return value?.resolver === adGuardDns.resolver && value.domains === "selected"
    && value.tls?.server_name === adGuardDns.tls!.server_name && value.tls.port === 853;
}
export const dnsTlsNames: Record<string,string> = { "1.1.1.1": "one.one.one.one", "9.9.9.9": "dns.quad9.net", "8.8.8.8": "dns.google", "94.140.14.14": "dns.adguard-dns.com", "94.140.15.15": "dns.adguard-dns.com" };

export function DnsSupportCheck({ dns, serverName, disabled }: { dns?: DnsPolicy; serverName: string; disabled: boolean }) {
  const [result, setResult] = useState<{ state: "checking" | "ok" | "error"; detail?: string }>();
  const checking = result?.state === "checking";

  if (!dns?.tls && dns?.domains !== "selected") return null;

  async function check() {
    setResult({ state: "checking" });
    try {
      await invoke("check_dns_support", { dns });
      setResult({ state: "ok" });
    } catch (error) {
      setResult({ state: "error", detail: String(error) });
    }
  }

  return <div>
    <button className="ghost" type="button" disabled={disabled || checking || !serverName || !validDnsPolicy(dns)} onClick={check}>
      {checking ? t("Проверяем…") : t("Проверить поддержку DNS на сервере")}
    </button>
    {serverName && <p className="fieldNote">{t("Выход проверки — {0}. Перехват при проверке не включается.", serverName)}</p>}
    {result?.state === "ok" && <p className="fieldNote" role="status">{t("Сервер поддерживает выбранный режим DNS.")}</p>}
    {result?.state === "error" && <p className="connectionError" role="alert">{translateMessage(result.detail ?? "")}</p>}
  </div>;
}
export function validDnsPolicy(value?: DnsPolicy) {
  const tls=value?.tls;
  return validDnsResolver(value?.resolver ?? defaultDns) && (!tls || value?.domains === "selected" && Number.isInteger(tls.port) && tls.port > 0 && tls.port <= 65535 && tls.server_name.length <= 253 && tls.server_name.split(".").every(label=>/^[a-zA-Z0-9](?:[a-zA-Z0-9-]{0,61}[a-zA-Z0-9])?$/.test(label)));
}
const presets = ["1.1.1.1", "9.9.9.9", "8.8.8.8"];
export function validDnsResolver(value: string) {
  const parts = value.split(".");
  if (parts.length !== 4 || parts.some(p => !/^\d{1,3}$/.test(p) || Number(p) > 255 || String(Number(p)) !== p)) return false;
  const [a] = parts.map(Number);
  return a !== 0 && a < 224;
}

export default function DnsSettings({ value, onChange, disabled }: { value?: DnsPolicy; onChange: (dns: DnsPolicy) => void; disabled: boolean }) {
  const resolver = value?.resolver ?? defaultDns;
  const preset = isAdGuardDns(value) ? adGuardDns.resolver : presets.includes(resolver) ? resolver : "custom";
  return <>
    <label><span>{t("DNS через туннель")}</span>
      <select value={preset} disabled={disabled} onChange={event => onChange(event.target.value === adGuardDns.resolver
        ? { ...adGuardDns, tls: { ...adGuardDns.tls! } }
        : { ...value, resolver: event.target.value === "custom" ? "" : event.target.value, tls: value?.tls ? { ...value.tls, server_name: dnsTlsNames[event.target.value] ?? "" } : undefined })}>
        <option value="1.1.1.1">Cloudflare · 1.1.1.1</option>
        <option value="9.9.9.9">Quad9 · 9.9.9.9</option>
        <option value="8.8.8.8">Google · 8.8.8.8</option>
        <option value="94.140.14.14">{t("AdGuard DNS · блокировка рекламы · DoT")}</option>
        <option value="custom">{t("Свой IPv4-адрес")}</option>
      </select>
    </label>
    {isAdGuardDns(value) && <p className="fieldNote">{t("AdGuard DNS блокирует рекламные и отслеживающие домены. Не убирает всю рекламу Twitch и YouTube. DoH/DoT приложений могут обходить этот DNS. Изменения — при следующем подключении.")}</p>}
    {preset === "custom" && <label><span>{t("Адрес DNS")}</span>
      <input aria-label={t("Адрес DNS")} value={resolver} disabled={disabled} inputMode="decimal" spellCheck={false} autoComplete="off"
        aria-invalid={!validDnsResolver(resolver)} placeholder="10.20.30.53"
        onChange={event => onChange({ ...value, resolver: event.target.value.trim() })}/>
      {!validDnsResolver(resolver) && <span className="fieldNote" role="alert">{t("Укажите IPv4-адрес DNS-сервера, доступного с выхода SSH")}</span>}
    </label>}
    <label><span>{t("DNS для доменных адресов SOCKS")}</span>
      <select value={value?.domains ?? "system"} disabled={disabled || !!value?.tls} onChange={event => onChange({ ...value, resolver, domains: event.target.value as "system" | "selected" })}>
        <option value="system">{t("Системный DNS выхода")}</option>
        <option value="selected">{t("Выбранный DNS")}</option>
      </select>
    </label>
    <label><span>{t("DNS от VPS до резолвера")}</span>
      <select value={value?.tls ? "tls" : "plain"} disabled={disabled} onChange={event=>onChange({ ...value, resolver,
        domains: event.target.value === "tls" ? "selected" : value?.domains,
        tls: event.target.value === "tls" ? {server_name: dnsTlsNames[resolver] ?? "", port:853} : undefined })}>
        <option value="plain">{t("Обычный DNS")}</option><option value="tls">DNS over TLS (DoT)</option>
      </select>
    </label>
    {value?.tls && <>
      <div className="tlsFields"><label><span>{t("TLS-имя DNS-сервера")}</span><input value={value.tls.server_name} disabled={disabled} autoComplete="off" spellCheck={false}
        onChange={event=>onChange({...value, tls:{...value.tls!, server_name:event.target.value.trim()}})} /></label>
      <label><span>{t("Порт DoT")}</span><input value={value.tls.port || ""} disabled={disabled} type="number" min="1" max="65535"
        onChange={event=>onChange({...value, tls:{...value.tls!, port:Number(event.target.value)}})} /></label></div>
      <p className="fieldNote">{t("Сертификат проверяется по TLS-имени. Соединение открывается по указанному IP без DNS-запроса на VPS. При ошибке DoT обычный DNS не включается. Нужен обновлённый агент.")}</p>
      {!validDnsPolicy(value) && <p className="fieldNote" role="alert">{t("Укажите TLS-имя DNS-сервера и порт DoT")}</p>}
    </>}
    {disabled && <p className="fieldNote">{t("Настройка DNS работает со встроенным SSH.")}</p>}
    <details className="settingHelp">
      <summary>{t("Как используется DNS")}</summary>
      <p className="fieldNote">{t("Выбранный DNS используется агентом для TCP и UDP, без перехода на системный при ошибке. Нужен обновлённый агент. Системный DNS выхода сохраняет внутренние имена его сети.")}</p>
      <p className="fieldNote">{t("Захваченные TCP/UDP-запросы на порт 53 идут к этому DNS с выхода SSH. При ошибке прямой DNS клиента не используется. Изменения — при следующем подключении.")}</p>
      <p className="fieldNote">{t("Для внутренних зон укажите DNS, доступный с выхода SSH. Прямой DNS домашней сети устройства автоматически не включается. DoH/DoT приложений сохраняют свои настройки. Системный DNS Windows может обходить перехват выбранной программы.")}</p>
    </details>
  </>;
}
