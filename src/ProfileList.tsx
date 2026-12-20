import { useEffect, useState, type KeyboardEvent, type ReactNode } from "react";
import { Search, Star } from "lucide-react";
import { t } from "./i18n";

type Profile = { id: string; name: string };

export default function ProfileList<T extends Profile>({ items, label, editing, selected, onOpen, children }: {
  items: T[]; label: string; editing: string; selected: string;
  onOpen: (item: T) => void; children: (item: T) => ReactNode;
}) {
  const [query, setQuery] = useState("");
  useEffect(() => {
    if (!editing) setQuery("");
  }, [editing]);
  const filter = query.trim().toLowerCase();
  const matches = filter ? items.filter(item => item.name.toLowerCase().includes(filter)) : items;
  const entry = matches.find(item => item.id === editing) ?? matches[0];

  // Explore a long list without replacing an unsaved draft until Enter or Space.
  function moveFocus(event: KeyboardEvent<HTMLButtonElement>, index: number) {
    const target = { ArrowUp: index - 1, ArrowDown: index + 1, Home: 0, End: matches.length - 1 }[event.key];
    if (target === undefined) return;
    event.preventDefault();
    const row = event.currentTarget.parentElement?.children[Math.max(0, Math.min(matches.length - 1, target))];
    if (row instanceof HTMLButtonElement) row.focus();
  }
  return <>
    {(items.length > 5 || query) && <label className="search profileSearch">
      <Search size={16}/><input type="search" aria-label={t("Поиск по названию")} placeholder={t("Поиск по названию")}
        value={query} onChange={event => setQuery(event.target.value)} />
    </label>}
    <div className="profileList" role="listbox" aria-label={label}>
      {matches.map((item, index) => (
        <button key={item.id} role="option" aria-selected={item.id === editing} tabIndex={item === entry ? 0 : -1}
          className={item.id === editing ? "profileItem editing" : "profileItem"}
          onKeyDown={event => moveFocus(event, index)} onClick={() => onOpen(item)}>
          <span className="profileName" title={item.name}>
            <span>{item.name}</span>
            {item.id === selected && <Star size={15} fill="currentColor" role="img" aria-label={t("для подключения")}/>}
          </span>
          {children(item)}
        </button>
      ))}
    </div>
    {!!filter && !matches.length && <p className="emptyHint" role="status">{t("Нет совпадений")}</p>}
  </>;
}
