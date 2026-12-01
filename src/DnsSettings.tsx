import { t } from "./i18n";

export type DnsPolicy = { resolver: string };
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
      <select value={preset} disabled={disabled} onChange={event => onChange({ resolver: event.target.value === "custom" ? "" : event.target.value })}>
        <option value="1.1.1.1">Cloudflare · 1.1.1.1</option>
        <option value="9.9.9.9">Quad9 · 9.9.9.9</option>
        <option value="8.8.8.8">Google · 8.8.8.8</option>
        <option value="custom">{t("Свой IPv4-адрес")}</option>
      </select>
    </label>
    {preset === "custom" && <label><span>{t("Адрес DNS")}</span>
      <input aria-label={t("Адрес DNS")} value={resolver} disabled={disabled} inputMode="decimal" spellCheck={false} autoComplete="off"
        aria-invalid={!validDnsResolver(resolver)} placeholder="10.20.30.53"
        onChange={event => onChange({ resolver: event.target.value.trim() })}/>
      {!validDnsResolver(resolver) && <span className="fieldNote" role="alert">{t("Укажите IPv4-адрес DNS-сервера, доступного с выхода SSH")}</span>}
    </label>}
    <p className="fieldNote">{disabled ? t("Настройка DNS работает со встроенным SSH.")
      : t("Захваченные TCP/UDP-запросы на порт 53 идут к этому DNS с выхода SSH. При ошибке прямой DNS клиента не используется. Изменения — при следующем подключении.")}</p>
    <p className="fieldNote">{t("Доменные адреса SOCKS разрешает система выходного сервера. DoH/DoT приложений сохраняют свои настройки. Системный DNS Windows может обходить перехват выбранной программы.")}</p>
  </>;
}
