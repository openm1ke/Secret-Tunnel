Secret Tunnel 0.3.39 исправляет переустановку Windows-версии при загруженном драйвере WinDivert.

- Установщик сравнивает содержимое `WinDivert64.sys` с драйвером из комплекта. Полностью совпадающий файл сохраняется без перезаписи, даже если Windows продолжает держать его загруженным после закрытия приложения.
- Отсутствующий или отличающийся драйвер устанавливается и проверяется до замены файлов приложения. Если Windows блокирует замену, установщик объясняет причину и предлагает повторить попытку или отменить установку. Молчаливого пропуска драйвера нет.
- При обновлении драйвер сохраняется для повторного использования. Его удаление не ставится в очередь на перезагрузку, чтобы не повредить следующую установку.
- Настройки серверов, ключи и параметры подключения сохраняются. Добавлены автоматические проверки блокировок, повреждённых файлов, путей с кириллицей и циклов удаления/переустановки.

Сценарии проверены в Windows 11 ARM64 с тестовым заблокированным файлом и закреплённой версией NSIS 3.11. Полная переустановка с настоящим драйвером на Windows 10 ещё требует проверки на устройстве.

Если старый установщик показывает `Error opening file for writing: ...WinDivert64.sys`, прервите установку, перезагрузите Windows и запустите новый установщик до запуска Secret Tunnel и других программ перехвата трафика.

**Обновите приложение и агент на конечном SSH-сервере до 0.3.39: они используют общую версию.**

В релиз входят macOS universal (Apple Silicon и Intel), Windows x64 (установщик и portable), Android, Android TV и агент Linux x86_64. Экспериментальный iOS-клиент в публичный релиз не входит.

---

Secret Tunnel 0.3.39 fixes Windows reinstallation when the WinDivert driver file remains loaded.

The installer compares the complete driver contents and retains an identical signed driver without rewriting it. A missing or different driver is installed and verified before application files are replaced. A denied write offers retry/cancel or returns an error in silent mode; the driver is never silently skipped.

Update uninstalls preserve the reusable driver. Its deletion is not queued for reboot, protecting subsequent reinstallations. Server settings, keys and connection options are preserved.

File-lock, corruption, Unicode-path and uninstall/reinstall scenarios were validated with pinned NSIS 3.11 in a Windows 11 ARM64 VM. Full installation with the real driver on Windows 10 still requires device verification.

**Update both the app and the final SSH server's agent to 0.3.39.** Public downloads include macOS universal, Windows x64 installer/portable, Android, Android TV and the Linux x86_64 agent. The experimental iOS client is available in source only.
