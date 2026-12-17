## Secret Tunnel 0.4.6

События Drive и согласованное состояние мобильных очередей:

- Android и iOS получают полный снимок очереди из Rust: прогресс, ожидание сети, повтор, паузу и завершение. Периодический опрос прогресса интерфейсом убран.
- Частые обновления объединяются до 10 доставок в секунду. В простое подписка спит; уже ожидающее уведомление не будит worker на каждом сетевом блоке.
- Экран и файловая служба Android используют одну упорядоченную подписку. Изменения сети поступают через системные callbacks; временные входные файлы удаляются при завершении worker.
- Запоздавший worker не меняет состояние новой или приостановленной очереди, даже если после очистки номер поколения снова равен 1.
- Ключи, файлы и существующие журналы очередей сохраняют совместимость. Дополнительные настройки для включения событий не нужны.

Проверены настоящие JNI/C-подписки, передача и скачивание при обрыве SSH, ручная пауза, системная приостановка и восстановление с проверкой целостности на Android Emulator и iOS Simulator. Прошли 118 тестов Rust на каждом криптобэкенде, 59 JVM-тестов на каждом Android flavor и 77 desktop Files-тестов. Отдельный сетевой iOS-прогон: 10 PASS / 4 условных пропуска; Android: 8 PASS / 4 условных пропуска.

**Ограничения:** фоновые ограничения и энергопотребление на физических устройствах требуют отдельной проверки. Измеренное увеличение пропускной способности SSH не заявляется. Публичная IPA не выпускается.

Обновите приложение и серверный агент до **0.4.6**. Выпуск включает Windows x64 setup/portable, macOS universal DMG/ZIP, Android, Android TV и Linux-агент.

## English

Rust Drive queue events for Android and iOS replace periodic progress polling with complete snapshots. Native and UI delivery use bounded latest-value slots; frequent progress is coalesced and pending updates do not wake workers for every network chunk. Android Activity and foreground service share an ordered subscription, use connectivity callbacks, and clean inputs at worker completion.

Generation and in-memory epoch fences protect paused or recreated queues from stale workers. Existing encrypted files, keys, journal v1 and SSH host verification remain compatible. Native JNI/C subscriptions, SSH interruption, pause, suspension, recovery and file integrity passed on Android Emulator and iOS Simulator. Physical-device background scheduling and power usage remain separate QA; no measured SSH throughput improvement is claimed.

Update applications and the server agent to **0.4.6**. No public iOS IPA.
