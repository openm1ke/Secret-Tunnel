# Проверка выпуска 0.3.43

2 декабря 2026 года. DNS-ветка `codex/dns-resolver` включена в main merge-коммитом
`3cea7dd`. Общая версия приложения и агента обновлена штатным set-version.py;
исходный коммит и тег `v0.3.43` — `ced15bcec9fcf68f1f5023724df6796b8285ef42`.

[Публичный релиз](https://github.com/openm1ke/Secret-Tunnel/releases/tag/v0.3.43)
опубликован 2 декабря в 13:42:13 МСК: семь платформенных payload и два файла
подписанных контрольных сумм. Нового номера для повторной сборки не создавалось.

## CI

- [Исходный release run](https://github.com/openm1ke/Secret-Tunnel/actions/runs/46858001819)
  собрал Android/TV, Windows и agent, но macOS ждал ARM-runner больше 13 минут.
  Запуск отменён, исходный код и тег не менялись.
- [Повторная публикация на Intel runner](https://github.com/openm1ke/Secret-Tunnel/actions/runs/46860697289)
  — success: metadata, agent, Android, Windows, macOS universal, attest, publish.
  Оба типа Mac поддерживаются одним universal архивом.
- [CI main](https://github.com/openm1ke/Secret-Tunnel/actions/runs/46857995649)
  и [CI тега](https://github.com/openm1ke/Secret-Tunnel/actions/runs/46858001846)
  — success: macOS Apple Silicon, Windows, Linux agent.
- [Android main](https://github.com/openm1ke/Secret-Tunnel/actions/runs/46857995603)
  и [Android тега](https://github.com/openm1ke/Secret-Tunnel/actions/runs/46858001843)
  — success. Dependency checks main/тега и hosting catalog тега также успешны.

Перед отправкой: production UI build, локализация (1612 сообщений), проверка
справки, dependency/toolchain pins, версия всех приложений/агента и 23 теста
агента (17 unit + 3 CLI + 3 subprocess) — успешно. Функциональный DNS до
выпуска проверен на VM и [физическом Realme / Android 14](DNS-REALME-2026-12-02.md).

## Скачанные публичные файлы

Все девять файлов скачаны из публичного релиза в `artifacts/release-0.3.43/`.
Production verifier с доверенным Ed25519-ключом подтвердил подпись и SHA-256
всех семи payload. Envelope имеет production format, version=0.3.43.

- Windows: CRC portable ZIP, x64 PE приложения и SHA-256 744 внутренних файлов.
- macOS: arm64 + x86_64, CFBundleShortVersionString=0.3.43, ad-hoc codesign
  integrity, ZIP CRC и DMG checksum. Реальный guardian с изолированным фиктивным
  CLI подтвердил stdin/EOF, SIGTERM cleanup/ACK и отказы на неверном профиле
  или отсутствии ACK. Рабочее сетевое расширение не менялось.
- Agent: Linux x86_64 static PIE, без ELF interpreter / DT_NEEDED; упакованная
  SHA-256 соответствует бинарнику. Агент в обоих desktop ZIP побайтово совпал
  с серверным архивом. SHA-256 бинарника:
  `9ab79aff4db1eb767cf0e46423a1086d90071a4e7f3d6c0b51df59b693288ff5`.
- Android/TV: versionName=0.3.43, versionCode=34378 (база 34300 + номер CI build
  78 по штатной схеме), production application ID, v2 подпись прежним сертификатом,
  три ABI, JNI и выравнивание ELF/ZIP на 16 КиБ.

Подробные суммы и результаты — `artifacts/release-0.3.43/verification.json`
и подписанный SHA256SUMS.txt. Руководство, screenshot DNS и setup-for-ai.md
опубликованы на сайте; publish-site.sh сохранил более свежий каталог хостеров.

## Границы

Рабочие серверы этим выпуском не обновлялись. Приложение и агент конечного
SSH-выхода нужно обновлять до 0.3.43 вместе. Внутренний resolver работает с
обычным UDP/TCP DNS; настройки DoT/DoH Android/браузеров независимы. Windows
DNS Client/broker, мобильная сеть, другие прошивки и ночной прогон телефона
без зарядки остаются отдельными проверками. iOS пока не входит в релиз.

Последующий этап управления desktop UI ведётся отдельно: его код не входит
в неизменный тег 0.3.43 и не подменяет опубликованные файлы.
