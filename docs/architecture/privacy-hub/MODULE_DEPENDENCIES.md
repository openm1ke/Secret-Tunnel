# Зависимости модулей

Первый модуль Share использует минимальное object store и очередь upload без полного Drive. Стрелка от потребителя к ресурсу. Установка функций идёт по зависимостям. Наблюдения потребляют события и не меняют сетевые правила.

```mermaid
flowchart TD
  Tunnel --> Core
  Tunnel --> SSH
  DNS --> Tunnel
  Firewall --> Tunnel
  Radar --> Monitor
  Monitor --> Core
  Vault --> Core
  Terminal --> SSH
  SFTP --> SSH
  Download --> SFTP
  Download --> JobStore
  Share --> FileCrypto
  Share --> JobStore
  Share --> ObjectStore
  Share --> SSH
  Inbox --> Share
  Drive --> ObjectStore
  Drive --> FileCrypto
  Drop --> FileCrypto
  Drop -. "если нужен relay" .-> Share
  Backup --> ObjectStore
  Notes --> Vault
  Clipboard --> FileCrypto
  Chat --> MatrixSDK
  Network --> MeshProvider
  Relay --> SSH
  Remote --> Relay
  Browser --> NativeHost
  NativeHost --> Tunnel
  SSH --> Core
  FileCrypto --> Core
  JobStore --> Core
  ObjectStore --> Core
```

- **Общие для файлов** — идентификатор объекта, размер, версия, подтверждение операции, контракт потокового чтения, квоты и модель возобновления. Временная Share-ссылка и постоянная Drive-версия получают отдельные полномочия и сроки хранения.
- **Общие для устройств** — подтверждение отпечатка, ключ на устройство, журнал изменений и отзыв. SSH, ключи файлов, мессенджер и mesh используют отдельные ключи. Компрометация одного набора не даёт полномочия другого.
- **Общие для сети** — состояние транспорта, политика DNS, контролируемый тест, метрики без payload. Firewall применяет правила, Radar показывает результат. Публичный HTTPS, серверная загрузка и Matrix не меняют правила устройства.
- **Конфликты** — одна активная Android VPN на пользователя/профиль, Wintun и WinDivert в одном режиме захвата мешают проверять владение маршрутом, конкуренция файловых заданий с голосом за upstream и CPU, повторный SSH-путь к VPS через собственный TUN, блокировка запуска при закрытом хранилище, синхронизация удаления с неизменяемыми backup snapshots.
