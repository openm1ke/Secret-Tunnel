import { t } from "./i18n";

export type DnsPolicy = { resolver: string; domains?: "system" | "selected" };
export const defaultDns = "1.1.1.1";
const presets = ["1.1.1.1", "9.9.9.9", "8.8.8.8"];
export function validDnsResolver(value: string) {
  const parts = value.split(".");
  if (parts.length !== 4 || parts.some(p => !/^\d{1,3}$/.test(p) || Number(p) > 255 || String(Number(p)) !== p)) return false;
  const [a] = parts.map(Number);
  return a !== 0 && a < 224;
}

export default function DnsSettings({ value, onChange, disabled }: { value?: DnsPolicy; onChange: (dns: DnsPolicy) => void; disabled: boolean }) {
  const resolver = value?.resolver ?? defaultDns;
  const preset = presets.includes(resolver) ? resolver : "custom";
  return <>
    <label><span>{t("DNS через туннель")}</span>
      <select value={preset} disabled={disabled} onChange={event => onChange({ ...value, resolver: event.target.value === "custom" ? "" : event.target.value })}>
        <option value="1.1.1.1">Cloudflare · 1.1.1.1</option>
        <option value="9.9.9.9">Quad9 · 9.9.9.9</option>
        <option value="8.8.8.8">Google · 8.8.8.8</option>
        <option value="custom">{t("Свой IPv4-адрес")}</option>
      </select>
    </label>
    {preset === "custom" && <label><span>{t("Адрес DNS")}</span>
      <input aria-label={t("Адрес DNS")} value={resolver} disabled={disabled} inputMode="decimal" spellCheck={false} autoComplete="off"
        aria-invalid={!validDnsResolver(resolver)} placeholder="10.20.30.53"
        onChange={event => onChange({ ...value, resolver: event.target.value.trim() })}/>
      {!validDnsResolver(resolver) && <span className="fieldNote" role="alert">{t("Укажите IPv4-адрес DNS-сервера, доступного с выхода SSH")}</span>}
    </label>}
    <label><span>{t("DNS для доменных адресов SOCKS")}</span>
      <select value={value?.domains ?? "system"} disabled={disabled} onChange={event => onChange({ resolver, domains: event.target.value as "system" | "selected" })}>
        <option value="system">{t("Системный DNS выхода")}</option>
        <option value="selected">{t("Выбранный DNS")}</option>
      </select>
    </label>
    <p className="fieldNote">{t("Выбранный DNS используется агентом для TCP и UDP, без перехода на системный при ошибке. Нужен обновлённый агент. Системный DNS выхода сохраняет внутренние имена его сети.")}</p>
    <p className="fieldNote">{disabled ? t("Настройка DNS работает со встроенным SSH.")
      : t("Захваченные TCP/UDP-запросы на порт 53 идут к этому DNS с выхода SSH. При ошибке прямой DNS клиента не используется. Изменения — при следующем подключении.")}</p>
    <p className="fieldNote">{t("Для внутренних зон укажите DNS, доступный с выхода SSH. Прямой DNS домашней сети устройства автоматически не включается. DoH/DoT приложений сохраняют свои настройки. Системный DNS Windows может обходить перехват выбранной программы.")}</p>
  </>;
}
