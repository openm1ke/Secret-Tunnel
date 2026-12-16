## Secret Tunnel 0.4.3

В мобильном Drive появилась очередь скачивания на устройство:

- «Скачать файлы» добавляет несколько файлов; «Сохранить» у одного файла использует ту же очередь.
- «Приостановить» сохраняет паузу после перезапуска. После обрыва есть автоматические повторы и продолжение с сохранённого места.
- Неполные файлы хранятся зашифрованными. Готовая копия появляется после проверки SHA-256 и успешной расшифровки.
- В разделе «Скачивания на устройство» кнопка «Сохранить копию» открывает системный диалог. Отмена диалога не удаляет готовый файл.
- «Очистить скачивания» удаляет локальные копии и незавершённые данные, сохраняя оригиналы на сервере.

На Android передачу обслуживает фоновая служба с уведомлением. На iOS длительность фона определяет система; после принудительного закрытия продолжение требует запуска приложения. Отправка и скачивание выполняются по очереди. Нужен запас памяти под зашифрованные данные и готовые копии; для чтения списка Drive требуется SSH к серверу.

Проверено через настоящий SSH к отдельной локальной Ubuntu: обрыв во время скачивания, завершение процесса, пауза и ручное продолжение, очередь из двух файлов. Android Emulator и iOS Simulator подтвердили совпадение данных по SHA-256. Физические устройства, Doze и длительная фоновая работа остаются отдельной приёмкой. Общий Rust backend: 99 тестов; Android mobile/TV: по 57 unit-тестов; iOS без приватных fixtures: 15 PASS / 16 SKIP. Подробнее: docs/development/MOBILE-DRIVE-DOWNLOADS.md.

Обновите приложение и серверный агент до **0.4.3**. Выпуск включает Windows x64 setup/portable, macOS universal DMG/ZIP, Android/TV и Linux-агент. Публичная IPA не выпускается.

## English

Mobile Drive now supports persistent sequential download queues, multi-file selection, pause/resume and recovery after connection loss or app restart. Encrypted partial files resume by offset; completed copies are published only after integrity and decryption checks. Cancelling the system export dialog keeps the local copy. Clearing downloads leaves server originals intact.

Android uses a foreground service; iOS background execution remains subject to system scheduling and time limits. Force-stopped apps must be opened again. Update both apps and agent to **0.4.3**. Emulator SSH interruption/restart/pause and multi-file checks passed; physical-device power management remains separate QA. No public iOS IPA.
