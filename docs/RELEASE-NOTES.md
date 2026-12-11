## Secret Tunnel 0.3.49

- **Windows.** В настройках можно проверить поддержку DoT и выбранного DNS выходным агентом до включения перехвата. После сна или смены маршрута к первому SSH-узлу приложение показывает результат свежих проверок передачи. На Windows 10 DoT прошёл напрямую через FR и через встроенную цепочку RU → FR. После одного цикла сна S3 DNS и HTTPS ответили через 2,60–3,07 с. Реальная смена сети ещё не проверена. [Результаты Windows QA](https://github.com/openm1ke/Secret-Tunnel/blob/v0.3.49/docs/WINDOWS-DNS-RECOVERY-QA-2026-12-10.md)
- **macOS.** Опция «Сохранять защиту приложений после выхода» оставляет выбранные TCP/UDP-соединения под правилами ProxyBridge при обрыве SSH и выходе из клиента. Кнопка «Остановить защиту приложений» возвращает прямой доступ. Системный DNS macOS остаётся за пределами этой защиты. [Настройка macOS](https://github.com/openm1ke/Secret-Tunnel/blob/v0.3.49/docs/MACOS.md)
- **Android 10 и новее.** Добавлена поддержка системного постоянного VPN. Если подтверждение запуска включено, VPN сохраняет блокировку защищённых приложений до PIN или отпечатка. Системная опция блокировки также лишает сети приложения вне списка туннеля. На эмуляторе Android 14 проверены запуск после перезагрузки и ожидание PIN. В одном прогоне после принудительного завершения процесса Android не перезапустил процесс в течение 35 секунд наблюдения. [Режимы Android VPN](https://github.com/openm1ke/Secret-Tunnel/blob/v0.3.49/docs/ANDROID-UI.md)
- **Агент Linux.** Запрещено получение новых привилегий. Владелец сервера может задать лимиты потоков и очереди, потребовать запуск от непривилегированного пользователя и закрыть доступ к частным адресам с явными исключениями. Без файла политики прежний доступ сохраняется. [Параметры агента](https://github.com/openm1ke/Secret-Tunnel/blob/v0.3.49/docs/SERVER-UDP-SETUP.md)

Обновление клиента само по себе не устанавливает агент на VPS. Для DoT и выбранного DNS обновите агент на выходном SSH-сервере, если проверка совместимости предлагает это сделать.

## English

- **Windows.** Check exit-agent support for DoT and selected SOCKS DNS before enabling interception. Fresh data-path checks show recovery after sleep or a change to the first SSH hop's route. Physical network switching remains unverified.
- **macOS.** An opt-in ProxyBridge mode retains selected application rules when SSH disconnects or the app quits. Stop protection explicitly to restore direct traffic. The macOS system resolver is outside this protection.
- **Android 10+.** Android-managed Always-on VPN supports startup after reboot. Protected routes stay in place while the app waits for device authentication. Android's system lockdown also blocks apps outside the VPN list. A forced process termination did not restart within the 35-second observation window in one emulator run.
- **Linux agent.** The process cannot acquire new privileges. Server owners can opt into non-root enforcement, per-process limits, public-only TCP/UDP egress and specific private CIDR exceptions.

Artifacts include Windows x64, universal macOS, Android, Android TV and the Linux x86_64 agent. Update manifests are independently signed.
