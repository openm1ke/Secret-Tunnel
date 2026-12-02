# Проверка выпуска 0.3.44

2 декабря 2026 года. По запросу пользователя ветка desktop editor state
включена в main (`c133a15`), общая версия приложения и агента обновлена
штатным set-version.py. Исходный коммит тега `v0.3.44`:
`77445487b11f967838579ed222fa0d6bf59f00b2`.

[Публичный релиз](https://github.com/openm1ke/Secret-Tunnel/releases/tag/v0.3.44)
опубликован 2 декабря в **16:25:03 МСК**, девять файлов: семь платформенных
payload и два файла подписанных контрольных сумм.

## Сборки и проверки

- [Первый release run](https://github.com/openm1ke/Secret-Tunnel/actions/runs/46886454976)
  собрал Android/TV и агент, но macOS больше семи минут оставался в очереди.
  Запуск отменён до публикации; исходный коммит, тег и номер не менялись.
- [Релиз на Intel runner](https://github.com/openm1ke/Secret-Tunnel/actions/runs/46888268023)
  — success: metadata, agent, Android, Windows, macOS universal, attest, publish.
- [CI main](https://github.com/openm1ke/Secret-Tunnel/actions/runs/46886455026)
  и [CI тега](https://github.com/openm1ke/Secret-Tunnel/actions/runs/46886455378)
  полностью успешны: Windows, macOS, Linux agent и 24 editor-сценария
  с четырьмя смежными browser suites.
- [Android main](https://github.com/openm1ke/Secret-Tunnel/actions/runs/46886455159)
  и [Android тега](https://github.com/openm1ke/Secret-Tunnel/actions/runs/46886455356)
  — success. Dependency checks main/тега и hosting catalog также успешны.
- До отправки: production UI build, те же browser suites, локализация,
  dependency/toolchain pins, справка и единая версия — успешно.

Все девять публичных файлов скачаны в `artifacts/release-0.3.44/`.
Production Ed25519 verifier подтвердил подпись и SHA-256 семи payload,
контекст подписи production, version=0.3.44.

- Windows: CRC portable ZIP, PE x86_64, 744 внутренних SHA-256.
- macOS: x86_64 + arm64, версия bundle 0.3.44, ad-hoc codesign integrity,
  ZIP CRC и DMG checksum. Это проверка целостности, не Developer ID/нотариализация.
- Android/TV: versionName=0.3.44, versionCode=34480 по штатной схеме,
  прежний production certificate, v2 подпись, три ABI/JNI, 16-КиБ ELF/ZIP alignment.
- Agent: static Linux x86_64 ELF без interpreter/shared dependencies,
  его SHA-256 совпадает с внутренним manifest. Оба desktop ZIP содержат
  побайтово тот же агент:
  `0872542035f19882e2f6caac21160f24faaed0b11e94b572809584764e01a0a7`.

Подробные результаты: `artifacts/release-0.3.44/verification.json`.
Код desktop-редакторов и native macOS save-проверки описаны в
[отчёте этапа 6](DESKTOP-EDITOR-STATE-2026-12-02.md).

## Границы

Рабочие серверы не обновлялись. Приложение и агент конечного SSH-выхода
обновляйте вместе до 0.3.44. iOS пока не входит в публичные артефакты.

Новая защита системного DNS Windows начата по отдельному запросу в ветке
`codex/windows-dns-protection`; её код **не входит** в неизменный тег 0.3.44.
Существующие ограничения системного DNS Windows и собственных DoH/DoT
приложений этим релизом не объявляются устранёнными.
