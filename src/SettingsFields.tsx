import type React from "react";
import { HelpCircle } from "lucide-react";
import { t } from "./i18n";
import type { UdpWindow } from "./appModel";

// The same choices as on Android, so a profile reads the same on both.
const udpPresets: { id: string; label: string; value: UdpWindow | null }[] = [
  { id: "auto", get label() { return t("По умолчанию"); }, value: null },
  { id: "256", get label() { return t("256 КиБ · 192 слота"); }, value: { bytes: 262144, slots: 192 } },
  { id: "1024", get label() { return t("1 МиБ · 512 слотов"); }, value: { bytes: 1048576, slots: 512 } },
];

function SettingHint({ text }: { text: string }) {
  return (
    <span className="settingHint" tabIndex={0} aria-label={text}>
      <HelpCircle size={14} />
      <span className="tooltip" role="tooltip">{text}</span>
    </span>
  );
}

export function SettingLabel({ children, hint }: { children: React.ReactNode; hint: string }) {
  return <span className="settingLabel"><span>{children}</span><SettingHint text={hint} /></span>;
}

export function UdpWindowField({ title, hint, value, onChange }: { title: string; hint: string; value?: UdpWindow | null; onChange: (value: UdpWindow | null) => void }) {
  const preset = !value ? "auto" : udpPresets.find((item) => item.value?.bytes === value.bytes && item.value?.slots === value.slots)?.id ?? "manual";
  return (
    <>
      <label>
        <SettingLabel hint={hint}>{title}</SettingLabel>
        <select value={preset} onChange={(event) => {
          const id = event.target.value;
          onChange(id === "manual" ? { bytes: 524288, slots: 256 } : udpPresets.find((item) => item.id === id)?.value ?? null);
        }}>
          {udpPresets.map((item) => <option key={item.id} value={item.id}>{item.label}</option>)}
          <option value="manual">{t("Вручную")}</option>
        </select>
      </label>
      {preset === "manual" && value && (
        <div className="udpManual">
          <label className="inlineNumber"><span>{t("Окно, КиБ (64–1024)")}</span>
            <input type="number" min={64} max={1024} value={value.bytes / 1024} onChange={(event) => onChange({ ...value, bytes: Math.round(Number(event.target.value)) * 1024 })} /></label>
          <label className="inlineNumber"><span>{t("Слоты (4–512)")}</span>
            <input type="number" min={4} max={512} value={value.slots} onChange={(event) => onChange({ ...value, slots: Math.round(Number(event.target.value)) })} /></label>
        </div>
      )}
    </>
  );
}
