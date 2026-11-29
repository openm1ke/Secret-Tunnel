Secret Tunnel 0.3.40 исправляет сброс выбранного сервера после сохранения в настольном приложении.

- После «Сохранить» открытым и выделенным остаётся тот сервер, который вы редактировали. Фоновое обновление списка сохраняет этот выбор. Аналогично исправлено редактирование локальных прокси.
- Сохранение настроек профиля сохраняет текущий выбор сервера и прокси для подключения. Для изменения подключения используйте явный выбор соответствующего профиля.
- Если сохранение отвечает с задержкой, профиль, который вы успели открыть, и новые правки остаются в форме. Устаревший ответ фонового обновления также не откатывает успешно сохранённые настройки.
- При ошибке сохранения введённые данные остаются в форме. После удаления открывается существующий профиль с учётом вашего текущего выбора.

Исправление относится к общему интерфейсу Windows и macOS. Проверены 11 сценариев в браузере с имитацией нативных команд, сборка интерфейса и локализация. Настоящие SSH-серверы при этих проверках не использовались.

**Обновите приложение и агент на конечном SSH-сервере до 0.3.40: они используют общую версию.**

В релиз входят macOS universal (Apple Silicon и Intel), Windows x64 (установщик и portable), Android, Android TV и агент Linux x86_64. Экспериментальный iOS-клиент в публичный релиз не входит.

---

Secret Tunnel 0.3.40 fixes the desktop profile editor losing the selected server after saving.

The SSH server or local proxy being edited stays open and highlighted after saves and background refreshes. Editing a profile preserves the server and proxy selected for the tunnel connection.

Delayed saves preserve a different profile selected in the meantime and any later edits. Older configuration responses cannot undo a successful save. Failed saves retain unsaved input, and deletion selects an existing profile while respecting newer user actions.

The fix applies to the shared Windows and macOS interface. Validation covers 11 browser scenarios with mocked native commands, the production UI build and localization checks; no real SSH servers were contacted during these UI checks.

**Update both the app and the final SSH server's agent to 0.3.40.** Public downloads include macOS universal, Windows x64 installer/portable, Android, Android TV and the Linux x86_64 agent. The experimental iOS client is available in source only.
