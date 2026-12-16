# Самостоятельное Rust-ядро: план и приёмка

Ветка `codex/standalone-rust-core`, база main 0.4.3. Параллельный выпуск
0.4.3 использует предыдущий коммит и не включает эту работу.

## Цель

Один владелец SSH/SOCKS/TCP/UDP/DNS, файлового протокола и наблюдений.
Android и iOS остаются нативными; OS background, Keystore/Keychain,
перехват и UI находятся в адаптерах. Ядро не зависит от Tauri и исходников
src-tauri. Существующие проверки хоста, лимиты, отмена и форматы сохраняются.

## Порядок

1. Перенести 21 общий Rust-файл из src-tauri в tunnel-core. Подключить desktop
   как потребителя библиотеки, убрать повторную компиляцию исходников и
   возможное дублирование process-wide состояний при миграции. Сохранить выбор SSH crypto backend:
   ring для mobile, существующий desktop default для desktop.
2. Заменить импорт failover исходником на зависимость session-control.
   Закрепить границы статической проверкой и отдельными core-тестами на
   Windows/macOS/Linux. Сохранить публичный API JNI/C и сериализацию.
3. Проверить core, desktop, JNI, нативные мобильные сборки; сравнить горячий
   путь до/после. Проверять latency/throughput/cancellation, а не только время
   сборки. Не обещать прирост пропускной способности без A/B замеров.
4. Следующим независимым этапом — общий контроллер очередей и восстановления
   для Kotlin/Swift; ОС остаётся владельцем разрешений и времени фона.
5. Затем типизированные FFI-контракты и диагностика, устранение измеренных
   узких мест. Не менять транспорт/криптографию попутно с переносом.

Базовое состояние: core lib 99 PASS / 1 ignored, Android 57 unit tests на
flavor, iOS 15 PASS / 16 fixture-dependent SKIP; реальные SSH проверки Drive
описаны в MOBILE-DRIVE-DOWNLOADS.md. Это не готовая приёмка нового ядра.

Известная исходная связанность: tunnel-core/src/lib.rs подключает исходники
из src-tauri через #[path]; desktop отдельно компилирует тот же движок и
мобильный Drive. Runtime-скрипты лежат в общем scripts/; registry-публикация
SDK не входит в первый этап, но Tauri не должен требоваться для core build.

## Первый этап реализации

- 20 общих Rust-файлов теперь принадлежат tunnel-core; чистый UDP-кодек
  перенесён в stream-mux и используется библиотекой ядра и агентом. Изменения
  тел сетевых функций отсутствуют; для адаптеров открыты необходимые API.
- Desktop использует зависимость secret-tunnel-core, включая Drive. Старый
  пример check_embedded тоже потребляет библиотеку, а не включает исходники.
- Failover берётся как модуль session-control, без импорта чужого Rust-файла.
- Ring остаётся default мобильного ядра; desktop явно выбирает прежние
  default-features russh через ssh-aws-lc. Смена crypto backend не проводилась.
- Проверка check-core-boundary.py отслеживает исходники, literal include,
  транзитивные path-зависимости UI и повторную компиляцию core в desktop.
  Шесть тестов границ проверяют допустимые и запрещённые зависимости.
- CI дополнен отдельными тестами core с desktop backend на macOS/Windows.
  Это важно: тесты dependency-крейта не выполняются автоматически вместе с
  тестами приложения. Перемещённые тесты не должны исчезнуть из приёмки.

## Результаты локальных проверок

- Desktop с desktop-files: 77 PASS / 24 ignored после переноса unit-тестов
  общего движка в core. Включена проверка идентичности типов и функции
  счётчиков между desktop и библиотекой.
- Core: 94 PASS / 1 ignored с ring и столько же с desktop crypto backend.
  Три теста UDP-кодека теперь в stream-mux, два failover-теста в session-control.
- Stream-mux: 66 PASS. Agent с download,share-https: 36 PASS + интеграционные
  наборы PASS; старые три codec-теста перенесены в библиотеку, не удалены.
- JNI и iOS C bridge: cargo check PASS. Новые native/mobile сборки проверяются
  отдельно; host cargo check не считается доказательством native ABI.
- Проверки карты/навигации: 17 PASS. Dependency pins PASS.
- Первый запуск агентских storage-тестов упёрся в резерв свободного места
  (Limit). Удалён только пересоздаваемый target-кэш старой чистой 0.3.48
  worktree; освобождено 9 GiB. После этого полная проверка агента прошла.
  Production storage reserve не менялся.

## Измерение горячего пути

[Результат](../benchmarks/core-boundary-2026-12-16.json). Публичный UDP codec API:
200000 encode/parse циклов с 1200 байт, семь чередующихся пар baseline/candidate.
Медиана 219,71 → 220,34 нс, отношение 1,0029. Это шум одного Mac при параллельных
сборках, не доказанный выигрыш или регресс. Зависимости собраны в dev-профиле,
harness оптимизирован. SSH, пропускная способность сети и расход батареи этим
не измеряются. Скрипт повторения: benchmarks/core-boundary/compare.py.

Вне первого этапа: единый планировщик upload/download/retry для Kotlin/Swift,
публичный стабильный SDK и упаковка общих runtime-скриптов, типизированный FFI,
полная нагрузочная A/B проверка реального SSH и физические устройства.

## Нативные сборки и границы

Android: свежие JNI для трёх ABI, mobile/TV debug APK, 57 unit tests на
flavor, lint и проверка ELF 16 KiB PASS. iOS: свежая Rust staticlib для Simulator,
полный XCTest — 15 PASS / 16 fixture-dependent SKIP, 0 FAIL. Native desktop
WebView + IPC — все семь smoke-сценариев PASS. Default desktop и desktop-files
all-targets compile/check PASS, включая пример check_embedded.

Скрипт `scripts/check-core-isolation.py --offline` копирует только Rust-крейты,
общие runtime-скрипты и JSON каталога хостеров в временную папку, где нет
src-tauri/src, UI или мобильных адаптеров, и запускает cargo check. Первый
пробный запуск без каталога хостеров показал его compile-time зависимость на
`site/catalog/hosting-v1.json`. В проверку добавлен именно каталог данных,
не UI. Registry-ready упаковка всех runtime assets остаётся следующим этапом.

Выпуск 0.4.3 завершён отдельно: после исправления явного пути Drive downloads
в main опубликован подписанный релиз; архитектурная ветка в него не входит.

Первый Windows CI остановился в новом Python boundary-checker до сборки core: исходники читались в локальной Windows-кодировке. Исправлено явное UTF-8 во всех чтениях; добавлена проверка с кириллицей и требованием явной кодировки. Это ошибка QA-инструмента, runtime ядра не менялся.

Следующий этап выполнен в отдельной ветке: [общий Rust-контроллер очередей и восстановления](RUST-TRANSFER-CONTROLLER.md), мобильные fault/restart проверки и SSH A/B. Этот этап также не опубликован.
