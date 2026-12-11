# Secret Tunnel Personal Privacy Hub

**Архитектурный аудит и план развития** · 11 декабря 2026 г. · [срез 0.3.50 / d0167ef](https://github.com/openm1ke/Secret-Tunnel/tree/d0167efa3dc1f431fcc438b197a3298e3641c660)

**Итог.** Backend First сохраняет текущий туннель, SSH-профили и Classic TCP. Первый новый серверный модуль — Secret Share. Владелец шифрует файл, отправляет его на свой VPS и создаёт HTTPS-ссылку на заданный срок. Получателю достаточно браузера. Развитие Download, Drive и Chat опирается на проверенный файловый слой. [ADR](adr/0005-backend-first-share.md), [MVP](MVP_DEFINITION.md)

## Ответы для Backend First

| № | Вопрос | Ответ |
| --- | --- | --- |
| 1 | Как развить существующий агент? | Сохранить STDIO и текущий сетевой режим. Добавить обнаружение Share и отдельный серверный процесс, который живёт независимо от SSH клиента. [Backend](SERVER_ARCHITECTURE.md) |
| 2 | Что переиспользуем? | SSH engine, проверку host key, профиль, текущий TCP/UDP/DNS и подписанные обновления. [Аудит](CURRENT_ARCHITECTURE_AUDIT.md) |
| 3 | Что добавляем первым? | Версии и health Share, приватные команды владельца, квоту, durable object и HTTPS-выдачу. |
| 4 | Как установить? | Проверить SSH host key, ресурсы, версии и подпись. До публикации проверить HTTPS, доступность и отдельную роль. Показать изменения и процедуру rollback. [Backend](SERVER_ARCHITECTURE.md) |
| 5 | Как организовать модули? | Capability по конкретным сервисам, версии и здоровье. Полноценный Module Manager после появления второго модуля и реальных зависимостей. |
| 6 | Как обрабатывать фоновые операции? | Состояние upload сохраняется в backend. Выдача продолжает жить после закрытия отправителя. Download позже использует отдельный worker и durable jobs. |
| 7 | Как использовать SSH/STMUX? | SSH проверяет владельца и возит command/data потоки, STMUX продолжает сетевую работу. Bulk идёт отдельно с лимитом при подтверждении A/B. [Транспорт](TRANSPORT_PROTOCOL_DESIGN.md) |
| 8 | Как убрать дублирование? | Общие профиль, host trust, capability, object ID, квоты и состояние операций. Classic получает текущий TCP без второй файловой архитектуры. |
| 9 | Как изолировать модули? | Разные UID и ACL. Public read API получает только нужный ciphertext, управление доступно по SSH. [Модель угроз](SECURITY_THREAT_MODEL.md) |
| 10 | Как ограничить малые VPS? | Резерв диска, предел staging и готовых объектов, cgroup, скорость и число выдач. Измерить 512 МиБ и 1 ГиБ. [Ресурсы](RESOURCE_REQUIREMENTS.md) |
| 11 | Самый быстрый Download? | Контракт jobs поверх готового файлового слоя. HTTPS и Storage Mode с готовым daemon в отдельной роли. |
| 12 | Как проверить Streaming? | Изолированный эксперимент с quota, честным HAVE, crash/restart и 100 ГБ. Отдельная приёмка. [Torrent POC](TORRENT_ENGINE_RESEARCH.md) |
| 13 | Что общего у Drive, Share, Drop, Inbox? | Объекты, хеш, версия, квоты и подтверждение. Разные ключи, роли и сроки доступа. [Файлы](FILE_SHARING_ARCHITECTURE.md) |
| 14 | Как подготовить Chat? | Поздний Matrix SDK пилот со своим homeserver. Файловые операции переиспользуются, доставка и identity имеют отдельный контур. [Chat](CHAT_ARCHITECTURE.md) |
| 15 | Что минимально для Share? | Desktop отправитель, установленный сервис на Linux VPS, TLS, ограниченное чтение по токену, клиентское шифрование, TTL и отзыв. |
| 16 | Что можно вести параллельно? | Криптоформат и проба браузера, SSH capability и lifecycle Share, реальные сетевые проверки Windows. Лабораторный torrent только при наличии времени и стенда. |
| 17 | Порядок разработки? | Криптоформат + backend discovery → durable upload → HTTPS/TTL/отзыв → desktop и подписанная поставка → расширенные файловые функции. [Backlog](DEVELOPMENT_ROADMAP.md) |
| 18 | Что исключить из Classic? | Новые файловые менеджеры, отдельную очередь заданий и разработку двойной бизнес-логики. Существующий TCP остаётся поддержанным. |
| 19 | Какие новые риски? | Совместимость и lifecycle backend, публичный HTTPS и supply chain viewer, утрата доступа или ключа, квоты VPS. Каждый имеет свой gate и сообщение об ошибке. [Риски](RISK_REGISTER.md) |
| 20 | Как выпустить раньше? | Закрытый кандидат Share с одним файлом и воспроизводимой установкой на свой тестовый VPS. Затем развернуть весь пользовательский сценарий с подтверждённым TTL и отзывом. [MVP](MVP_DEFINITION.md) |


## Навигация

- **Что уже работает** — [архитектурный аудит](CURRENT_ARCHITECTURE_AUDIT.md), [платформы](PLATFORM_COMPATIBILITY.md), [конкуренты](COMPETITOR_ANALYSIS.md).
- **Устройство системы** — [видение](PRODUCT_VISION.md), [целевая архитектура](TARGET_ARCHITECTURE.md), [клиент](CLIENT_ARCHITECTURE.md), [сервер](SERVER_ARCHITECTURE.md), [транспорт](TRANSPORT_PROTOCOL_DESIGN.md), [зависимости](MODULE_DEPENDENCIES.md).
- **Функции** — [каталог и оценки](MODULE_CATALOG.md), [технологии](TECHNOLOGY_RESEARCH.md), [BitTorrent](TORRENT_ENGINE_RESEARCH.md), [файловый слой](FILE_SHARING_ARCHITECTURE.md), [Chat](CHAT_ARCHITECTURE.md), [концепция интерфейса](UI_UX_CONCEPT.md).
- **Безопасность и выпуск** — [модель угроз](SECURITY_THREAT_MODEL.md), [ресурсы](RESOURCE_REQUIREMENTS.md), [лицензии и каналы](LICENSING_AND_DISTRIBUTION.md), [стратегия QA](TESTING_STRATEGY.md), [реестр рисков](RISK_REGISTER.md).
- **Порядок работ** — [MVP](MVP_DEFINITION.md), [дорожная карта](DEVELOPMENT_ROADMAP.md), [открытые вопросы](OPEN_QUESTIONS.md).
- **ADR к согласованию** — [Classic/Extended](adr/0001-modes.md), [изоляция](adr/0002-isolation.md), [SSH и альтернативы](adr/0003-transports.md), [прежний файловый план](adr/0004-files.md), [Backend First и Share первым](adr/0005-backend-first-share.md).

## Границы доказательности

Аудит основан на исходниках фиксированного коммита, официальных документах и указанных релизных/QA результатах. Архитектурные решения, численные бюджеты, сроки и будущие функции — предложения. Новых сравнительных замеров сторонних движков, тестов утечки в 0.3.50 на физических устройствах и предварительных одобрений магазинов не проводилось. Перед запуском реализации подтвердить приоритеты, доступность стендов и порядок закрытия рисков.
