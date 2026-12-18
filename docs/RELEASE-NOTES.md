## Secret Tunnel 0.4.7

Общее Rust-ядро, восстановление соединений и единый API терминала:

- Собраны накопленные доработки после 0.4.5, включая события Drive из отменённого выпуска 0.4.6. Android и iOS получают полный снимок очереди: прогресс, паузу, ожидание сети, повтор и завершение. Частые обновления объединяются, в простое подписки спят.
- Политика повторов и восстановления после длительной приостановки вынесена в Rust. Desktop сохраняет прежние интервалы повторов; iOS ограничивает начальные временные сбои тремя попытками и защищает новый сеанс от запоздавших callbacks. Ошибки доверия и авторизации не очищаются сменой сети.
- Причины ошибок SSH сохраняются до контроллера восстановления. Тайм-аут, отказ аутентификации, ключ хоста и несовместимость агента различаются по кодам; общее уведомление о выходе worker не скрывает точную причину.
- Desktop, Android и iOS используют единый типизированный API SSH-терминала. Сохраняются проверка ключей, ограниченные очереди, подтверждение прочитанного вывода, отмена подключения и изоляция экрана. Автоматического переподключения с повтором команд нет.
- Подготовлены генерируемые контракты Kotlin/Swift и проверяемый исходный SDK для дальнейшей разработки нативных клиентов. Ключи, шифрованные файлы и существующие журналы очередей сохраняют совместимость.

Проверки текущего этапа: 152 теста ядра на каждом криптобэкенде, 77 desktop-тестов, 20 JNI-проверок, 20 Swift/C host XCTest, настоящий PTY напрямую и через промежуточный узел, Android Activity/WebView, проверка типов iOS-интерфейса по SDK и тестовые сборки Android/Windows. Эти проверки не доказывают работу сна, Doze или NetworkExtension на физических устройствах. Первый холодный запуск локальной VM иногда превышает дедлайн открытия SSH-канала; причина остаётся отдельной задачей. Рост пропускной способности SSH не заявляется.

Обновите приложение и серверный агент до **0.4.7**. Выпуск включает Windows x64 setup/portable, macOS universal DMG/ZIP, Android, Android TV и Linux-агент. Публичная IPA не выпускается.

## English

This release consolidates the shared Rust engine work since 0.4.5, including Drive queue events from the cancelled 0.4.6 release. Mobile queues deliver complete coalesced snapshots rather than polling progress. Generated Kotlin/Swift contracts and an isolated source SDK support future native clients.

Android, iOS Packet Tunnel and desktop share retry/suspension policy while native adapters retain OS networking, packet engines and credentials. Desktop backoff is preserved; iOS bounds initial transient retries and rejects stale completion after Stop or path changes. Structural SSH failure codes survive worker/native boundaries, so recovery does not classify embedded startup failures by translated messages.

One versioned terminal API serves all clients. It retains verified SSH routes, bounded ACK output/input, cancellation, renderer isolation and no shell input replay. Real disposable PTY, mobile bridge/WebView and Android/Windows candidate checks passed. Physical-device sleep/Doze/NetworkExtension QA and the cold local-VM SSH channel-admission timeout remain explicit open work; no SSH throughput gain is claimed.

Update applications and the server agent to **0.4.7**. No public iOS IPA.
