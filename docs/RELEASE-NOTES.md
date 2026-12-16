## Secret Tunnel 0.4.5

Типизированный Drive на Android и iOS:

- Команды, ответы, прогресс и восстановление очередей используют общий версионированный контракт Rust. Мобильные клиенты проверяют тип ответа и получают стабильные коды ошибок.
- Сохранены загрузка и скачивание, папки, версии, корзина, перенос ключа и экспорт файлов. Ключи, зашифрованные файлы и существующие журналы очередей сохраняют совместимость.
- Неизвестные команды, лишние поля и неподдерживаемые версии отклоняются без вывода секретных параметров в ошибке.
- Исправлено продолжение старой очереди загрузки без необязательного поля папки; внутреннее состояние скачивания не попадает в новый запрос выбора файлов.

На Android Emulator и iOS Simulator проверены обрыв SSH, пауза, системная приостановка и перезапуск процесса. В обоих случаях скачивание продолжилось после остановки на 192 КиБ, целостность подтверждена SHA-256. Это улучшение контракта и надёжности интеграции; ускорение SSH не заявляется.

**Ограничения:** Android Doze и фоновые ограничения iOS на физических устройствах требуют отдельной проверки. После принудительного закрытия iOS-приложения его нужно открыть снова. Публичная IPA не выпускается.

Обновите приложение и серверный агент до **0.4.5**. Выпуск включает Windows x64 setup/portable, macOS universal DMG/ZIP, Android, Android TV и Linux-агент.

## English

Typed Drive API for Android and iOS: commands, outputs, progress, recovery state and stable error codes now share a versioned Rust contract. Existing encrypted files, keys and queue journal v1 remain compatible. Unknown commands, extra fields and unsupported versions are rejected without echoing secret input. Old upload intent without an optional folder resumes correctly; internal download completion flags stay out of public requests.

SSH interruption, pause, suspension and process restart passed on Android Emulator and iOS Simulator with SHA-256 integrity verification. Physical-device background scheduling remains separate QA. No SSH speed gain is claimed. Update applications and the server agent to **0.4.5**. No public iOS IPA.
