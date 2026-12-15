# Workspace 0.4.1 — итог локальной проверки

16 декабря 2026. Ветка `codex/desktop-workspace`, база `c27a6cd`.
Кандидат 0.4.1 собран локально. Публичный релиз, сайт и серверные агенты
не публиковались/не обновлялись. Рабочие профили не использованы.

## Сборки

- Android mobile и TV: свежие Rust JNI 0.4.1 и patched hev TUN для
  armeabi-v7a / arm64-v8a / x86_64. Gradle assemble, unit tests и lint завершены.
  На JNI использован штатный build-android.sh; упаковка выполнена теми же Gradle
  задачами через существующий cache после остановки повторной загрузки зависимостей.
- APK имеют отдельный application ID `dev.secrettunnel.android.testbuild`,
  подписаны debug-ключом, устанавливаются отдельно от production.
  Проверены APK ABI, 16 KiB ELF alignment, upstream pin, лицензии и подписи.
- iOS Simulator: заново собран Rust `aarch64-apple-ios-sim --release --locked`,
  библиотека скопирована в ios/build/lib/iphonesimulator и приложение перелинковано.
  Bundle ID `dev.secrettunnel.qa041.ios`, отдельный симулятор iPhone 17 / iOS 27.2.
  ZIP содержит приложение для Apple Silicon Simulator, не IPA для телефона.

Локальные пакеты (игнорируются Git):

```
artifacts/android/SecretTunnel-0.4.1-mobile-test.apk
artifacts/android/SecretTunnel-0.4.1-tv-test.apk
artifacts/ios/SecretTunnel-0.4.1-ios-simulator.zip
artifacts/qa-0.4.1/SHA256.json
```

## Результаты

| Область | Результат |
| --- | --- |
| Desktop TypeScript/Vite, RU/EN | PASS |
| Desktop browser | 34 сценария редакторов/навигации + 10 функциональных наборов PASS |
| Настоящий macOS Tauri | 6 сценариев PASS: изоляция, IPC, меню/журнал, запись профиля, отрицательная валидация, язык/тема/reload |
| Android mobile unit tests | 55 PASS, 0 failures/errors/skipped |
| Android TV unit tests | 55 PASS, 0 failures/errors/skipped |
| Lint mobile / TV | 0 ошибок; 81 / 82 предупреждения; это не нулевой warning baseline |
| Android phone instrumentation | WorkspaceTest + NavigationTest: 3 PASS на API 34 arm64 |
| Android TV instrumentation | WorkspaceTest: 1 PASS на том же стенде в TV flavor |
| iOS XCTest | 22 всего: 13 PASS, 9 серверных сценариев SKIP без реквизитов, 0 failures |
| Сайт Chrome | 390/1280 px × light/dark, нет горизонтального переполнения; изображения загружаются, mobile menu → guide PASS, JS errors 0 |
| Общие проверки | Версия 0.4.1, dependency pins, локализация, генерация помощи, 17 областей карты, git diff --check PASS |

Android-инструментальный тест проверяет наличие основных назначений, серверы,
настройки, сохранение трёх акцентов и отличимость цветов текста/фона в обеих темах.
Прежний NavigationTest проверяет переходы, выбор приложений/свитчей и UDP-приоритет.

## Исправления по результатам проверки

- TV flavor явно выбирает TV-компоновку. На generic Android-образе без Leanback
  первая проверка обнаружила отсутствие начального фокуса в touch mode.
  У TV-пунктов включён isFocusableInTouchMode; повтор PASS. Независимые события
  D-pad DOWN/UP подтвердили фокус на «Приложения», OK открыл экран, Back вернул обзор.
- Добавлен отсутствовавший значок «Файлы» Android. У первичной настройки оставлена
  одна основная кнопка мастера, ручная настройка стала вторичной.
- Обновлены системные цвета Android, чтобы при открытии не вспыхивала старая
  зелёная тема. Явные состояния ошибок/предупреждений сохранены.

## Снимки и документация

В site/assets обновлены логотип, иконки, desktop overview/редакторы/приложения,
Android home/settings и новые ios-home.webp / android-tv-home.webp.
Главная сайта показывает desktop, phone и TV с подписью демонстрационных данных.
Обновлены desktop/mobile/TV пути в SETUP-FOR-AI, guide/knowledge, производные
docs/help. Полные локальные снимки: output/playwright/*041*.png и workspace-*.png.

Карта Graphify пересобирается по хешам; новые компоненты включены в curated map.
Статус актуальности проверен, артефакты и credentials в карту не попадают.

## Границы

TV проверен как TV APK на generic Android API 34 в размере 1920×1080 с D-pad,
а не на физическом Android TV и не на сертифицированном Google TV OS-образе.
iOS Simulator не проверяет Network Extension и VPN enforcement. Здесь не проведён
новый сетевой прогон RU/FR, Doze, реальный сон/смена сети и Windows WinDivert.
Существующие IPC/сетевые команды сохранены, но GUI/unit PASS не является
доказательством отсутствия утечек.

Прежде чем выпускать: отдельно подтвердить дизайн на Windows и реальных устройствах,
включая TV-пульт/системные file pickers, и провести подходящий сетевой smoke.
Релиз по этой работе не запущен.
