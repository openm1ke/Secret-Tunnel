## Secret Tunnel 0.3.50

На Windows x64 откройте «Приложения → Режим перехвата» и выберите нужный режим.

- **Все приложения (WinDivert)** направляет новые TCP/UDP-соединения и системный DNS через SSH. Список приложений можно оставить пустым.
- **Весь интернет (TUN)** создаёт виртуальный адаптер Wintun, устанавливает маршруты IPv4 и IPv6 и передаёт TCP/UDP через основной SSH. Для запуска укажите IP первого SSH-узла и отключите резервный маршрут.
- **Выбранные приложения** подхватывает дочерние процессы при их новых соединениях, в том числе если они запущены после включения перехвата. Для установленных версий Discord обновлятор добавляется по его точному пути.

На Windows 11 в Parallels проверили выбор маршрута для сокетов нового дочернего процесса, передачу TCP, UDP и DNS от Wintun к локальному SOCKS и восстановление исходного маршрута после остановки. Пакетный прогон WinDivert и проверка обоих режимов через реальный SSH на Windows 10 ещё открыты. [Инструкция для Windows](https://github.com/openm1ke/Secret-Tunnel/blob/v0.3.50/docs/WINDOWS-RELEASE.md)

## English

On Windows x64, choose an interception mode under Applications.

- **All apps (WinDivert)** sends new TCP/UDP connections and system DNS through SSH. It works with an empty app selection.
- **All internet traffic (TUN)** uses a Wintun adapter to route IPv4 and IPv6 internet traffic. TCP and UDP use the main SSH session. Configure an IP address for the first hop and disable the backup route for TUN mode.
- **Selected apps** handles new connections from child processes started after interception begins. For installed Discord editions, the app includes the updater by its installation path.

Windows 11 testing in Parallels verified child socket routing, TCP/UDP/DNS from Wintun to a local SOCKS endpoint, and route cleanup on Stop. Physical Windows 10 capture and live SSH tests for both new modes remain open. [Windows setup](https://github.com/openm1ke/Secret-Tunnel/blob/v0.3.50/docs/WINDOWS-RELEASE.md)
