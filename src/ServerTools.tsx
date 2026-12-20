import { Server } from "lucide-react";
import { t } from "./i18n";

export function ToolServer({ servers, value, disabled = false, onChange, id }: {
  id?: string;
  servers: { id: string; name: string }[];
  value: string;
  disabled?: boolean;
  onChange: (id: string) => void;
}) {
  return <label className="toolServer">
    <Server size={16} aria-hidden="true"/>
    <select id={id} aria-label={t("Сервер")} value={value}
      title={servers.find(server => server.id === value)?.name}
      disabled={disabled || !servers.length} onChange={event => onChange(event.target.value)}>
      {!servers.length && <option value="">{t("Нет серверов")}</option>}
      {servers.map(server => <option key={server.id} value={server.id}>{server.name}</option>)}
    </select>
  </label>;
}

export function ToolConnectionInfo({ terminal = false }: { terminal?: boolean }) {
  return <details className="toolConnectionInfo">
    <summary>{terminal ? t("Отдельное SSH-соединение. Команды выполняются на выбранном сервере.")
      : t("Только чтение. Не меняем настройки, не используем sudo и не обновляем пакеты.")}</summary>
    {terminal && <p>{t("sudo может запросить пароль. Автоматического повтора команд нет.")}</p>}
    <p>{t("Подлинность сервера проверяется по отпечатку в профиле или ранее сохранённой записи known_hosts. Ключ доступа для входа берётся из профиля.")}</p>
  </details>;
}
