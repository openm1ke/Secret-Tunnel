import { Activity, FolderOpen, Gauge, House, LayoutGrid, Server, Settings, SquareTerminal } from "lucide-react";
import type { Tab } from "./appModel";
import { t } from "./i18n";

const sections = {
  connect: { label: "Обзор", icon: House, tabs: ["connect"] },
  servers: { label: "Серверы", icon: Server, tabs: ["servers", "catalog"] },
  applications: { label: "Приложения", icon: LayoutGrid, tabs: ["applications", "domains"] },
  files: { label: "Файлы", icon: FolderOpen, tabs: ["files"] },
  privacy: { label: "Диагностика", icon: Gauge, tabs: ["privacy", "speed", "stats"] },
  terminal: { label: "SSH-терминал", icon: SquareTerminal, tabs: ["terminal"] },
  monitor: { label: "Монитор сервера", icon: Activity, tabs: ["monitor"] },
  settings: { label: "Настройки", icon: Settings, tabs: ["settings", "proxies", "about"] },
} as const;
type Section = keyof typeof sections;
const labels: Partial<Record<Tab, string>> = {
  applications: "Список", domains: "Домены", servers: "Профили", catalog: "Каталог серверов",
  privacy: "Приватность", speed: "Скорость", stats: "Статистика", settings: "Общие",
  proxies: "Локальный прокси", about: "О программе",
};

export function workspaceSection(tab: Tab): Section {
  return (Object.keys(sections) as Section[]).find(key => (sections[key].tabs as readonly Tab[]).includes(tab))!;
}
export function workspaceTitle(tab: Tab) { return t(sections[workspaceSection(tab)].label); }

export function WorkspaceNavigation({ activeTab, onNavigate, filesAvailable, updateAvailable }: {
  activeTab: Tab; onNavigate: (tab: Tab) => void; filesAvailable: boolean; updateAvailable: boolean;
}) {
  const active = workspaceSection(activeTab);
  const button = (key: Section) => {
    const section = sections[key], Icon = section.icon;
    const label = t(section.label);
    return <button key={key} className={active === key ? "active" : ""} title={label} aria-label={label}
      aria-current={active === key ? "page" : undefined} onClick={() => onNavigate(key)}>
      <Icon size={18} aria-hidden="true"/><span>{label}</span>
      {key === "settings" && updateAvailable && <em title={t("Доступно обновление")}>{t("новое")}</em>}
    </button>;
  };
  return <>
    <nav className="tabs workspacePrimaryNav" aria-label={t("Разделы")}>
      {(["connect", "servers", "applications", "files", "privacy"] as Section[])
        .filter(key => key !== "files" || filesAvailable).map(button)}
    </nav>
    <nav className="tabs workspaceToolsNav" aria-label={t("Инструменты")}>
      <h2>{t("Инструменты")}</h2>
      {button("terminal")}{button("monitor")}
    </nav>
    <nav className="tabs workspaceSettingsNav" aria-label={t("Настройки приложения")}>{button("settings")}</nav>
  </>;
}

export function WorkspaceSubnav({ activeTab, onNavigate }: { activeTab: Tab; onNavigate: (tab: Tab) => void }) {
  const section = sections[workspaceSection(activeTab)];
  if (section.tabs.length === 1) return null;
  return <nav className="workspaceSubnav" aria-label={t("Страницы раздела")}>
    {section.tabs.map(tab => <button key={tab} onClick={() => onNavigate(tab)}
      aria-current={tab === activeTab ? "page" : undefined}>{t(labels[tab]!)}</button>)}
  </nav>;
}
