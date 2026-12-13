## Secret Tunnel 0.3.54

Добавлены **пачки файлов, загрузка папок и очередь Drive** на Windows и macOS. Нажмите **«Отправить файлы»**, выберите несколько документов или используйте **«Загрузить папку»**. Можно перетащить файлы и папки из проводника прямо в открытый Drive. Папки сохраняют вложенную структуру, включая пустые каталоги.

Файлы отправляются последовательно. Очередь показывает прогресс и текущий файл, сохраняет завершённые объекты и позволяет продолжить прерванную передачу. **«Удалить очередь»** отменяет незавершённую отправку; уже загруженные файлы остаются. Ограничения места и числа объектов на сервере продолжают действовать.

На **Android** появился экран **«Ещё → Файлы»**: выбор сервера, загрузка нескольких документов и папки, системное сохранение файлов, папки, переименование, перемещение, версии, корзина и резервная копия ключа.

### Как проверить на компьютере и телефоне

1. Обновите клиент и агент на конечном сервере до **0.3.54**. Резервную копию ключа файлов сохраните отдельно от пароля.
2. Для прежнего Drive на исходном компьютере включите **«Ключ файлов → Доступ с других устройств → Включить доступ по SSH»**, если это ещё не сделано. Используйте на другом устройстве те же адрес, порт, пользователя и приватный SSH-ключ конечного узла. Промежуточный сервер может отличаться. Загружать старые файлы заново не нужно.
3. Откройте Drive, выберите несколько файлов и папку. После паузы нажмите **«Продолжить очередь»**. На компьютере не перемещайте исходники до завершения; мобильный клиент хранит временные копии в закрытой области приложения.

Во время мобильной передачи держите экран приложения открытым. Длительные фоновые передачи, сон и смена сети на физических телефонах ещё требуют проверки. Перетаскивание из настоящего Windows Explorer также нуждается в ручном прогоне. На Android системный множественный выбор и папка проверены на эмуляторе; передача и совместимость со старым Drive проверены через реальный SSH. iOS Drive реализован в исходниках и проверен в Simulator; IPA в этом релизе нет.

[Настройка Drive](https://github.com/openm1ke/Secret-Tunnel/blob/v0.3.54/docs/FILES-SETUP.md) · [Результаты QA и границы проверки](https://github.com/openm1ke/Secret-Tunnel/blob/v0.3.54/docs/architecture/privacy-hub/MOBILE-DRIVE-QA-2026-12-13.md)

## English

**Drive batch uploads, folder uploads and a resumable queue** are now available on Windows and macOS. Select multiple files, choose a folder or drop files and folders from the system file manager into the open Drive. Nested and empty folders are preserved. Files upload sequentially, completed objects are checkpointed, and interrupted uploads can resume. Clearing the queue preserves files already uploaded. Existing server storage and object limits still apply.

**Android** now has **More → Files** with multi-document and folder selection, system file export, folders, rename and move, versions, trash and file-key backups. To open an existing Drive on another device, enable SSH key access on the original computer first, then use the same final server address, port, username and private SSH key. Back up your file key and update clients and the exit agent to 0.3.54.

Keep the mobile app open during transfers. Long background transfers and physical-device sleep/network changes still need validation. Windows Explorer drag-and-drop also needs a manual smoke test. iOS support is included in source and tested in Simulator; no IPA is published.
