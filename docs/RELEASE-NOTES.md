## Secret Tunnel 0.3.56

Исправлены **SSH-терминал и монитор сервера** на Windows и macOS для существующих SSH-профилей без отдельного отпечатка в настройках. Теперь оба экрана используют уже сохранённые записи `known_hosts`, как основной SSH-туннель, включая промежуточные серверы. Проверка подлинности сервера остаётся строгой; незнакомые и изменившиеся ключи отклоняются.

Если сервер ещё не подтверждён, приложение укажет его имя и предложит проверить соединение в разделе «Серверы». Генерировать новый приватный ключ для этого не нужно. На Android/iOS по-прежнему требуется подтверждённый отпечаток в профиле.

Исправлена изоляция HTML-страницы терминала от CSP основного приложения в упакованной сборке. При ошибке загрузки экрана появляется кнопка повторной загрузки.

Проверены настоящие PTY-сессии и мониторинг на отдельной Ubuntu напрямую и через промежуточный узел. В Windows CI прошли 153 backend-теста и проверки установщика. Полный пользовательский прогон на Windows 10 остаётся отдельной проверкой.

## English

Fix desktop SSH terminal and server monitoring for existing profiles using `known_hosts` without a separately stored fingerprint, including jump hosts. Strict host verification remains enabled; unknown and changed keys are rejected. Mobile profiles still require confirmed fingerprints.

Keep the packaged offline terminal document separate from the application's CSP and allow retrying a failed renderer load. Validated with disposable Ubuntu direct/jump connections. Physical Windows 10 UI validation remains separate.
