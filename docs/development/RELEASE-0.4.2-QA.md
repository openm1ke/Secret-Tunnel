# Проверка объединённого выпуска 0.4.2

2026-12-16. Объединены desktop screen refinement, mobile Drive recovery и исходники обновлённого сайта.

- Desktop UI: TypeScript/Vite PASS. Browser: редакторы, 50 сочетаний компоновки, Files, Windows DNS UI, macOS Guard UI, Privacy PASS.
- Desktop Rust: 171 PASS, 25 ignored. Shared tunnel core: 98 PASS, 1 ignored. Live ignored speed tests не запускались.
- Android: штатный build-android.sh, обе разновидности mobile/TV, свежие JNI для arm64-v8a, armeabi-v7a и x86_64; unit/assemble/lint PASS. Проверки упаковки, подписи debug APK и ELF 16 KiB PASS.
- iOS Simulator: заново собран Rust 0.4.2; приложение и XCTest PASS: 14 passed, 12 skipped (требуют отдельные fixtures). Изолированный bundle ID; симулятор после проверки остановлен.
- macOS native GUI: В исходном smoke два прогона дали timeout WebDriver на reload в language/theme, два прошли. После паузы 500 мс на замену WKWebView automation bridge (до проверки нового документа, языка, темы и IPC) три последовательных прогона — все 7 PASS. Дедлайн готовности не повышался. Конфигурация тестового приложения изолирована и удалена после прогона. Это наблюдение не считается подтверждённым дефектом релизного приложения.
- Версии, локализация, dependency pins, карта разработки и git diff --check PASS.

Ранее в ветке mobile Drive на одноразовой Ubuntu проверены обрыв SSH и завершение процесса с восстановлением очереди на Android Emulator и iOS Simulator: SHA-256 исходного/скачанного файла совпал, дубликатов нет. Подробности: MOBILE-DRIVE-RECOVERY.md. Изменения экранов и импорта описаны в WORKSPACE-SCREEN-REFINEMENT.md.

Ограничения: на этом Mac не проверялся настоящий Windows Guard; физические Realme/iPad не подключены. Длительное энергосбережение и планирование фоновых задач iOS не гарантируются тестом симулятора. Публичная IPA не выпускается. Релизные подписи и Windows/macOS universal packaging проверяются CI.

## Исправление зависимости перед выпуском

CI выявил опубликованный 2026-12-15 GHSA-rfgr-cjwv-66j6 в build-time semver 6.3.1. В корневом package-lock обновлена только эта транзитивная зависимость до исправленной 6.3.2, без изменения диапазонов прямых зависимостей. Источник: https://github.com/advisories/GHSA-rfgr-cjwv-66j6 . После npm ci сборка UI и npm audit --audit-level=low прошли (0 vulnerabilities).

## Windows CI

В main CI нативные Rust-тесты Windows прошли. Новый smoke сценарий сохранения приложений был отклонён валидатором, поскольку фикстура передавала macOS signing ID вместо имени .exe. Исправлена только фикстура: Windows получает SecretTunnelQaUninstalled.exe, macOS — прежний ID. Перехват не включается. Production-исходники и релизные бинарники этой правкой не затрагиваются.

Повтор выявил дополнительное ограничение Windows: префикс SecretTunnel защищён от перехвата собственного транспорта. Окончательная фикстура — QaUnusedApplication.exe; запрещённые имена и signing ID по-прежнему отклоняются.
