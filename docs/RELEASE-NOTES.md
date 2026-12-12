## Secret Tunnel 0.3.51

На Windows x64 и macOS появился раздел **Файлы**.

- **Drive** шифрует файлы на компьютере перед отправкой на ваш VPS. Можно создавать папки, переносить файлы, продолжать прерванную отправку, восстанавливать версии и пользоваться корзиной.
- **Download** загружает файлы по HTTPS прямо на VPS. Фоновый процесс шифрует результат и помещает его в Drive. До шифрования сервер видит адрес источника и содержимое.
- **Ключ файлов** хранится в системном хранилище. Сохраните резервную копию с паролем до переноса на другое устройство.

Обновите агент на конечном сервере Linux x86_64 и [включите хранилище и очередь](https://github.com/openm1ke/Secret-Tunnel/blob/v0.3.51/docs/FILES-SETUP.md). Эти возможности включаются отдельно по выбору владельца VPS. Публичные ссылки Share остаются в разработке. На Android интерфейс файлов пока недоступен.

## English

**Files** is available on Windows x64 and macOS.

- **Drive** encrypts uploads locally. Organize folders, move files, resume interrupted uploads and restore versions or deleted files.
- **Download** fetches HTTPS files directly on your VPS. A background worker encrypts each result for Drive. The VPS can see the source URL and plaintext before encryption.
- Back up your file key with a password before moving to another device.

Update the Linux x86_64 agent on the exit server and [enable storage and the optional download worker](https://github.com/openm1ke/Secret-Tunnel/blob/v0.3.51/docs/FILES-SETUP.md). Public Share links and the Android file manager are not included in this release.
