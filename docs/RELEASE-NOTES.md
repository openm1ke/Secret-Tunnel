## Secret Tunnel 0.3.52

На Windows x64 и macOS раздел **«Файлы»** открывается сразу в Drive.

- **Хранилище.** При установке или обновлении агента на Linux x86_64 клиент подготавливает Drive и при наличии пользовательского systemd запускает Download. Для уже установленного агента используйте «Настроить файлы». Автоматический лимит оставляет запас для системы и журналов. Существующие квоты сохраняются.
- **Скорость файлов.** Приоритет туннеля включён по умолчанию. Во время активного трафика клиент ограничивает передачи файлов до 512 КиБ/с. Когда задержка встроенного SSH заметно растёт, предел временно снижается до 128 КиБ/с. Ручной лимит можно изменить прямо во время передачи.
- **Share.** На собственном сервере с публичным IPv4 можно отдельно включить HTTPS без домена и делиться зашифрованными копиями файлов до 16 МиБ. Ссылка действует от 15 минут до 7 дней. Её можно отозвать. Полная ссылка содержит ключ и даёт доступ к копии любому получателю.

Обновите агент на конечном сервере. Перед установкой публичной службы изучите [требования к портам и сертификату](https://github.com/openm1ke/Secret-Tunnel/blob/v0.3.52/docs/FILES-SETUP.md). Выпуск сертификата публикует IP сервера в открытых журналах. Share пока экспериментальный. Получение публичного сертификата и скачивание из внешней сети требуют дополнительной проверки. На Android интерфейс файлов пока недоступен.

## English

**Files** now opens in Drive on Windows x64 and macOS.

- Installing or updating the Linux x86_64 agent prepares Drive and starts Download when user systemd is available. Existing quotas are preserved. Automatic capacity keeps disk space available for the OS and logs.
- Tunnel priority is on by default. File transfers share a 512 KiB/s limit while the tunnel carries data. A sharp rise in built-in SSH latency temporarily lowers the limit to 128 KiB/s. You can adjust the manual limit during a transfer.
- Enable Share separately on a VPS with a public IPv4 address to share encrypted snapshots up to 16 MiB over HTTPS without a domain. Links expire in 15 minutes to 7 days and can be revoked. Anyone with the full link has the key to the shared copy.

Update the agent on the exit server. Review [the ports and certificate requirements](https://github.com/openm1ke/Secret-Tunnel/blob/v0.3.52/docs/FILES-SETUP.md) before enabling Share. Certificate issuance puts the server IP in public logs. Share is experimental. Public certificate issuance and external downloads still need end-to-end verification. The file manager is not yet available on Android.
