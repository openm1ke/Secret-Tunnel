## Secret Tunnel 0.4.1

Новый интерфейс **«Рабочее пространство»**: «Обзор», «Приложения», «Файлы», «Серверы» и «Диагностика», настройки отдельно снизу. Все прежние экраны доступны внутри разделов. Журнал открывается по запросу; подробные параметры и проверки — в «Технические сведения и проверки».

Новая иконка сохраняет туннель и свет в глубине: свет пульсирует при подключении и горит при работающем SSH. Нейтральная светлая/тёмная палитра и три локальных акцента — синий, графитовый, тёплый — на desktop, Android/TV и iOS. На мобильных устройствах файлы и серверы вынесены в основные вкладки; TV-меню поддерживает фокус пульта.

SSH, перехват приложений, блокировка при обрыве и DNS показываются раздельно. Подключение SSH не означает перехват всего устройства. Сохранены существующие правила, ключи и сетевые команды. Обновляйте приложение и серверный агент вместе до **0.4.1**.

Обновлены главная страница сайта, инструкции и демонстрационные снимки. В исходниках добавлены локальная карта Graphify, опциональный read-only Serena MCP, закреплённые Rust-скиллы и изолированные native GUI-проверки.

Проверено локально: 34 desktop browser-сценария и 10 наборов, 6 нативных GUI-сценариев macOS; по 55 Android mobile/TV unit-тестов, 3 phone и 1 TV инструментальный сценарий; iOS — свежий Simulator build и 13 тестов, 9 серверных пропущены без реквизитов. Реальные Windows 10, физический Android TV и iOS Network Extension не входят в этот локальный прогон.

**В релиз входят:** macOS universal, Windows x64 установщик/portable, Android, Android TV и Linux-агент. iOS остаётся в исходниках; публичная IPA не выпускается.

[Подробный отчёт](https://github.com/openm1ke/Secret-Tunnel/blob/v0.4.1/docs/development/WORKSPACE-0.4.1-QA.md) · [Инструкция](https://openm1ke.github.io/Secret-Tunnel/guide.html)

## English

Workspace redesign with five primary desktop sections, grouped advanced pages and an on-demand journal. Neutral light/dark palettes, blue/graphite/warm accents and a new tunnel-and-light identity are shared with Android/TV and iOS. Files and servers are directly accessible on mobile; TV focus handling is improved.

SSH, capture, disconnect blocking and DNS remain independent states. Existing network commands, keys and rules are preserved. Update both the app and server agent to **0.4.1**. Includes macOS universal, Windows x64 setup/portable, Android, Android TV and the Linux agent. iOS is source-only; no public IPA.
