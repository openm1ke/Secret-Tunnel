# Проверка релиза 0.3.41

Опубликован 1 декабря 2026 года, 09:28 МСК:
[Secret Tunnel v0.3.41](https://github.com/openm1ke/Secret-Tunnel/releases/tag/v0.3.41).

Код в main и тег `v0.3.41` указывают на
`5df94f9dc6202bc2e0bbcc790da70c282d887355`.
Релиз стабильный, не draft и не prerelease; GitHub latest указывает на него.
Версия приложений и агента согласована скриптом `set-version.py`.

## Пайплайны

- [Release](https://github.com/openm1ke/Secret-Tunnel/actions/runs/46586371556):
  metadata, agent, Android/TV, Windows, macOS, attest и publish — success.
  Запущен workflow_dispatch от main с `publish=true`, `macos_intel=true`.
  Intel runner собрал универсальное приложение; архитектуры не сокращались.
  Тег создал publish job на проверенном исходном коммите.
- [Основной CI](https://github.com/openm1ke/Secret-Tunnel/actions/runs/46586332707),
  [аудит зависимостей](https://github.com/openm1ke/Secret-Tunnel/actions/runs/46586332673)
  и [Android CI](https://github.com/openm1ke/Secret-Tunnel/actions/runs/46586332655)
  на том же коммите завершены успешно.

Опубликовано девять файлов: семь payload (два APK, два Windows, два macOS,
Linux-агент), `SHA256SUMS.txt` и независимая подпись `SHA256SUMS.txt.sig`.

## Локальная проверка артефактов

Все семь CI payload скачаны в `artifacts/release-0.3.41/`. Встроенный
верификатор `release-trust` подтвердил production-формат подписи, версию
0.3.41 и SHA-256 каждого файла: `PASS 7 signed asset hashes for 0.3.41`.
Публичные sums и sig дополнительно скачаны из GitHub Release и побайтово
совпадают с проверенным CI output. Payload повторно из публичного релиза
не скачивались; publish job загрузил проверенные файлы и завершён успешно.

- Android и TV: application ID `dev.secrettunnel.android`, версия 0.3.41,
  versionCode 34172, min SDK 26, target SDK 34. APK Signature Scheme v2
  проверена. SHA-256 сертификата
  `ba3c35dd75def01d6892401c77708854d84888af8ba98cea17401c61078b73c2`
  совпадает с прежней release-сборкой. Для трёх ABI проверены ELF/ZIP
  alignment 16 КиБ, JNI exports и notices.
- Windows portable: ZIP CRC всех 758 записей, основной PE x86_64.
  Установщик проверен по подписанному SHA-256; в локальной Windows GUI
  установка этого релиза не повторялась. CI выполняет NSIS regression tests.
- macOS: ZIP CRC, Info.plist 0.3.41, arm64 + x86_64, minimum macOS 13.0
  в обеих архитектурах. `codesign --verify --deep --strict` подтверждает
  целостность ad-hoc подписанного bundle, `hdiutil verify` — checksum DMG.
  Это не проверка Developer ID или нотариализации.
- Linux-агент: ELF x86_64, собственный checksum архива и совпадение бинарника,
  вложенного в оба desktop bundle. SHA-256 агента:
  `cf99f786ae6f89160f26e20a457237a1533a1b8b690d1e7bab100c8e9cc5b22d`.

Пользовательские настройки, рабочие SSH-серверы и установленные приложения
не обновлялись этим процессом. Для эксплуатации нужны приложение и агент
версии 0.3.41. Ночной сценарий Realme остаётся пользовательской проверкой;
стендовые результаты восстановления приведены в
[отчёте подэтапа 3.1](DIAGNOSTICS-RECOVERY-2026-12-01.md).

## Продолжение разработки

Во время сборки начат следующий подэтап в отдельной ветке
`codex/connection-diagnostics`: [диагностика транспорта 3.2A](CONNECTION-DIAGNOSTICS-2026-12-01.md).
Функциональный коммит `7b13fd8` имеет успешные macOS/Windows CI и Android CI.
В main и опубликованный v0.3.41 эти новые показатели не включены.
Тестовые APK имеют отдельный application ID и сохраняются локально.
