Secret Tunnel 0.3.42 добавляет резервные маршруты и подробную диагностику соединений.

- Desktop и Android/TV: выберите «Настройки → Подключение → Резервный маршрут». После двух повторяемых сетевых ошибок приложение пробует резервный сервер или цепочку, проверяя TCP и UDP/DNS. Между переключениями проходит минимум 30 секунд; обычные задержки повторных попыток сохраняются. Резерв по умолчанию выключен, изменения действуют со следующего подключения. Desktop использует встроенный SSH.
- Исправный резерв остаётся активным до ручного переподключения. Основной профиль в настройках не меняется. Ошибки ключа, аутентификации и доверия к серверу не обходятся переключением. Уже открытые соединения не переносятся между независимыми SSH-сеансами.
- Во время восстановления сохраняются правила перехвата desktop и защитный VPN для отмеченных Android-приложений. На Android отдельно включите «Блокировать при обрыве туннеля»; защита действует, пока ОС удерживает VPN. Это не гарантия системной блокировки при полном падении перехватчика или VPN.
- Диагностика отдельно показывает SSH heartbeat, передачу данных, очереди, свежесть метрик агента и второй SSH для приоритетного UDP. Журнал соединений включается по желанию, ограничен по объёму и различает источники процесса/UID, правила, DNS и фактического маршрута, не выдавая предположение за точное соответствие.
- Агент больше не отправляет периодические подробные метрики в системный журнал по умолчанию. Stats внутри SSH сохранены; серверный syslog можно явно включить флагом `--syslog-diagnostics`.

Для цепочки RU → FR резервом может служить отдельный профиль FR напрямую, без RU в «Подключаться через». Резерв с тем же неисправным шлюзом независимого пути не даёт.

На Android 14 emulator проверены TCP/UDP, отказ шлюза, переход на прямой резерв за 13,4 секунды, блокировка защищённого приложения при отказе обоих путей и автоматическое восстановление. Это контрольный стендовый прогон; Windows 10 с реальным WinDivert и длительная работа физического телефона требуют отдельной проверки. Проверочные назначения пока используют Cloudflare; недоступность только этого оператора может вызвать ложный отказ маршрута.

**Обновите приложение и агент на конечном SSH-сервере до 0.3.42: они используют общую версию.** Сборка релиза сама рабочие серверы не обновляет.

В релиз входят macOS universal (Apple Silicon и Intel), Windows x64 (установщик и portable), Android, Android TV, агент Linux x86_64 и независимо подписанные `SHA256SUMS.txt` / `SHA256SUMS.txt.sig`. Экспериментальный iOS-клиент в публичный релиз не входит.

---

Secret Tunnel 0.3.42 adds optional backup routes and detailed connection diagnostics.

Select a backup server or chain under Settings → Connection on desktop or Android/TV. After two retryable route failures, the app tries the other route and checks TCP and UDP/DNS through it. Route changes are at least 30 seconds apart, with the existing retry backoff. Backup routing is off by default, applies on the next connection and requires embedded SSH on desktop. A healthy backup remains active until manual reconnect; the configured primary is unchanged. Authentication and host-key errors stop recovery. Existing connections are not migrated.

Desktop interception rules and the Android VPN block for protected applications remain during recovery. Enable “Block when tunnel disconnects” for the relevant Android apps; protection depends on the OS retaining the VPN. This does not promise a system-wide kill switch after the interceptor or VPN terminates.

Diagnostics separate SSH acknowledgements, payload progress, queue budgets, fresh agent statistics and the priority UDP SSH. An optional bounded connection journal records independent process/UID, rule, DNS and actual-route observations without inventing exact relationships. The agent no longer sends periodic snapshots to syslog by default; in-band SSH Stats remain available and server logging can be enabled explicitly with `--syslog-diagnostics`.

Android 14 emulator testing covered real VPN TCP/UDP, chain-to-direct recovery in 13.4 seconds, protected traffic during a dual-route outage and automatic restoration. These are controlled measurements, not guaranteed recovery times. Physical Windows 10 interception and prolonged phone use still need validation. Route probes currently depend on Cloudflare; an outage affecting only that operator can cause a false route failure.

**Update both the app and the final SSH server's agent to 0.3.42.** Downloads include macOS universal, Windows x64 installer/portable, Android, Android TV, Linux x86_64 agent and independently signed checksums. The experimental iOS client remains source-only. Release builds do not update existing SSH servers automatically.
