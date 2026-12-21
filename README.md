<h1 align="center">
  <img src="site/assets/logo.svg" alt="Логотип" width="42" height="42" align="absmiddle">
  Secret Tunnel
</h1>

<p align="center">
  Выберите приложения, которые будут работать через ваш SSH‑сервер.<br>
  Остальные работают напрямую.
</p>

<p align="center">
  <a href="https://openm1ke.github.io/Secret-Tunnel/releases.html"><strong>Скачать</strong></a>&nbsp;&nbsp;&nbsp;<a href="https://openm1ke.github.io/Secret-Tunnel/">Сайт</a>&nbsp;&nbsp;
  <a href="https://openm1ke.github.io/Secret-Tunnel/knowledge.html">База&nbsp;знаний</a>&nbsp;&nbsp;&nbsp;<a href="README.en.md" lang="en">English</a>
</p>

<p align="center">
  <a href="https://openm1ke.github.io/Secret-Tunnel/#features">
    <picture>
      <source media="(prefers-color-scheme: dark)" srcset="docs/readme/overview-dark.webp">
      <img width="100%" src="docs/readme/overview-light.webp" alt="Secret Tunnel на компьютере и Android. На экране «Обзор» видны маршрут, скорость и время подключения">
    </picture>
  </a>
</p>

<p align="center">
  <a href="https://openm1ke.github.io/Secret-Tunnel/knowledge.html#windows">Windows</a>&nbsp;&nbsp;&nbsp;<a href="https://openm1ke.github.io/Secret-Tunnel/knowledge.html#macos">macOS</a>&nbsp;&nbsp;
  <a href="https://openm1ke.github.io/Secret-Tunnel/guide.html#android">Android</a>&nbsp;&nbsp;&nbsp;<a href="https://openm1ke.github.io/Secret-Tunnel/guide.html#android-tv">Android&nbsp;TV</a>
</p>

## Первое подключение

Вам понадобится **свой сервер с Linux x86_64 и доступом по SSH**. Регистрироваться в Secret Tunnel не нужно. Если сервера ещё нет, [сравните тарифы и задержку](https://openm1ke.github.io/Secret-Tunnel/knowledge.html#hosting-catalog) в приложении.

1. **[Скачайте приложение](https://openm1ke.github.io/Secret-Tunnel/releases.html)** для своего устройства. На Windows для перехвата нужны права администратора, на Mac — [расширение ProxyBridge](https://openm1ke.github.io/Secret-Tunnel/knowledge.html#macos). Для телефона и телевизора есть отдельные APK.
2. **[Добавьте сервер](https://openm1ke.github.io/Secret-Tunnel/guide.html#quick-start).** На компьютере откройте «Серверы» → «Мастер настройки». На телефоне нажмите «Настроить подключение». Укажите адрес и способ входа, сверьте [отпечаток ключа](https://openm1ke.github.io/Secret-Tunnel/knowledge.html#host-key) с данными хостера и установите агент через мастер.
3. **Выберите приложения и подключитесь.**
   - На компьютере нажмите «Старт» в «Обзоре». Откройте «Приложения», отметьте программы и нажмите «Включить перехват». Перезапустите выбранные программы.
   - На Android сначала отметьте приложения, затем нажмите «Подключить» и подтвердите запрос на VPN.

Уже настроили сервер на другом устройстве? [Перенесите профиль](https://openm1ke.github.io/Secret-Tunnel/knowledge.html#profile-transfer) через QR-код, ссылку или файл `.stprofile`. Код для расшифровки передайте отдельно.

## Что можно делать

- **[Настроить маршрут](https://openm1ke.github.io/Secret-Tunnel/knowledge.html#servers).** Подключайтесь к одному серверу или соберите цепочку. Для восстановления связи можно выбрать резервный маршрут.
- **[Хранить файлы на сервере](https://openm1ke.github.io/Secret-Tunnel/knowledge.html#desktop-files).** В Drive можно отправить папку целиком, приостановить очередь и продолжить передачу позже.
- **[Следить за сервером](https://openm1ke.github.io/Secret-Tunnel/knowledge.html#ssh-terminal).** В мониторе видны загрузка процессора, расход памяти и свободное место на диске. Для команд откройте встроенный SSH-терминал.
- **[Проверить соединение](https://openm1ke.github.io/Secret-Tunnel/knowledge.html#diagnostics).** Посмотрите, какие программы передают данные, измерьте скорость и проверьте TCP, UDP, DNS и IPv6 через прокси.

<p align="center">
  <a href="https://openm1ke.github.io/Secret-Tunnel/knowledge.html#applications">
    <picture>
      <source media="(prefers-color-scheme: dark)" srcset="site/assets/screens/desktop-applications-dark.webp">
      <img width="49%" src="site/assets/screens/desktop-apps.png" alt="Выбор приложений для туннеля на компьютере">
    </picture>
  </a>
  <a href="https://openm1ke.github.io/Secret-Tunnel/knowledge.html#desktop-files">
    <picture>
      <source media="(prefers-color-scheme: dark)" srcset="site/assets/screens/desktop-files-dark.webp">
      <img width="49%" src="site/assets/screens/desktop-files-light.webp" alt="Папки и файлы на сервере в Drive">
    </picture>
  </a>
</p>

<details>
<summary><strong>Android и Android TV</strong> · Первый запуск, выбор приложений и управление с пульта</summary>

<p align="center">
  <img width="31%" src="site/assets/screens/android-start.webp" alt="Выбор между мастером подключения и импортом профиля на Android">
  <img width="31%" src="site/assets/screens/android-apps.png" alt="Поиск и выбор приложений на Android">
  <img width="31%" src="site/assets/screens/android-settings.png" alt="Темы и акцентные цвета на Android">
</p>

На телевизоре перемещайтесь стрелками пульта и подтверждайте выбор кнопкой OK. Готовый профиль можно [импортировать с флешки](https://openm1ke.github.io/Secret-Tunnel/knowledge.html#android-tv).

![Главный экран Android TV на эмуляторе с боковым меню и выделенным пунктом «Обзор»](site/assets/screens/android-tv-home.webp)

</details>

## Как работает туннель

Встроенный SSH-клиент передаёт TCP и UDP по зашифрованному каналу до вашего сервера. В цепочке [агент](https://openm1ke.github.io/Secret-Tunnel/knowledge.html#agent) нужен только на последнем сервере. **Обновляйте приложение и агент до одной версии.** На компьютере также доступен [локальный SOCKS5-прокси](https://openm1ke.github.io/Secret-Tunnel/knowledge.html#proxy).

Свет в туннеле означает, что SSH подключён. В «Обзоре» отдельно показаны перехват приложений, блокировка при обрыве и DNS. На Mac системные DNS-запросы могут идти напрямую. На Android блокировка действует, пока система поддерживает VPN.

<details>
<summary><strong>Ключи, DNS и обновления</strong></summary>

- SSH шифрует соединение до сервера выхода. Защита дальнейшего пути зависит от протокола приложения, например HTTPS.
- Встроенный клиент поддерживает [SSH-ключи с парольной фразой](https://openm1ke.github.io/Secret-Tunnel/knowledge.html#keys). На компьютере фразу можно сохранить в системном хранилище. На Android приложение защищает импортированные ключи с помощью Android Keystore.
- [DNS over TLS](https://openm1ke.github.io/Secret-Tunnel/knowledge.html#dns-tls) шифрует запросы от агента до резолвера. Браузер со своим защищённым DNS может использовать другой маршрут.
- Для приложений и агента [проверяется подпись списка контрольных сумм](docs/SIGNED-UPDATES-2026-11-30.md). Установщик Windows пока без Authenticode, сборка macOS без нотариализации Apple.

</details>

## Помощь

В [базе знаний](https://openm1ke.github.io/Secret-Tunnel/knowledge.html) можно искать по теме или коду ошибки из журнала, например [`AGENT_MISSING`](https://openm1ke.github.io/Secret-Tunnel/knowledge.html?q=AGENT_MISSING).

[Пошаговая установка](https://openm1ke.github.io/Secret-Tunnel/guide.html) · [Частые ошибки](https://openm1ke.github.io/Secret-Tunnel/knowledge.html#troubleshooting) · [Обновление агента](https://openm1ke.github.io/Secret-Tunnel/knowledge.html#agent) · [Настройка с ИИ](docs/SETUP-FOR-AI.md)

## Разработка

Десктопное приложение использует React, TypeScript и Tauri 2. Android и Android TV написаны на Kotlin. Все клиенты используют [общее ядро на Rust](tunnel-core/) и [серверный агент](udp-agent/). Клиент для [iOS](ios/) пока доступен только в исходном коде.

[Сборка из исходников](docs/development/BUILDING.md) · [Карта проекта](docs/development/README.md) · [Как внести изменения](CONTRIBUTING.md) · [Инструкции для агентов](AGENTS.md)

[Релизы](https://github.com/openm1ke/Secret-Tunnel/releases/latest) · [История изменений](CHANGELOG.md) · [Безопасность](SECURITY.md) · [Лицензия MIT](LICENSE)
