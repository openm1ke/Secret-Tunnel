## Secret Tunnel 0.3.57

Добавлен готовый профиль **«AdGuard DNS · блокировка рекламы · DoT»** на Windows/macOS, Android/Android TV и в исходниках iOS.

В **«Настройки» → «DNS через туннель»** выберите этот профиль. Он задаёт DNS `94.140.14.14`, TLS-имя `dns.adguard-dns.com`, порт `853` и выбранный DNS для доменных адресов SOCKS. На компьютере и iOS сохраните настройки; Android сохраняет выбор сразу. Затем переподключите туннель. Существующие настройки автоматически не меняются.

Обновите серверный агент до **0.3.57** вместе с приложением. Исправлена обработка блокировочных DNS-ответов `0.0.0.0` и `::`: агент отклоняет такое назначение вместо подключения к службе на самом VPS. Проверка TLS-сертификата сохраняется, обычный DNS при ошибке DoT не включается.

Фильтрация блокирует рекламные и отслеживающие домены, но не удаляет всю видеорекламу Twitch и YouTube. Приложения с собственным DoH/DoT сохраняют свою DNS-политику. Отдельные фильтры и перехват HTTPS не добавлены.

В разработке прошли **6/6 прогонов через RU, FR и RU → FR**, 54 серверных теста, 55 Android-тестов и два iOS DNS-теста. Проверены интерфейсы macOS, Android 14 и iPad Simulator. Физические Windows 10, Realme VPN/TUN и iOS Packet Tunnel в этот прогон не входили. iOS остаётся в исходниках, публичный IPA не выпускается.

[Настройка DNS](https://openm1ke.github.io/Secret-Tunnel/knowledge.html#dns-tls) · [Отчёт QA](https://github.com/openm1ke/Secret-Tunnel/blob/v0.3.57/docs/ADGUARD-DNS-QA-2026-12-14.md)

## English

Add **AdGuard DNS · ad blocking · DoT** under Settings → DNS through the tunnel on desktop, Android/TV and iOS. The preset enables verified DoT and selected DNS for SOCKS domain names. Save and reconnect; Android saves the selection immediately. Existing settings remain unchanged until selected.

Update the app and server agent to **0.3.57**. The agent now rejects unspecified DNS sinkhole addresses instead of connecting to a service on the VPS itself. TLS certificate verification remains enabled and failed DoT never falls back to plain DNS.

DNS filtering blocks advertising/tracking domains, not all Twitch/YouTube video ads. Applications using their own DoH/DoT retain their own policy. No public iOS IPA is included.
