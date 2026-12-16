import { useEffect, useState } from "react";
import { invoke } from "@tauri-apps/api/core";
import { type ServerProfile, serverChain } from "./appModel";
import { t, translateMessage } from "./i18n";

/** A successful SSH login is not permission to replace an encrypted Drive key. */
export default function DriveAccessHelp({ server, servers, onSelect, onEdit, onImport }: {
  server: ServerProfile; servers: ServerProfile[]; onSelect: (id: string) => void; onEdit?: (id: string) => void; onImport?: (id: string) => void;
}) {
  const [fingerprint, setFingerprint] = useState("");
  const [error, setError] = useState("");
  useEffect(() => {
    let current=true;
    invoke<{fingerprint: string}>("ssh_key_state", { keyPath: server.key_path }).then(value => {
      if(current)setFingerprint(value.fingerprint);
    }).catch(value => {if(current)setError(String(value));});
    return () => {current=false;};
  }, [server.key_path]);
  const alternatives=servers.filter(item => item.id!==server.id && item.host.trim().toLowerCase()===server.host.trim().toLowerCase() && item.port===server.port && item.user===server.user);
  return <section className="driveAccessHelp" aria-label={t("Доступ к зашифрованному Drive")}>
    <h3>{t("Проверьте ключ конечного сервера")}</h3>
    <p>{t("Для промежуточного сервера нужен его ключ SSH, а для файлов — исходный ключ конечного сервера. Успешный SSH-вход с другим ключом не расшифровывает файлы.")}</p>
    <dl>
      <div><dt>{t("Маршрут SSH")}</dt><dd>{(serverChain(server,servers) || [server.name]).join(" → ")}</dd></div>
      <div><dt>{t("Конечный сервер")}</dt><dd>{server.name} · {server.user} · {server.port}</dd></div>
      <div><dt>{t("Файл ключа SSH")}</dt><dd>{server.key_path}</dd></div>
      <div><dt>{t("Отпечаток ключа SSH")}</dt><dd>{fingerprint || (error ? translateMessage(error) : t("Проверяем…"))}</dd></div>
    </dl>
    <p className="fieldNote">{t("Сверьте ключ, адрес, порт и пользователя с устройством или профилем, где файлы открываются. Существующее хранилище не пересоздаётся.")}</p>
    <p>{t("На первом ПК откройте «Серверы → Поделиться» для конечного сервера. На этом ПК импортируйте зашифрованный профиль и введите код переноса отдельно. Ссылка сама по себе не раскрывает SSH-ключ.")}</p>
    <p className="fieldNote">{t("Импортированный профиль Drive сохранит маршрут через промежуточный сервер этого ПК. Активное подключение не переключается.")}</p>
    <div className="actions">
      {onImport && <button className="primary" onClick={() => onImport(server.id)}>{t("Импортировать профиль с другого ПК")}</button>}
      {onEdit && <button className="ghost" onClick={() => onEdit(server.id)}>{t("Проверить настройки сервера")}</button>}
      {alternatives.map(item => <button key={item.id} onClick={() => onSelect(item.id)}>{t("Открыть через профиль {0}",item.name)}</button>)}
    </div>
  </section>;
}
