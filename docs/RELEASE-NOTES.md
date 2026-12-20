## Secret Tunnel 0.4.9

В этой версии обновился интерфейс для macOS и Windows. В «Обзоре» рядом с сервером и маршрутом теперь находятся большая кнопка «Старт» и отдельный «Перезапуск». После подключения основная кнопка меняется на «Стоп».

- Свет в туннеле показывает состояние SSH. Во время подключения он пульсирует, после подключения горит ровно. Движение появляется только при передаче данных. Можно использовать системное сокращение движения.
- Перехват приложений, блокировка при обрыве и DNS показаны отдельно. По ним видно, что подтверждено и где данные устарели. Подробные проверки открываются в «Диагностике».
- В «Серверах» проще найти профиль и проверить цепочку. В «Приложениях» виден результат автоматического применения правил. Настройки показывают, какие изменения ещё нужно сохранить.
- В Drive над списком файлов видны очередь, прогресс текущего файла, пауза и повторные попытки. Можно сменить раздел во время загрузки.
- SSH-терминал и монитор сервера открываются прямо из бокового меню. Обновлены встроенная справка и иллюстрации.

Существующие профили, ключи и файлы сохраняются. **Обновите приложение и агент до 0.4.9.** Версию агента можно проверить в «Настройки» → «О программе» → «Агент на сервере».

В выпуск входят Windows x64 (установщик и portable), macOS universal (DMG и ZIP), Android, Android TV и агент Linux x86_64. Публичная IPA для iOS не выпускается.

## English

The macOS and Windows apps have a new desktop interface. Overview puts the selected server, route, Start or Stop, and a separate Restart button together.

- The tunnel light pulses while connecting and stays steady when SSH is connected. Directional motion follows recent traffic and respects reduced motion.
- App interception, disconnect protection and DNS each show their own status. Stale data is marked unavailable. Diagnostics holds the detailed checks.
- Find profiles and review jump hosts in Servers. Apps shows when rules have been applied. Settings shows unsaved changes.
- Drive shows the upload queue above the file list with per-file progress, pause and retry states. Uploads can continue while you use other sections.
- The SSH terminal and server monitor are one click away in the sidebar. The built-in guide includes updated screenshots.

Existing profiles, keys and file formats are unchanged. **Update the app and server agent to 0.4.9.** Packages cover Windows x64, universal macOS, Android, Android TV and the Linux x86_64 server agent. There is no public iOS IPA.
