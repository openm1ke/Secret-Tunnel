Secret Tunnel 0.3.43 добавляет выбор DNS через туннель и общий серверный резолвер для доменных соединений TCP/UDP.

- Desktop и Android/TV: в настройках выберите «DNS через туннель» — Cloudflare, Quad9, Google либо свой числовой IPv4. Захваченные DNS-запросы TCP/UDP на порт 53 отправляются к нему с выхода SSH. Адрес должен быть доступен с выходного сервера; 127.0.0.1 означает DNS именно на выходе.
- Отдельная настройка «DNS для доменных адресов SOCKS»: прежний «Системный DNS выхода» либо «Выбранный DNS». Системный режим сохраняет hosts и внутренние имена сети выхода. Выбранный режим использует указанный DNS без скрытого перехода на системный при ошибке.
- Агент объединяет одинаковые одновременные запросы и использует ограниченный TTL-кэш для доменных соединений TCP/UDP. Это уменьшает повторные DNS-ожидания и число запросов; скорость уже открытого потока не увеличивается. Сырые DNS-пакеты приложений этим кэшем не обслуживаются.
- Активный DNS и режим видны в диагностике. Одна политика сохраняется на основном, втором UDP SSH и резервном маршруте. Изменения настроек применяются со следующего ручного подключения; текущий сеанс и его автоматическое восстановление сохраняют прежнюю политику.
- Устранена неоднозначность возврата UDP DNS-ответов при разных исходных резолверах. Ожидающие запросы, кэш и параллельные lookup ограничены; DNS ID и содержимое пакета не переписываются.

На физическом Realme с Android 14 проверены отказ DNS и восстановление без перезапуска, защита выбранного приложения при выключении Wi-Fi, возврат сети примерно за 12 секунд, резервный маршрут и второй SSH. Смешанный минутный прогон: 259 TCP-передач и 296 UDP-ответов без ошибок. Это результаты конкретного стенда, не гарантированное время восстановления или замер пропускной способности.

Android Private DNS и DoH/DoT приложений сохраняют свои настройки. Windows DNS Client/broker может обслуживать запросы вне перехвата выбранного приложения; сам выбор DNS эту границу не устраняет. Особенности ColorOS и прямого DNS-контроля описаны в [отчёте Realme](https://github.com/openm1ke/Secret-Tunnel/blob/v0.3.43/docs/DNS-REALME-2026-12-02.md).

**Обновите приложение и агент на конечном SSH-сервере до 0.3.43.** Сборка релиза сама рабочие серверы не обновляет. Режим «Выбранный DNS» требует нового агента.

В релиз входят macOS universal (Apple Silicon и Intel), Windows x64 (установщик и portable), Android, Android TV, агент Linux x86_64 и независимо подписанные `SHA256SUMS.txt` / `SHA256SUMS.txt.sig`. Экспериментальный iOS-клиент в публичный релиз не входит.

---

Secret Tunnel 0.3.43 adds configurable tunnel DNS and a shared exit-side resolver for TCP/UDP domain connections.

Choose Cloudflare, Quad9, Google or a custom numeric IPv4 address under Settings → DNS through the tunnel on desktop and Android/TV. Captured TCP/UDP port 53 requests reach that DNS from the SSH exit. Loopback and private addresses refer to the exit's network.

For SOCKS domain names, retain the exit system resolver (the compatible default) or explicitly choose the selected DNS. Selected mode requires the updated agent and never falls back to system DNS on failure. The agent coalesces concurrent name lookups and shares a bounded TTL cache across TCP/UDP domain flows in each SSH session. This reduces repeated lookup delays and requests; it does not increase established-stream bandwidth or cache every raw DNS packet.

Diagnostics show the active resolver and domain mode. The main SSH, priority UDP SSH and backup route retain one session policy through automatic recovery. Saved changes apply on the next manual connection. Raw UDP DNS replies retain the correct original destination, with bounded pending memory and ambiguous collisions rejected without rewriting DNS IDs or payloads.

Physical Android 14 testing covered DNS outage/recovery, protected Wi-Fi reconnect, backup routing and the second UDP SSH. A one-minute mixed workload completed 259 TCP transfers and 296 UDP replies without errors. These are controlled results, not guaranteed performance. Android Private DNS and application DoH/DoT remain independent; Windows system DNS broker capture still needs physical validation. See the linked Realme report for ColorOS and direct-DNS control limitations.

**Update both the app and the final SSH server's agent to 0.3.43.** Release builds do not update existing SSH servers automatically. Downloads include macOS universal, Windows x64 installer/portable, Android, Android TV, Linux x86_64 agent and independently signed checksums. Experimental iOS remains outside public releases.
