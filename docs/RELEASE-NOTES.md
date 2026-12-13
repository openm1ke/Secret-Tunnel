## Secret Tunnel 0.3.55

Добавлены **SSH-терминал и монитор сервера** на компьютере и в мобильных исходниках приложения. На Android оба экрана находятся в разделе **«Ещё»**.

**Терминал** открывает отдельное SSH-соединение по сохранённому профилю, в том числе через промежуточный сервер. Работают интерактивная оболочка, стрелки, Tab, Ctrl+C, top, UTF-8 и изменение размера. Агент Secret Tunnel для терминала не нужен. Сначала проверьте и сохраните ключ SSH-хоста каждого узла и при необходимости разблокируйте приватный ключ.

Ввод и вывод не сохраняются в журнал приложения. Многострочная вставка требует подтверждения. При обрыве команды не повторяются автоматически. На мобильных уход в фон закрывает терминал: для длительных задач используйте tmux на сервере. Сама серверная оболочка может сохранять history.

**Монитор сервера** показывает CPU, RAM/swap, место и inode, сетевую нагрузку, состояние SSH, агента и fail2ban. Проверка доступных обновлений запускается отдельно и использует локальный кэш пакетов. Монитор не устанавливает пакеты и не меняет службы; недоступные проверки отмечены явно.

**Исправлена загрузка файлов на desktop** для профилей, которые проверяют SSH-хост через known_hosts без отдельного сохранённого отпечатка. Ранее после выбора одного или нескольких файлов новая очередь могла сразу показать общую ошибку. Теперь очередь сохраняет ту же проверенную SSH-маршрутизацию, что и обычный Drive; проверка ключа хоста не отключается.

Проверено на отдельной Ubuntu напрямую и через промежуточный SSH-узел, в настоящем macOS GUI, Android Emulator и iPad Simulator. Пройдены 165 desktop-тестов, 96 тестов общего ядра, браузерные регрессии, Android JNI/WebView и два iOS XCTest. Реальный Windows 10 GUI и физические мобильные устройства требуют дополнительного пользовательского прогона. iOS остаётся в исходниках и не входит в публичные релизные активы.

[Терминал: настройка и ограничения](https://github.com/openm1ke/Secret-Tunnel/blob/v0.3.55/docs/SSH-TERMINAL.md) · [Результаты QA](https://github.com/openm1ke/Secret-Tunnel/blob/v0.3.55/docs/SSH-TERMINAL-QA-2026-12-14.md)

## English

**Interactive SSH terminal and read-only server monitoring** are available on desktop and in the mobile clients. Android: **More → SSH terminal / Server monitor**.

The terminal opens a separate pinned SSH connection using a saved profile, including jump hosts. It supports a real PTY shell, UTF-8, ANSI, resize, arrows, Tab, Ctrl+C and interactive programs such as top. No Secret Tunnel server agent is required. Verify every SSH host key and unlock the private key first when needed.

Terminal input and output are not stored in app logs. Multiline paste requires confirmation; commands are never replayed automatically after disconnects. Mobile backgrounding closes the shell; use server-side tmux for persistent work. The server shell may maintain its own history.

The monitor reports CPU, memory, swap, disk/inodes, network activity and service status. Package checks are separate and only read the existing local cache. No automatic package installation or service changes.

Validated against disposable Ubuntu over direct and jump routes, native macOS, Android Emulator and iPad Simulator. Physical Windows 10 GUI and mobile-device checks remain recommended. No public iOS IPA is included.

Desktop uploads also retain known_hosts trust for profiles without a separately stored host pin. This fixes the generic error after selecting one or several files without disabling host verification. Verified by uploading and downloading exact file bytes and rejecting a changed server key.
