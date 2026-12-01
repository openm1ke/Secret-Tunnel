# Проверка релиза 0.3.42

Опубликован 1 декабря 2026 года, 18:41 МСК:
[Secret Tunnel v0.3.42](https://github.com/openm1ke/Secret-Tunnel/releases/tag/v0.3.42).
Тег и исходники всех payload: `9cfeadbbee5cbffddd006e769c555ec9c0c56fb7`.
Последующий `03808b2` обновляет только описание выпуска RU/EN; оно применено
к опубликованному релизу без повторной сборки и изменения payload.

## Сборки

- [Release](https://github.com/openm1ke/Secret-Tunnel/actions/runs/46679317089):
  metadata, agent, Android/TV, Windows, macOS, attest и publish — success.
  Запуск от main, `publish=true`, `macos_intel=true`; macOS содержит обе архитектуры.
- [Android CI](https://github.com/openm1ke/Secret-Tunnel/actions/runs/46679302850)
  и [зависимости](https://github.com/openm1ke/Secret-Tunnel/actions/runs/46679302922) — success.
- [Основной CI](https://github.com/openm1ke/Secret-Tunnel/actions/runs/46679302961):
  Windows и Linux agent — success. macOS check не получил runner за 15 минут.
  GitHub сообщил `The job was not acquired by Runner of type hosted even after
  multiple attempts` и нехватку ёмкости macOS arm64 pool. Повторный запуск получил
  runner и прошёл desktop-тесты/сборку, но capabilities test агента превысил
  внешний таймаут запуска процесса 3 с. В harness увеличен только запас на
  запуск/завершение процесса до 15 с и добавлена проверка Usage для неверных
  аргументов. Внутренний protocol timeout и production-код не менялись.
  Локально все три capabilities tests проходят. Итоговый
  [CI после исправления harness](https://github.com/openm1ke/Secret-Tunnel/actions/runs/46688567653)
  от `7aa076b` завершился успешно: macOS, Windows и Linux agent.
  Для ручного запуска добавлен выбор Intel runner, когда ARM pool недоступен;
  обычный push/PR сохраняет прежний runner. Отдельная macOS release job
  прошла тесты и universal build на Intel runner.

## Артефакты

Опубликованы все девять файлов: семь payload, SHA256SUMS.txt и его независимая
подпись SHA256SUMS.txt.sig. Релиз stable, не draft/prerelease; latest — v0.3.42.
Все CI payload скачаны в `artifacts/release-0.3.42/`. Production verifier:
`PASS 7 signed asset hashes for 0.3.42`. Публичные sums/sig скачаны отдельно
и побайтово совпадают с проверенным CI output.

- Android/TV: `dev.secrettunnel.android`, 0.3.42, versionCode 34274,
  min SDK 26, target SDK 34. APK v2 signature проверена; сертификат прежний:
  `ba3c35dd75def01d6892401c77708854d84888af8ba98cea17401c61078b73c2`.
  Все три ABI, JNI exports и ELF/ZIP alignment 16 КиБ проверены.
- Windows portable: ZIP CRC, PE x86_64; setup проверен по подписанному SHA-256.
  Установка на физическом Windows 10 этим процессом не выполнялась.
- macOS: ZIP CRC, Info.plist 0.3.42, Intel + Apple Silicon, minimum macOS 13.0,
  `codesign --verify --deep --strict`, DMG checksum. Подпись ad hoc;
  Developer ID/нотариализация не заявляются.
- Agent: Linux ELF x86_64, checksum внутри server archive; вложенные в Windows
  и macOS бинарники побайтово совпадают. SHA-256:
  `6ecb7b757d9dda68ac80a6fcd09f0adb3c0e35b5fdd728a55cb5addbca5cbf8a`.

Подробные локальные результаты: `artifacts/release-0.3.42/verification.json`.
Настройки пользователя, установленные приложения и боевые SSH-серверы
не обновлялись. Для эксплуатации нужны приложение и агент одной версии 0.3.42.
Обновлённое руководство и снимки интерфейса отправлены на gh-pages с сохранением
актуального каталога хостеров. Основные замеры:
[резервные маршруты](ROUTE-FAILOVER-2026-12-01.md),
[журнал наблюдений](CONNECTION-OBSERVATIONS-2026-12-01.md).

## Дальше

Следующий этап DNS начат отдельно в `codex/dns-resolver`; в релиз 0.3.42
он не включён. После DNS остаётся сопровождение UI и аппаратные проверки
Windows 10 / длительного сна физического Android.
