## Secret Tunnel 0.4.8

Монитор сервера, обновление агента и диагностика используют общее Rust-ядро.

- Android, iOS и десктоп получают проверенный снимок ресурсов и служб сервера. Запрос монитора можно отменить при смене экрана или сервера.
- Общая логика проверяет подписанный архив агента и подтверждает установленную версию. Проверка ключей всех SSH-узлов сохраняется.
- Диагностика различает результаты TCP/UDP/DNS-проб и подтверждение системного перехвата. Готовый SSH сам по себе не подтверждает блокировку утечек.
- Подготовлены Android AAR и Apple XCFramework с отдельными примерами клиентов для дальнейшей разработки нативного интерфейса.

Локально прошли 157 модульных тестов на каждом Rust-бэкенде, 77 desktop-тестов, по 48 Android/TV-тестов, проверки Android Emulator и Swift/C, независимый клиент iOS Simulator и установка подписанного агента на временной Ubuntu. Физические устройства, сон и смена сети требуют отдельной проверки. Задержка открытия SSH-канала через промежуточный узел остаётся нерешённой.

Обновите приложение и агент до **0.4.8**. В выпуск входят Windows x64 setup/portable, macOS universal DMG/ZIP, Android, Android TV и Linux x86_64 агент. Публичная IPA не выпускается.

## English

Server monitoring, agent installation confirmation and session diagnostics now share typed Rust contracts across clients. Monitoring is cancellable and bounded. Signed archives and SSH host verification remain mandatory. Proxy probe success does not establish OS interception or fail-closed protection.

Android AAR and Apple XCFramework packaging supports independent native consumers. Local Rust, desktop, Android/TV, Swift/C, simulator and disposable SSH checks passed. Physical-device sleep/network acceptance and intermittent SSH channel latency remain open.

Update applications and the server agent to **0.4.8**. No public iOS IPA.
