## Secret Tunnel 0.4.2

Компактнее экраны рабочего пространства: редактор серверов с короткими полями порта/ID, сведения о сеансе в карточке подключения, настройки в две колонки и сгруппированная диагностика. На узком окне элементы переходят на новые строки.

Выбор приложений и доступных параметров блокировки сохраняется автоматически. Результат применения и повтор при ошибке видны над списком; черновики DNS и других настроек не применяются попутно. «Голос · UDP» — короткая подпись выбора второго SSH.

Для Drive на другом ПК добавлен импорт исходного зашифрованного профиля. Оригинальный SSH-ключ конечного сервера переносится существующим защищённым способом, маршрут через промежуточный сервер текущего ПК сохраняется, активный туннель не переключается. Существующие файлы и ключ Drive не заменяются.

Очередь отправки в мобильный Drive сохраняется и восстанавливается после обрыва SSH и перезапуска приложения. На Android передачей управляет отдельная служба с уведомлением и паузой. На iOS используется фоновое время, предоставленное системой; непрерывная многочасовая передача не гарантируется. После принудительного закрытия продолжение требует нового запуска приложения.

Обновлены оформление сайта, справка и демонстрационные снимки. Обновляйте приложение и агент вместе до **0.4.2**.

Проверено после объединения: UI/browser, 171 Rust-тест desktop, 98 тестов общего ядра, свежие Android/TV APK для трёх ABI и iOS Simulator (14 XCTest PASS, 12 SKIP). Нативный macOS smoke прошёл три раза подряд после синхронизации теста с перезагрузкой WebView. Ранее в отдельных ветках: 171 Rust-тест desktop, 7 нативных GUI-проверок macOS, 50 вариантов компоновки, browser-регрессии; по 56 Android unit-тестов на flavor и проверки Android/iOS с обрывом SSH и завершением процесса. Загрузка после восстановления проверена по SHA-256 и отсутствию дубликатов на одноразовой Ubuntu. Это не заменяет проверку настоящего Windows Guard, физического Realme/iPad и длительного энергосбережения.

Выпуск: Windows x64 setup/portable, macOS universal DMG/ZIP, Android/TV и Linux-агент. iOS остаётся в исходниках, публичная IPA не выпускается.

## English

More compact, responsive Workspace screens and automatic application selection updates, with visible errors/retry and preservation of unrelated settings drafts. Drive access on another PC can recover through encrypted profile import while retaining the local relay route and the active tunnel.

Android/iOS Drive upload queues persist and recover after SSH interruptions and app restart. Android uses a foreground service; iOS background execution remains subject to system scheduling and time limits. User pauses are retained. Updated website themes, help and screenshots.

Update both apps and server agent to **0.4.2**. Available for Windows x64, universal macOS, Android/TV and Linux agent; no public iOS IPA.
