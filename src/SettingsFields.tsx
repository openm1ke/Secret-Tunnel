import React, { useId, useLayoutEffect, useRef, useState } from "react";
import { createPortal } from "react-dom";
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
  const [open, setOpen] = useState(false);
  const anchor = useRef<HTMLSpanElement>(null);
  const tip = useRef<HTMLSpanElement>(null);
  const id = useId();
  useLayoutEffect(() => {
    if (!open || !anchor.current || !tip.current) return;
    const rect = anchor.current.getBoundingClientRect();
    const box = tip.current.getBoundingClientRect();
    const left = Math.max(12, Math.min(rect.left - box.width / 2, innerWidth - box.width - 12));
    const top = rect.top >= box.height + 16 ? rect.top - box.height - 8 : rect.bottom + 8;
    Object.assign(tip.current.style, { left: left + "px", top: Math.max(8, Math.min(innerHeight - box.height - 8, top)) + "px" });
    const close = () => setOpen(false);
    const escape = (event: KeyboardEvent) => { if (event.key === "Escape") close(); };
    window.addEventListener("scroll", close, true);
    window.addEventListener("resize", close);
    window.addEventListener("keydown", escape);
    return () => {
      window.removeEventListener("scroll", close, true);
      window.removeEventListener("resize", close);
      window.removeEventListener("keydown", escape);
    };
  }, [open, text]);
  return <span ref={anchor} className="settingHint" tabIndex={0} role="button" aria-label={t("Подсказка")}
    aria-expanded={open} aria-describedby={open ? id : undefined}
    onClick={event => { event.preventDefault(); setOpen(true); }}
    onKeyDown={event => {
      if (event.key === "Enter" || event.key === " ") { event.preventDefault(); setOpen(value => !value); }
    }}
    onMouseEnter={() => setOpen(true)} onMouseLeave={() => setOpen(false)}
    onFocus={() => setOpen(true)} onBlur={() => setOpen(false)}>
    <HelpCircle size={14}/>
    {open && createPortal(<span id={id} ref={tip} className="tooltip" role="tooltip">{text}</span>, document.body)}
  </span>;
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
