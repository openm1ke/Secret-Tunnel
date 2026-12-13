## Secret Tunnel 0.3.53

На Windows x64 и macOS можно открыть **Drive на нескольких компьютерах** с одним приватным SSH-ключом конечного сервера. Это опция. Приложение сохраняет на сервере зашифрованную копию ключа Drive только после вашего подтверждения. Загружать файлы заново, открывать публичные порты или выпускать сертификат не нужно.

### Если вы уже пользуетесь Drive

1. На компьютере, где открываются файлы, выберите **Файлы → Ключ файлов → Резервная копия ключа**. Храните файл `.age` отдельно от пароля.
2. Обновите оба клиента и агент на конечном сервере. На первом компьютере проверьте, что ваши папки открываются. Выберите **Ключ файлов → Доступ с других устройств → Включить доступ по SSH**.
3. На втором компьютере выберите профиль с теми же адресом, портом, пользователем и приватным SSH-ключом конечного сервера. В Drive нажмите **Обновить список**. Промежуточный сервер может отличаться.

Доступ получит каждый, у кого есть этот приватный ключ и доступ к учётной записи сервера. Сохраните исходные реквизиты подключения. Автоматической смены привязки пока нет. Если старый ключ файлов потерян вместе со всеми резервными копиями, SSH-ключ сам по себе не восстановит старые файлы.

Клиент проверяет импортированный ключ по зашифрованным данным и сохраняет ключи для других серверов. При ошибке прав доступа установщик указывает проблемный каталог. [Инструкция по настройке и переносу Drive](https://github.com/openm1ke/Secret-Tunnel/blob/v0.3.53/docs/FILES-SETUP.md). На Android файловый менеджер пока недоступен.

## English

Windows x64 and macOS can now open **Drive on multiple computers** with the same private SSH key for the final server. This is optional. Only after you confirm does the app store an encrypted copy of the Drive key on your server. Existing files stay in place. Drive requires no public web ports or TLS certificate.

1. On the computer that can read the files, back up your file key under **Files → File key**. Store the `.age` backup separately from its password.
2. Update both clients and the agent on the final server. On the first computer, check that your folders open, then choose **File key → Access from other devices → Enable SSH key access**.
3. On the second computer, use the same final server address, port, username and private SSH key. Refresh the Drive list. The jump server can differ.

Anyone with the same private key and access to that server account can unlock the Drive key. Keep your original connection details. Automatic key rotation is not available yet. An SSH key alone cannot recover older files if you lost the original file key and all backups.

The app checks imported keys against encrypted Drive data and preserves keys for other servers. Storage setup now identifies directories with unsafe write permissions. The file manager is not yet available on Android.
