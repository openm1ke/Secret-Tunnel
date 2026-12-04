Secret Tunnel 0.3.46

Новый выпуск объединяет доработки ключей, DNS и диагностики, а также исправления установщика Windows.

- **DNS over TLS:** в настройках выберите «DNS от VPS до резолвера → DNS over TLS (DoT)». Агент проверяет сертификат и TLS-имя резолвера, переиспользует соединение и не переходит на обычный DNS при ошибке. По умолчанию остаётся прежний режим; изменения применяются после переподключения.
- **Зашифрованные SSH-ключи:** ввод парольной фразы в настройках сервера и мастере подключения. macOS/Windows могут сохранить фразу в Keychain/Credential Manager по явному выбору пользователя. Android позволяет включить подтверждение нового ручного запуска туннеля системным PIN/паролем или биометрией. Восстановление уже работающего VPN не требует повторного подтверждения.
- **Приватность:** отдельный экран desktop и Android/TV показывает наблюдаемые параметры SSH, доверие ключам серверов, DNS текущего сеанса и результаты проб. Он помогает диагностике, но не заменяет внешний тест утечек.
- **QR, ссылка и файл:** перенос сохраняет исходный зашифрованный SSH-ключ. Код переноса защищает пакет; парольная фраза самого ключа остаётся отдельной и не включается в него.
- **Windows:** проверка драйвера при установке выполняется блоками с ограничением времени и понятным ходом операции. Одинаковый занятый драйвер сохраняется. Остались проверки защиты при обновлении/удалении и запрет прямых DNS-пакетов при активной защите.

**Обновляйте приложение и агент конечного SSH-сервера вместе до 0.3.46.** Старый агент не поддерживает DoT; приложение покажет необходимость обновления. Публикация этого релиза сама не меняет агенты на ваших серверах. После установки приложения обновите агент через «О программе» / мастер, затем включайте DoT. При ошибке DoT запрос не отправляется открытым DNS.

Новые опции Windows «Системный DNS Windows через SSH» и защиты выбранных приложений остаются **экспериментальными и выключенными по умолчанию**. При восстановлении недоступного перехватчика строгая служба удерживает TCP/UDP всего компьютера. Закрытие GUI не снимает защиту; используйте явную остановку перед обновлением. Полный UDP через VPS/второй SSH на Windows, физические смена сети/сон, глобальный IPv6 и настоящий установщик/UAC ещё требуют приёмки. DoH/DoT самих приложений и mDNS/LLMNR не покрываются одной галочкой системного DNS.

Проверены: 132 desktop Rust-теста, 80 тестов общего ядра, 62 mux, по 29 тестов агента на macOS и Ubuntu, по 54 Android/TV unit-теста и lint, 29 браузерных сценариев и 6 наборов состояния. Реальные Keychain и новый процесс прошли отдельно. На Realme проверены зашифрованный ключ, SSH/DoT, отказ неверного TLS-имени и восстановление через лабораторные агенты macOS/Ubuntu; это не подтверждает перехват выбранного приложения в реальной сети.

Сборки: Windows x64 установщик/portable, macOS universal, Android, Android TV, статический Linux x86_64 агент, SHA256SUMS.txt и независимая подпись SHA256SUMS.txt.sig. iOS остаётся экспериментальным: код ключей/DoT и тесты симулятора включены в исходники, публичного IPA нет. Отдельные SSH-ключи для разрешения/отзыва устройств и биометрия iOS остаются следующими этапами.

---

Secret Tunnel 0.3.46 combines SSH key protection, strict exit DNS over TLS, privacy diagnostics and Windows installer improvements.

- Optional DoT verifies the resolver's certificate and TLS name, reuses bounded connections, preserves negative DNS responses and never falls back to plaintext on TLS failure. Enable it under “DNS from VPS to resolver”; reconnect to apply.
- Encrypted OpenSSH keys work in desktop/Android setup and the experimental iOS client. Desktop passphrases can be saved explicitly in Keychain / Credential Manager. Android can require system device authentication for each new manual start while an active session recovers automatically.
- The desktop and Android/TV privacy screen displays observed SSH algorithms, server trust, session DNS and probe results. It does not certify application interception or absence of leaks.
- QR/link/file transfer preserves encrypted key bytes. The transfer code and the SSH key's own passphrase remain separate.
- Windows installation compares drivers in bounded blocks, retains identical locked files and reports progress/timeouts while preserving guard-aware update and uninstall checks.

**Update both the app and final SSH server agent to 0.3.46 before enabling DoT.** Publishing does not modify existing servers. Experimental Windows system DNS and persistent application protection remain disabled by default; physical network/sleep, real VPS UDP/second SSH and release installer/UAC acceptance remain open. During strict interceptor recovery, computer-wide TCP/UDP is held; explicitly Stop protection before updating.

Downloads include Windows x64 installer/portable, universal macOS, Android/TV, static Linux x86_64 agent and independently signed checksums. iOS source changes and simulator tests are included, but no public IPA is published. Independent device-key enrollment/revocation and iOS biometric unlock are still planned.
