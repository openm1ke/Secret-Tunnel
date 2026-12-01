Secret Tunnel 0.3.41 улучшает восстановление после сна Android и добавляет проверку цифровой подписи обновлений.

- После длительного сна или паузы Android клиент заново подключает SSH и обработчик TCP/UDP, даже если Wi-Fi не изменился. Во время Doze нет повторяющихся попыток подключения. Защищённые приложения остаются заблокированными до восстановления.
- На главном экране и в копируемом журнале сохраняется последнее событие подключения: причина, время, число попыток и результат. Общий SSH-код сохраняет исходную ошибку, а настольное приложение увеличивает паузу при повторяющихся коротких сбоях.
- Перед обновлением приложения или установкой агента проверяются независимая подпись, версия и SHA-256 файла. Подписанные `SHA256SUMS.txt` и `SHA256SUMS.txt.sig` входят в релиз. Интерфейс desktop использует ограничительную Content Security Policy.
- Обновлены и проверены общие SSH-зависимости и инструменты сборки. Исправлена гонка освобождения SSH-канала после проверки серверного агента при `MaxSessions=1`.

Проверены Rust-тесты, Android/TV unit tests и lint, компиляция общего ядра для iOS и сборка интерфейса. На Android 14 emulator после имитации сна и зависания старого канала новая сборка восстановилась за 7,18 секунды; затем прошли 63 TCP-передачи и 72 UDP-пакета без ошибок. Также проверены блокировка при недоступном сервере и автоматическое восстановление после его возврата. Это контрольный стендовый замер; ночной сценарий на Realme ещё требует проверки.

**Обновите приложение и агент на конечном SSH-сервере до 0.3.41: они используют общую версию.**

В релиз входят macOS universal (Apple Silicon и Intel), Windows x64 (установщик и portable), Android, Android TV и агент Linux x86_64. Экспериментальный iOS-клиент в публичный релиз не входит.

---

Secret Tunnel 0.3.41 improves Android wake-up recovery and introduces signed update verification.

After prolonged Android sleep, the client reconnects SSH and packet forwarding even on the same Wi-Fi network. Protected applications remain blocked during recovery. The connection screen and copyable log retain the latest recovery reason, attempt count, duration and outcome. Shared SSH status preserves the original failure, and desktop retry backoff resets only after stable operation.

Application updates and agent installation now require independently signed checksums, the expected version and matching payload hashes. This release includes `SHA256SUMS.txt` and `SHA256SUMS.txt.sig`. The desktop interface also uses a restrictive Content Security Policy. Shared dependencies and build toolchains have been stabilized, including a bounded fix for OpenSSH session-slot release after agent discovery.

Android 14 emulator testing recovered from forced Doze and an intentionally stalled old channel in 7.18 seconds, followed by 63 successful TCP transfers and 72 UDP exchanges. Server outage/return retained protection and recovered automatically. This is a controlled measurement; overnight Realme behavior still needs physical-device validation.

**Update both the app and the final SSH server's agent to 0.3.41.** Downloads include macOS universal, Windows x64 installer/portable, Android, Android TV and the Linux x86_64 agent. The experimental iOS client remains source-only.
