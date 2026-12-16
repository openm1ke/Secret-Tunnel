## Secret Tunnel 0.4.4

Надёжность мобильного Drive и общее Rust-ядро:

- Android и iOS используют единый контроллер очередей отправки и скачивания: повторы после обрыва, ожидание сети, сохранение паузы и восстановление после повторного запуска приложения.
- Пауза пользователя выключает автоматическое продолжение. Остановка фоновой работы системой сохраняет намерение продолжать, когда приложение снова получит время на выполнение.
- Запоздавшая операция не отменяет паузу и не удаляет новую очередь. Другая подборка файлов при незавершённой очереди отклоняется явно.
- При отсутствии сети большой журнал очереди не перечитывается на каждом тике. Неполные файлы остаются зашифрованными; готовые копии проходят проверку целостности.
- Исправлены выбор сервера Drive при асинхронном запуске на iOS и повторная сборка ресурсов встроенного терминала.

SSH, SOCKS, DNS и Drive теперь находятся в самостоятельной Rust-библиотеке, общей для desktop и мобильных клиентов. Существующие ключи, файлы и подтверждённые SSH-хосты сохраняются; криптобэкенды платформ и сетевой протокол не менялись.

Проверены реальные SSH-обрывы, перезапуск процесса, пауза, системная остановка и целостность файлов на Android Emulator и iOS Simulator. Итоговый CI подтвердил Windows, macOS, Android/TV, Linux-агент и интерфейс. SSH A/B: 79,45 → 81,75 Мбит/с при перекрывающихся диапазонах, 2500/2500 UDP-ответов; это не доказательство ускорения.

**Ограничения:** iOS сама определяет время фонового выполнения. После принудительного закрытия приложение нужно открыть снова. Физический Doze, смена Wi-Fi/оператора и длительное фоновое выполнение требуют отдельной проверки на устройстве. Публичная IPA не выпускается.

Обновите приложение и серверный агент до **0.4.4**. В выпуск входят Windows x64 setup/portable, macOS universal DMG/ZIP, Android, Android TV и Linux-агент.

## English

Shared Rust core and mobile Drive recovery: one durable controller now handles retry, network waiting, pause and restart recovery on Android/iOS. Generation fences prevent stale workers from undoing pause or erasing newer intent. Offline waiting avoids repeatedly reading large journals. Existing file keys, encrypted partial files, host trust and transport protocol are preserved.

Also fixes asynchronous iOS Drive route selection and recursive terminal asset copying during repeated Android builds. SSH fault/restart/integrity checks passed on Android Emulator and iOS Simulator; Windows/macOS native GUI and platform CI passed. Physical-device power management and iOS background scheduling remain separate QA. No proven transport speed gain is claimed.

Update both applications and the server agent to **0.4.4**. No public iOS IPA.
