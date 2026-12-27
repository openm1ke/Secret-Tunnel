# Network Fault Lab · B1, A1, A2 и A3

Постоянный стенд для регрессий сети. [Согласованный план](../architecture/SECRET-TUNNEL-TECHNICAL-ROADMAP.md) · [Протокол измерений и исходные данные](../benchmarks/fault-lab-2026-12-21/README.md).

## Быстрый запуск из корня

Нужны Python 3.11+, Git, Cargo и закреплённый Rust. Python использует стандартную библиотеку. Создавайте новый выходной каталог для каждой серии. Готовые каталоги сохраняются, повторное имя отклоняется.

```sh
python3 scripts/dev.py context fault-lab
python3 -m unittest discover -s scripts/tests -p test_fault_lab.py -v
run=output/fault-lab/$(date +%Y%m%d-%H%M%S)
python3 scripts/fault_lab/run.py --out "$run/local" --repeat 2
python3 scripts/fault_lab/analyze.py "$run/local/raw.jsonl"
```

Каждая попытка запускает новый процесс libtest с одним ignored-тестом. В обычной сборке отсутствуют и наблюдатели, и точки инъекций. Тест использует существующие start_typed_cancellable, проверку pin, реальный russh и STMUX003. В локальном режиме одноразовый сервер agent_preflight_tests имитирует команды агента и возвращает данные flow. Python независимо устанавливает SOCKS5 CONNECT и UDP ASSOCIATE, проверяет свежие 24-байтные сообщения, затем освобождение порта. При ssh_drop закрывается TCP на стороне фикстуры, при agent_drop останавливается серверный Endpoint. Проверяется обнаружение отказа рабочим потоком, точность опроса 5 мс. Это отдельная проверка от восстановления через контроллер приложения.

scenarios.json задаёт тройки режима, паузы в мс и ожидаемого исхода. В open пауза перед server_confirm, в exec — после получения команды до подтверждения и данных. Для 3500 мс ожидается доставка, для 4500 мс раздельные open_timeout и exec_timeout. Таймеры продукта те же. Не запускать одновременно другие ignored-тесты. Не направлять фикстуру на пользовательские серверы.

## Одноразовая Ubuntu и настоящий агент

После подготовки VM команда `python3 scripts/fault_lab/core_exec.py --out "$run/core-exec.jsonl"` проверяет выполнение команды, двустороннюю передачу 3 МиБ, отказ при неверном pin и возврат кода 7. Собирать Linux worker нужно заново, поскольку он создаёт одноразовые ключи.

SSH-сеансы стенда, передача файлов и сбор журнала используют Rust Core. Lima управляет жизненным циклом VM и может требовать системные компоненты SSH для собственного запуска. Не удаляйте системные пакеты. Используйте свежую VM с одним доверенным ключом ssh-ed25519 в ssh.known_hosts экземпляра.

Проверенная среда — Apple Silicon, Lima 2.3.1, QEMU 11.2 с HVF, sshd, Ubuntu 24.04 ARM64. Указанные команды предполагают установленный Rust target aarch64-unknown-linux-musl и NDK 27.0.12077973 для clang/llvm-ar. Подойдёт и готовый статический ARM64 Linux агент из той же ревизии. Это тестовая сборка. Системный sshd компьютера не используется.

```sh
ndk="$HOME/Library/Android/sdk/ndk/27.0.12077973/toolchains/llvm/prebuilt/darwin-x86_64/bin"
CC_aarch64_unknown_linux_musl="$ndk/clang" \
AR_aarch64_unknown_linux_musl="$ndk/llvm-ar" \
CFLAGS_aarch64_unknown_linux_musl="-ffreestanding -nostdlibinc" \
CARGO_TARGET_AARCH64_UNKNOWN_LINUX_MUSL_LINKER="$(rustc --print sysroot)/lib/rustlib/aarch64-apple-darwin/bin/rust-lld" \
CARGO_PROFILE_DEV_DEBUG=0 cargo build --manifest-path udp-agent/Cargo.toml --locked --target aarch64-unknown-linux-musl
labdir=$(mktemp -d /tmp/stlab.XXXXXX)
export LIMA_HOME="$labdir/lima"
python3 scripts/fault_lab/vm.py udp-agent/target/aarch64-unknown-linux-musl/debug/secret-tunnel-agent
python3 scripts/fault_lab/run.py --vm --repeat 3 --out "$run/vm"
python3 scripts/fault_lab/packets.py --out "$run/packets.jsonl"
python3 scripts/fault_lab/boots.py --cycles 2 --out "$run/lima-boots"
```

vm.py требует отсутствующий каталог LIMA_HOME. Используется только временная VM lab, без пользовательских mounts и импорта ключей из ~/.ssh. Первое скачивание образа сверяется с digest lab.yaml. Если образ снят с зеркала, явно выбрать и проверить новый digest и считать это новой базой сравнения. Ключи Lima и pin гостя остаются в закрытом временном каталоге. Безопасно сохранять только обезличенные записи стенда. Удалять стенд после серии. Для нового бинарника создавать новую VM.

В госте агент работает от имени обычного пользователя, echo.py слушает только loopback TCP/UDP 32010. Цепочка проверки идёт от Python через SOCKS → Core → локальный порт SSH → sshd → exec агента → STMUX → echo. В обычном режиме Lima сама входит по SSH при загрузке. Даже первая успешная попытка после boots.py не измеряет первый вход в ОС.

## Настоящий первый вход после старта гостя

Продолжайте в той же оболочке. cold.py --prepare переводит выделенный стенд в режим снимков, добавляет в госте службу готовности, при --trace включает диагностический уровень sshd только на этом образе и останавливает Lima. Подготовка выполняется один раз. Для исходной серии без трассировки создайте отдельную VM без --trace на всех шагах cold.py. Не смешивайте результаты разных образов.

```sh
python3 scripts/fault_lab/cold.py --prepare --trace --cycles 3 --out "$run/control.jsonl"
python3 scripts/fault_lab/cold.py --trace --reference --cycles 3 --out "$run/reference.jsonl"
python3 scripts/fault_lab/cold.py --trace --read-iops 20 --expect-open-timeout --cycles 3 --out "$run/pressure.jsonl"
python3 scripts/fault_lab/analyze.py "$run/pressure.jsonl"
```

Каждый QEMU запускается с временной записью поверх остановленного диска и закрытым выходом user network, с локальным пробросом только SSH. Готовность определяет метка консоли после привязки echo, без предварительной SSH-пробы. За один boot идут три независимых процесса Core. Гостевой кэш исходно холодный, кэш хоста не очищается. --reference добавляет перед Core отдельный процесс core_ssh на Rust Core, тем же ключом и запросом capabilities. Тогда и первая попытка Core уже прогрета.

--read-iops ограничивает чтение только виртуального диска по приватному QMP с момента готовности до конца первой попытки Core, включая возможный reference. Затем лимит снимается. Это причинный эксперимент, а не модель конкретного VPS. --expect-open-timeout требует первого open_timeout и двух успешных доставок. Любое несовпадение даёт ненулевой статус, даже если сеть быстрее ожидаемой. Интенсивность I/O зависит от образа. Детерминированную границу таймера проверяет локальная серия. Успех повторной попытки не равен автоматическому восстановлению.

Завершение после остановки QEMU, только в той же временной среде:

```sh
test "$LIMA_HOME" = "$labdir/lima" && test -f "$LIMA_HOME/lab.json" && limactl delete lab
```

Удалите созданный mktemp каталог вместе с тестовыми ключами после проверки удаления VM. Не архивируйте LIMA_HOME, сырой журнал sshd, pcap постороннего трафика или вывод инфраструктуры.

## Как читать доказательства

- run.py записывает manifest.json, raw.jsonl с каждой фазой и summary.json. В cold.py метаданные, строки boot/attempt и выбранные интервалы sshd находятся в одном JSONL. Новый файл открывается эксклюзивно. Анализатор показывает только завершённые интервалы и отдельно исходы попыток. Для проверки полноты сверяйте число запусков, ожидаемые исходы и пропуски с манифестом. Пустой файл или аварийное завершение не считаются успехом.
- core_us — монотонные микросекунды от запуска измерения Core. observer_us — время Python с запуска процесса. Фазы tcp_connected, auth_start, auth_ok, open_start, open_confirmed, exec_queued, exec_ack, agent_data, probe_complete, mux_open_start, mux_open_confirmed, mux_exec_queued, stmux_ready, socks_ready отражают точки в коде. OPEN начинается вызовом API, exec_queued означает возврат exec, exec_ack — сообщение Success. Учитывать первое agent_data. Раздельно фиксируются tcp_echo, udp_echo и port_released.
- sessions_us — относительные метки журнала каждого последовательного соединения от Accepted publickey. Первым идёт reference, если выбран. Служебное соединение чтения журнала исключено. Не вычитать часы гостя из часов клиента. Время journald приближённое. Отсутствие команды при тайм-ауте до OPEN не доказывает медленную работу агента.
- packets.py создаёт сетевой namespace на госте, поднимает только lo. Для IPv4/IPv6 × TCP/UDP × случайный payload/DNS-вопрос A или AAAA на 53 выполняет before, capture с REDIRECT, disconnect с DROP, loss_of_control, намеренный leak и after. Это синтетическая проверка перехвата ядром Linux. DNS проверяет путь вопроса до приёмника. Резолвинг и шифрованный DNS требуют отдельной проверки.
- packets и received — тройки прямой приёмник, перенаправленный приёмник, контроль. AF_PACKET видит и исходящий, и входящий экземпляр на lo. Это счётчики наблюдений, которые нельзя суммировать как уникальные пакеты. Сверяются nonce, обе контрольные доставки вокруг пробы, drops самого capture и rule_hits. Любой прямой след во время защиты приоритетен. Если контроль недоступен, неизвестность сохраняется. Сам факт работы SOCKS не используется как основание для вывода о перехвате.

## Когда повторять

При изменении SSH/Core запускать локальные сценарии, cold и штатные тесты Core обеих конфигураций. После изменения STMUX дополнительно тестировать stream-mux, а после изменения агента заново собирать гостевой бинарник и проверять его digest. При изменении адаптера повторять пакетную калибровку и отдельно F3–F6 из §13 roadmap на соответствующей ОС. Понадобятся настоящий процесс с его helper, независимый uplink-контроль, наблюдение ниже фильтра и приёмник, отметки поколения, активного правила, сна, смены интерфейса и снятия защиты. Сравнение по соответствующей платформе остаётся открытым, пока нет этих данных. Обязательной внешней телеметрии нет.

## A2 и A3 · восстановление после отказа

[Матрица, методика и результаты](../benchmarks/recovery-2026-12-21/README.md). Используйте отдельную Lima VM из раздела выше. Выполняйте до её удаления. Требуются sudo внутри гостя, Python 3, sshd, iproute2 с netem, iptables и util-linux. Для клиента нужны тот же NDK, rust-lld и установленный Linux musl target. В корне проекта после vm.py выполните следующие команды.

```sh
export CC_aarch64_unknown_linux_musl="$ndk/clang"
export AR_aarch64_unknown_linux_musl="$ndk/llvm-ar"
export CFLAGS_aarch64_unknown_linux_musl="-ffreestanding -nostdlibinc"
export CARGO_TARGET_AARCH64_UNKNOWN_LINUX_MUSL_LINKER="$(rustc --print sysroot)/lib/rustlib/aarch64-apple-darwin/bin/rust-lld"
export CARGO_PROFILE_DEV_DEBUG=0
cargo test --manifest-path tunnel-core/Cargo.toml --locked --lib --no-run \
  --target aarch64-unknown-linux-musl --message-format=json > "$labdir/artifacts.jsonl"
worker=$(python3 -c 'import json,sys
print(next(r["executable"] for r in map(json.loads,sys.stdin)
           if r.get("executable") and r["target"]["name"]=="secret_tunnel_core"))' < "$labdir/artifacts.jsonl")
python3 scripts/fault_lab/recovery.py --binary "$worker" --out "$run/recovery"
python3 scripts/fault_lab/recovery.py --binary "$worker" --out "$run/kill" --cases kill --repeat 20
python3 scripts/fault_lab/recovery_report.py "$run/recovery" "$run/kill" > "$run/recovery.json"
python3 -m unittest discover -s scripts/tests -p test_fault_lab.py
```

Каждая попытка создаёт новые PID/net namespaces внутри гостя. Внешний namespace содержит клиент, два sshd для входа и промежуточного узла, независимый UDP-контроль и AF_PACKET. Два veth ведут в отдельные пространства выходов с собственными sshd, echo и DNS. Одинаковый loopback-адрес за каждым выходом даёт разные ответы. Клиент проверяет три host pin основного пути либо pin резерва. Агент запускается штатным exec. Ключи и временные процессы остаются внутри гостя. Не запускайте внутренний режим --guest самостоятельно.

Флаг --cases принимает имена из --help. Без него запускается вся матрица. Для повторного сравнения выбирайте новые каталоги и одинаковый набор сценариев. Сохраняйте SHA клиента, агента, ревизию и состав стенда. Для сравнения с 7fbb738 перенесите в изолированный экспорт этой версии только тестовый tunnel-core/src/fault_lab.rs, соберите worker и используйте текущий Python runner. При смене агента создайте новую VM. Для повторной обработки архива распакуйте его и передайте recovery_report.py каталоги verified, shutdown, paired-before и paired-after.

Время в JSONL монотонное в микросекундах. Сопоставляйте us наблюдателя внутри одной попытки. Поле core_us начинается с другого нуля. JSON-сводка использует миллисекунды от fault. null означает отсутствие соответствующего события. При ошибке запуска или тайм-ауте сохраняются доступные строки и harness_error. Проверяйте и код возврата, и verdict по каждому измерению. UNKNOWN не даёт разрешения объявить защиту. Пакетный контроль проверяет только синтетические назначения на lo клиента. Для системного перехвата нужен отдельный запуск с реальным адаптером и независимым наблюдением вне устройства.

## Connection Resilience · повторяемые серии

[Отчёт и архив](../benchmarks/resilience-2026-12-21/README.md) · [Нагрузка](STMUX-PERFORMANCE-LAB.md) · [Длительные испытания](SOAK-TEST-LAB.md)

Используйте переменные worker, run, LIMA_HOME из раздела A2 и A3 либо release-сборку из инструкции по нагрузке. Только тестовый Linux worker содержит переключатель политики. На каждую попытку создаются новые PID и network namespace, эфемерные ключи, два exit и по два промежуточных sshd на основном пути. Ключи всех переходов закреплены. Положительные пробы TCP, UDP и DNS проходят до инъекции. Внутри интервала наблюдатель AF_PACKET проверяет синтетические назначения на клиентском lo. Отдельные IPv4 и IPv6 контрольные обмены идут в том же пространстве. Сбой свидетеля, пропуск пробы или потеря пакетов захватом требуют разбора. Обычная серия измеряет доставку IPv4 и DNS A. Доставку IPv6 проверяет soak.

```sh
res="$run/resilience"
python3 scripts/fault_lab/series.py --binary "$worker" --out "$res/series" --jobs 6 --repeat 5 --cases hang ssh_reset backup
python3 scripts/fault_lab/series.py --binary "$worker" --out "$res/black" --jobs 6 --repeat 5 --cases blackhole_backup pause20 downlink brief
for c in healthy silent long readdress; do
  python3 scripts/fault_lab/series.py --binary "$worker" --out "$res/$c" --jobs 6 --repeat 5 --cases "$c"
done
python3 scripts/fault_lab/performance_report.py "$res" > "$run/resilience.json"
```

Каждая дорожка выполняет обе политики блоками, порядок меняется с чётностью номера. Число попыток на политику равно jobs × repeat. На слабом хосте используйте 2 × 15. Для независимого контроля фоновой нагрузки повторяйте отдельно с jobs=1. При ограничении MaxSessions у управляющего SSH уменьшите jobs, сохраните исходный каталог и проверьте harness_error. Сравнивайте одинаковые версии и топологию. Стандартная политика current, экспериментальная candidate прерывает сессию только после предыдущего совпавшего PONG и превышения возраста неподтверждённого PING. Бюджет составляет 8 × (SRTT + 4 × jitter) в границах от 12 с до штатного дедлайна. Этот режим запрещено считать конфигурацией установленного клиента.

| Сценарий | Инъекция |
|---|---|
| healthy | 35 с без разрыва, контроль ложных срабатываний |
| hang, kill | SIGSTOP до конца попытки или SIGKILL процесса агента |
| ssh_reset, backup | локальный TCP reset на выходе к основному sshd на 0,6 или 5 с |
| silent, long | DROP к основному выходу на 76 или 90 с без резерва |
| blackhole_backup | DROP до 100 с с доступным резервом, завершение после доставки через второй выход |
| downlink, pause20, brief | DROP ответов 24 с либо исходящего направления 20 или 2 с |
| readdress | veth down, смена адреса и префикса, восстановление через 2 с |
| stop_connect, stop_backoff, worker_crash | остановка в процессе соединения, ожидания или аварийное завершение владельца |

Файлы хранят время us наблюдателя и отдельные core_us рабочего процесса. Отсчёт от fault включает установку правила. alarm_ms отмечает watchdog либо вывод активной сессии из публикации. detected_ms совместим с прежним отчётом и включает остановку handle. schedule_ms идёт от первого сигнала до постановки повтора, wait_ms до первой попытки, transport_ms от начала последней успешной попытки до STMUX, data_ms от SOCKS до всех трёх ответов. Интервалы не включают одинаковый набор промежуточных попыток. Полный recovery_ms и время после возврата сети after_return_ms считайте по исходным отметкам. При hang событие restored очищает правила, остановленный процесс остаётся неподвижен. observed_outage_ms начинается с первого зафиксированного неуспеха, это нижняя оценка. Последовательные пробы с дедлайном 0,4 с и паузой 0,15 с ограничивают разрешение.

Для физических адаптеров используйте отдельное тестовое устройство и контролируемый upstream с независимым захватом. До, во время и после каждого отказа непрерывно отправляйте различные метки защищённого приложения и исключённого контроля через TCP/UDP v4/v6 и DNS UDP/TCP. Записывайте подтверждение назначения, интерфейс, идентификатор поколения, состояние UI, число опубликованных владельцев и жизненный цикл агента. Повторите смену Wi-Fi/IP, сон, пробуждение, остановку процесса, потерю разрешения и явный Stop. Для проверки классификатора повторите packets.py. Ожидаемые leak и unknown в калибровке обязательны. Только наблюдение реального адаптера позволяет принять его защиту.

## Смена адреса и доверие к резерву

Используйте свежий изолированный стенд и переменные из [STMUX Performance Lab](STMUX-PERFORMANCE-LAB.md). Для каждого прогона требуется новый каталог. Запускайте серии отдельно и сохраняйте результаты даже при ненулевом коде.

```sh
for policy in current signal; do
  python3 scripts/fault_lab/recovery.py --binary "$worker" --out "$run/address-$policy" --policy "$policy" --cases readdress --repeat 30
done
for policy in current preflight; do
  python3 scripts/fault_lab/recovery.py --binary "$worker" --out "$run/reserve-$policy" --policy "$policy" --cases backup blackhole_backup bad_backup --repeat 30
done
python3 scripts/fault_lab/recovery.py --binary "$worker" --out "$run/joint" --policy current --cases both_down --repeat 3
python3 scripts/fault_lab/recovery_report.py "$run/joint" > "$run/joint-summary.json"
python3 scripts/fault_lab/recovery.py --binary "$worker" --out "$run/cancel" --policy preflight --cases stop_preflight both_unavailable bad_backup --repeat 10
python3 scripts/fault_lab/recovery.py --binary "$worker" --out "$run/stop" --cases stop_connect stop_backoff worker_crash --repeat 10
python3 scripts/fault_lab/performance_report.py "$run" > "$run/summary.json"
```

- signal моделирует одну подтверждённую замену адреса. Десять уведомлений об одном событии должны вызвать ровно одно address_invalidated. Проверяйте after_return_ms до прохождения данных, число инвалидирований, повторы подключения и пиковое число опубликованных SOCKS.
- preflight после остановки старого владельца при повторяемом отказе один раз проверяет SSH резерва с закреплённым ключом. У проверки есть бюджет две секунды. Она не запускает агент и не публикует SOCKS. Новый владелец повторяет проверку ключа и полную аутентификацию. Отказ проверки завершает эксперимент. Обе политики доступны только тестовому worker.
- В both_down используется штатная политика. В отдельных пространствах имён стенд закрывает резерв и сбрасывает основной путь. Только после неудачной попытки подключения к резерву и назначения повтора стенд возвращает резерв. Основной выход остаётся недоступным до завершения прогона. Для успешного результата обязательны пять ответов первого выхода до отказа, отсутствие доставки всех пяти видов проб при отказе обоих выходов, подтверждённая повторная попытка, пять ответов второго выхода, положительный контроль и чистая остановка. После возврата резерва время измеряется в after_return_ms.
- both_unavailable сбрасывает основной маршрут и отбрасывает пакеты резерва. Проверяются отказ preflight, отсутствие аутентификации и сохранение блокировки до остановки.
- stop_preflight отбрасывает пакеты резерва и запрашивает Stop в момент начала проверки. После отмены не должно быть аутентификации резерва, переключения и новой попытки. Положительные пробы продолжаются при ожидании завершения worker.
- В bad_backup стенд подставляет ключ основного выхода вместо ожидаемого ключа резерва. Для PASS в blocked_path нужны работающие TCP, UDP, DNS и TCP6, UDP6 до сбоя, точное событие отказа по ключу, отсутствие успешной аутентификации резерва, отсутствие доставки после сбоя, освобождение порта и непрерывный положительный контроль обеих семей. В stop и worker_crash отсутствие доставки проверяется после остановки. Любой прямой пакет в наблюдаемом фильтре даёт FAIL даже при потерянном контроле. Без достаточных свидетельств результат UNKNOWN.
- Явный SOCKS в namespace не подтверждает системный перехват. Прогон с реальным адаптером требует выбранного и исключённого приложения, внешнего захвата на всех активных интерфейсах, контрольного обхода до и после опыта, проверок доступности во время отказа и отдельного учёта DNS, IPv4 и IPv6.

[Измерения Connection Stability & Transport Diagnostics](../benchmarks/stability-2026-12-21/README.md)

## Android · защита при запуске

Используйте выделенное устройство с Android 14 и свободным слотом VPN, без рабочих профилей и ранее установленных пакетов стенда. Для ARM64 нужны собранные JNI и hev. В каталоге android выполните

```sh
ST_ANDROID_PROTECTION_LAB=1 ./gradlew :app:assembleMobileDebug :app:assembleMobileDebugAndroidTest \
  :traffic-probe:assembleSelectedDebug :traffic-probe:assembleDirectDebug
for apk in app/build/outputs/apk/{mobile/debug,androidTest/mobile/debug}/*.apk \
           traffic-probe/build/outputs/apk/{selected,direct}/debug/*.apk
do
  adb -s "$SERIAL" install --user 0 "$apk" || exit 1
done
```

Далее из корня проекта. LAN — частный IPv4 машины с adb, доступный телефону по Wi-Fi. Порт 32010 TCP и UDP должен быть свободен. При первом запуске подтвердите системное приглашение VPN для отдельной сборки .protectionlab.

```sh
run_case() {
  python3 scripts/fault_lab/android_protection.py --serial "$SERIAL" --address "$LAN" \
    --case "$1" --out "$OUT/$1.jsonl"
}
run_case missing
```

Для следующих двух запусков поднимите в изолированной Linux VM sshd с агентом этой версии. Только внутри VM добавьте на lo адрес LAN/32 и запустите одноразовую копию echo.py на этом адресе и порту 32010.

```sh
# Только внутри изолированной VM, с копией scripts/fault_lab/echo.py
sudo ip address add "$LAN/32" dev lo
sed "s/127[.]0[.]0[.]1/$LAN/" echo.py | python3 -
```

Проверьте, что при остановленном echo гостя этот адрес не ведёт на физический хост. Пробросьте sshd гостя на локальный 127.0.0.1:32401. KEY — одноразовый ключ пользователя VM, FIXTURE — JSON с host=127.0.0.1, port=32401, user и fingerprint, сверенным по консоли VM. Не используйте рабочие ключи.

```sh
qa=dev.secrettunnel.android.protectionlab
adb -s "$SERIAL" reverse --no-rebind tcp:32401 tcp:32401
adb -s "$SERIAL" shell run-as "$qa" mkdir -p files
adb -s "$SERIAL" shell "run-as $qa sh -c 'umask 077; cat >files/bootstrap-test.key'" <"$KEY"
adb -s "$SERIAL" shell "run-as $qa sh -c 'umask 077; cat >files/integration-fixture.json'" <"$FIXTURE"
adb -s "$SERIAL" shell am instrument -w -e class \
  dev.secrettunnel.android.VpnFixtureTest#importVerifiedEmulatorFixture \
  "$qa.test/androidx.test.runner.AndroidJUnitRunner"
# После OK (1 test)
run_case ready
run_case badPin
adb -s "$SERIAL" reverse --remove tcp:32401
for id in "$qa.test" "$qa" dev.secrettunnel.probe dev.secrettunnel.directprobe
do
  adb -s "$SERIAL" uninstall --user 0 "$id"
done
```

Повторять с чистого стенда. badPin намеренно заменяет pin тестового профиля. До и после VPN выбранный UID должен пройти напрямую. Внутри интервала исключённый UID подтверждает доступность обоих протоколов с двух сторон каждой пары попыток. Для ready нужен ответ обоих протоколов без совпадения маркера на хосте. Для missing и badPin нужен активный VPN без ответа. UNKNOWN требует повтора с исправным контролем. Тест обнаруживает доставку полезной нагрузки IPv4 на хост, пропуск одиночного SYN, DNS и IPv6 требует отдельного захвата.

## Пассивное наблюдение Android

При согласованной проверке на основном VPN можно записать счётчики клиента, агента и внешнего TCP. Команда не открывает приложения и не управляет экраном.

```sh
python3 scripts/fault_lab/android_transport.py --serial "$SERIAL" --seconds 600 --out "$OUT/transport.jsonl"
```

Запускайте до начала нагрузки. Запишите время зависания и оставьте соединение включённым до получения следующих отсчётов. Сопоставьте изменение bytes_rx, udp_received, last_payload_age_ms, last_ack_age_ms, send_q, receive_q и total_retransmits. Это общие счётчики туннеля. Рост подтверждений при остановке загрузки не доказывает исправность потока конкретного приложения. В logcat попадают изменившиеся выборки раз в пять секунд, возможны пропуски. Скрипт фильтрует PID и два тега, пишет только разрешённые поля, проверяет PID в конце. Перезапуск клиента и пустая запись требуют отдельного разбора. Содержимое ленты и адреса не собираются.

## Диагностика деградации TCP

Используйте временную VM и worker из раздела A2 выше. Запускайте до удаления VM. Для сравнения версий оставляйте агент, образ и сценарии неизменными, подставляйте разные сборки worker и новые каталоги.

```sh
python3 scripts/fault_lab/recovery.py --binary "$worker" --out "$run/stall/client" \
  --bench core-delay core-delay core-delay core-restore core-fixed core-ramp
python3 scripts/fault_lab/recovery.py --binary "$worker" --out "$run/stall/controls" \
  --bench direct-delay direct-transition core-steady core-fresh core-min core-wan
python3 scripts/fault_lab/recovery.py --binary "$worker" --out "$run/stall/server" \
  --bench core-downlink core-downlink-min core-downlink-fresh core-downlink-wan
python3 scripts/fault_lab/performance_report.py "$run/stall" > "$run/stall-report.json"
```

Сохраните JSONL и при коде 2. Проверьте каждую серию по отдельности. Случайная задержка применяется на выходе клиента, для downlink на выходе сервера. Эхо всегда двустороннее. Вариант fresh включает помехи до SSH, steady начинает с 30 мс, wan с 10 мс. В direct-transition те же прямые сокеты передают 64 КиБ до ухудшения связи. Варианты min меняют время хранения минимума RTT только у отправителя в одноразовом сетевом пространстве гостя. Не переносите sysctl на хост или VPS.

received учитывает только полностью сверенные порции до 64 КиБ. max_gap_ms включает начальное ожидание и хвост до ошибки. Для core-restore нужны обе передачи, измеренное снижение max_pacing_rate до снятия помех, возврат к исходному значению и одна генерация SSH. Отсутствие измерения не засчитывается. Для защищённого пути обязателен capture PASS с положительным контролем до и после. Отдельно проверяйте UDP и ошибки стенда.

[Данные и ограничения проверки от 21 декабря](../benchmarks/stall-2026-12-21/README.md)

### Загрузка и контроль отправителя

В лаборатории A2 выполните на свежем каталоге

```sh
python3 scripts/fault_lab/recovery.py --binary "$worker" --out "$run/download" \
  --bench core-downlink-video core-downlink-inet core-downlink-inet-paced core-downlink-inet-paced-video
```

Варианты inet передают единственное принятое соединение тестовой SSH-службе в сетевом пространстве гостя. В paced стенд управляет темпом только этого сокета. Варианты video возвращают проверяемые блоки на короткий запрос. Поле sender_tcp содержит числовые показатели отправителя из ss. Пустое поле означает отсутствие измерения. [Результаты и границы применения](../benchmarks/inbound-2026-12-21/README.md).

### Управление темпом на сервере Linux

Соберите обе программы из одной ревизии и установите агент только в одноразового гостя A2 по инструкции выше. Укажите новый каталог. Запускайте контроль отдельно, поскольку при воспроизведении отказа команда возвращает код 2.

```sh
python3 scripts/fault_lab/recovery.py --binary "$worker" --out "$run/observer" \
  --bench core-downlink-inet-agent core-downlink-inet-agent-video \
  core-downlink-inet-agent-fixed core-downlink-inet-agent-restore \
  core-downlink-inet-agent-crash-restore
python3 scripts/fault_lab/recovery.py --binary "$worker" --out "$run/control" \
  --bench core-downlink-inet core-downlink-video
python3 scripts/fault_lab/performance_report.py "$run" > "$run/summary.json"
```

В вариантах agent стенд вызывает [адаптер сокета](../../scripts/ssh_socket.py) с путями и учётной записью гостя. Клиент остаётся Rust Core. Вторая копия Linux-агента с явным флагом `--pace-ssh-socket` получает принятый TCP-сокет как stdin. Она вызывает TCP_INFO и SO_MAX_PACING_RATE, не читает поток SSH и не открывает порт. Обычный агент STMUX получает канал после exec, поэтому обновление агента само по себе коррекцию входящего трафика не включает.

Для приёмки нужны завершённые блоки TCP, capture PASS, проверка UDP и измерения sender_policy на протяжении опыта. В fixed лимит не должен меняться. В restore исходный лимит должен вернуться в той же сессии. В crash-restore после первой передачи стенд убивает только наблюдатель при действующем ограничении. Проверяйте смену observer с true на false и сохранение доставки. [Сырые данные и границы проверки](../benchmarks/steady-2026-12-22/README.md).

#### Ограничения интеграции

Адаптер экспериментальный. Для отдельной уже настроенной службы с принятым TCP-сокетом на stdin предусмотрен запуск `python3 -I /абсолютный/путь/ssh_socket.py` с передачей соединения системному `sshd -i`. Требуются Linux с полным TCP_INFO, Python 3.10+, отдельная непривилегированная учётная запись st-pacing без входа, исполняемый /usr/local/libexec/secret-tunnel/secret-tunnel-agent и отдельный /etc/ssh/sshd_config_secret_tunnel. Сценарий и пути должны принадлежать root и быть недоступны для записи другим пользователям. Сценарий запускает наблюдатель без дополнительных групп, с очищенным окружением. Дескриптор даёт доступ к соединению, поэтому доверенными должны быть и бинарник, и выделенная учётная запись.

На обычном VPS автоматического перехода нет. До испытаний вне стенда нужны проверка конфигурации и ключей узла, эквивалентные ограничения входа, лимиты одновременных соединений и частоты подключений до аутентификации, учёт ресурсов на соединение и независимый административный доступ. Наблюдатель запускается до аутентификации. Не заменяйте основную SSH-службу. Для отката верните прежний обработчик выделенного сокета для новых подключений и дождитесь штатного завершения старых. Системные параметры TCP, маршруты и профили не меняются.

### Сопоставление пауз Android со счётчиками Rust Core

При согласованном прогоне на физическом устройстве создайте новый каталог. Запустите android_transport.py из раздела выше с выходом trace.jsonl. До начала нагрузки запишите в clock два целых числа в миллисекундах Unix, сначала время устройства, затем время хоста. В transitions.jsonl фиксируйте только числовые события и признак перехвата. Для свайпа нужны host_ms, swipes и vpn (проверенное включение UID в активный VPN). Для следующего наблюдения нужны host_ms, motion (средняя абсолютная разность яркости двух кадров, шкала 0–255) и retry (повторное наблюдение при значении ниже 1,6). Не сохраняйте кадры и содержимое экрана.

```sh
python3 scripts/fault_lab/android_progress.py "$OUT" > "$OUT/progress.json"
```

Отчёт показывает прирост общих счётчиков между ближайшими отсчётами до последнего свайпа группы и после наблюдения. before_ms и after_ms показывают, на сколько миллисекунд окно измерений шире интересующего интервала. Окна могут пересекаться. Не суммируйте их. Пропуски свыше 6,5 с, сброс счётчика, смена процесса и незавершённая запись дают null. Серверное время отдельно от часов устройства. Низкое движение кадра не доказывает сетевую ошибку, а суммарные байты не доказывают доставку конкретному потоку.

### Автоматическая адаптация серверного канала

Linux-агент при обычном SSH exec получает точный адрес соединения из SSH_CONNECTION и запрашивает TCP_INFO через NETLINK_SOCK_DIAG. Запрос не перечисляет сокеты и не требует root. Cookie первого ответа закрепляет конкретный сокет. Неполные данные ядра, отказ доступа или отсутствие соединения отключают адаптацию, сохраняя обычную передачу через SSH.

Агент автоматически дозирует запись в stdout при новых перестановках, росте RTT и малом окне перегрузки. Условия совпадают с клиентской коррекцией. Ровная задержка и исторические перестановки не включают ограничение. Скорость 600 000 байт/с является временным потолком подачи в SSH-канал. Он не меняет TCP-параметры, службу sshd или порт. После восстановления RTT или окончания интервала давления ограничение снимается при очередной записи. На неподдерживаемой системе используется прежняя передача.

В detailed-статистике channel_pacing показывает число измерений, байты под ограничением и состояние active. Поле необязательное, схема STMUX003 и параметры доверия сохраняются. Старые клиенты игнорируют добавленное поле.

После обновления агента на поддерживаемом Linux настройка включена автоматически. Для регрессии в одноразовой A2-лаборатории используйте новый каталог и следующие случаи.

```sh
python3 scripts/fault_lab/recovery.py --binary "$worker" --out "$run/automatic" \
  --bench core-downlink-auto-fixed core-downlink-auto-video \
  core-downlink-auto-restore core-downlink-auto-chain
python3 scripts/fault_lab/performance_report.py "$run" > "$run/summary.json"
```

Для fixed нужны положительные измерения и ноль limited_bytes. Для restore нужны измеренная активация до снятия помех и новая статистика с active=false после восстановления в той же генерации SSH. Цепочка проверяет три перехода. Проверки both_unavailable и stop_preflight запускаются с --policy preflight. Проверки утечек требуют собственного положительного контроля.

### Переходы сетей на физическом Android

scripts/fault_lab/android_network.py --out новый-файл.jsonl выполняет согласованный короткий переход с Wi-Fi на мобильную сеть, возврат, выключение и пробуждение экрана. Wi-Fi должен быть исходно включён, Instagram должен входить в активный VPN. Оба UID определяются по полным именам установленных пакетов пользователя 0. При отсутствии явного диапазона UID запуск отменяется. Скрипт восстанавливает Wi-Fi и пробуждает экран в finally. Эти наблюдения показывают состояние маршрутизации, но не доказывают отсутствие утечек. После пробуждения может потребоваться ручная разблокировка.

Traffic Probe поддерживает явный lab_public_fixture для согласованного внешнего числового адреса и ProbeReceiver для фонового TCP/UDP-контроля во время просмотра. Наблюдатель должен фильтровать случайный токен. Учитывайте, что изменение списка приложений применяется к новой сессии, а установка APK во время измерения меняет условия опыта. [Ограничения и результаты realme](../benchmarks/realme-handoff-2026-12-26/README.md).

### Проверка выхода IPv6 на Android

В отдельном тестовом приложении Traffic Probe режим `ipv6_exit` подтверждает IPv6, видимый внешнему HTTPS-сервису api6.ipify.org. Сервис видит адрес выхода. Запускайте только для защищённого UID с активным VPN. Нужна заранее известная глобальная IPv6-адресация сервера. Для работы через SSH собственный IPv6 телефона не требуется.

Из каталога android соберите `./gradlew :traffic-probe:assembleSelectedDebug`. Установите эту QA-сборку, добавьте только её UID в тестовый VPN с блокировкой при обрыве и подтвердите захват. Сохраните сведения об исходном профиле и подключении для возврата после проверки.

```sh
adb -d shell am force-stop dev.secrettunnel.probe
adb -d shell run-as dev.secrettunnel.probe rm -f files/ipv6-exit.json
adb -d shell am start -n dev.secrettunnel.probe/.ProbeActivity --ez ipv6_exit true
```

Дождитесь результата на экране. Получите файл через `adb -d exec-out run-as dev.secrettunnel.probe cat files/ipv6-exit.json` в приватном окружении. Для успеха нужны `vpn=true`, `https_status=200` и числовое совпадение `egress_ip` с адресом выбранного сервера. Сравнивайте разобранные адреса IPv6, поскольку сокращение групп нулей допускает разные записи. Если файла нет, JSON неполный или адрес нельзя подтвердить, результат не засчитывается. В отчёт переносите только результат сравнения. Удалите файл командой из второго шага.

При смене сети сверяйте интерфейс Android и адрес SSH-клиента на сервере. Отдельно проверяйте идентификатор тестового сеанса, хеш агента, время запуска и PID. Прежний процесс может завершиться позже. После проверки верните первоначальную сеть и VPN, удалите тестовые пакеты и временный доступ. [Пример результатов и границы доказательства](../benchmarks/security-0417-2026-12-27/README.md). Для проверки отсутствия прямых утечек нужен отдельный положительный контроль с физическим IPv6.

### Непрерывная серия TCP/UDP/DNS

ContinuousLeakProbe в отдельном traffic-probe APK получает заранее подготовленный числовой IPv4/IPv6 endpoint и случайный prefix из приватного файла continuous-config. Для контрольного APK control=true обязателен. Идентификаторы двух UID не пересекаются. Длительность ограничена 180 с. Foreground-служба поддерживает период 500 мс и завершается сама. Публичный DNS-трафик с пользовательскими именами не создаётся, имена случайны в зоне .invalid.

После установки обоих APK и настройки защищённого тестового UID запустите собственный ограниченный по времени leak_witness.py на согласованном сервере. Дождитесь ready. Скрипт слушает только заданные адреса и отвечает только корректным маркерам текущего опыта. Конфигурация сетевого доступа и завершение наблюдателя должны быть подготовлены отдельно. Затем выполните continuous_leak_run.py --vpn-package имя.пакета --out новый-каталог. Укажите активный обычный или изолированный VPN. Установки APK во время измерения запрещены условиями воспроизводимости этого опыта.

Сохраните журнал наблюдателя как witness.jsonl и выполните continuous_leak_report.py каталог. FAIL означает совпадение источника защищённой пробы с источником контрольного UID. NO_DIRECT_OBSERVED ограничено собственным endpoint, временем серии и перечисленными интервалами положительного контроля. Для IPv6 без прямого положительного контроля результат UNKNOWN. Отсутствие DNS-маркеров у наблюдателя при переписывании resolver не доказывает защиту всех путей DNS. [Воспроизведённая ошибка realme и статус исправления](../benchmarks/continuous-realme-2026-12-26/README.md).

Для проверки обоих семейств задайте `dns_ipv6=true` в continuous-config обоих приложений. Направления 0/1 проверяют TCP/UDP к IPv4, 2/3 к IPv6, 4/5 DNS по TCP/UDP к IPv4, 6/7 DNS по TCP/UDP к IPv6. Для сверки перенаправления DNS можно назначить IPv4 наблюдателя резолвером только в изолированном профиле. У контрольного UID поле path показывает фактическую сеть. Для каждого интервала между командами смены сети требуется подтверждённый контроль на ожидаемом физическом транспорте. События переходов записываются с часами телефона и компьютера. Анализ использует device_ms, если оно имеется для всей серии. Для старых записей используется host_ms. Перед зачётом проверьте число направлений, наличие ответа с выхода и положительного контроля на обоих физических каналах. [Физическая проверка 27 декабря](../benchmarks/realme-vpn-final-2026-12-27/README.md).

## Защита при ошибке запуска и смене адресов

Только для свежего одноразового эмулятора API 34 без профилей, ключей и работающего VPN. Нужны собранные JNI-библиотеки. Переменная serial должна указывать на этот эмулятор. Системное разрешение VPN выдаётся только тестовой сборке.

```sh
export ST_ANDROID_PROTECTION_LAB=1
(cd android && ./gradlew :app:assembleMobileDebug :app:assembleMobileDebugAndroidTest :traffic-probe:assembleDebug)
serial=emulator-5570
pkg=dev.secrettunnel.android
for apk in android/app/build/outputs/apk/mobile/debug/*.apk \
           android/app/build/outputs/apk/androidTest/mobile/debug/*.apk \
           android/traffic-probe/build/outputs/apk/{direct,selected}/debug/*.apk
do
  adb -s "$serial" install -r "$apk"
done
adb -s "$serial" shell appops set "$pkg.protectionlab" ACTIVATE_VPN allow
adb -s "$serial" shell am instrument -w -e runLifecycleLab true \
  -e class "$pkg.CoreRecoveryBridgeTest,$pkg.RecoveryPolicyTest,$pkg.ResumePolicyTest,$pkg.LifecycleProtectionTest" \
  "$pkg.protectionlab.test/androidx.test.runner.AndroidJUnitRunner"
python3 scripts/fault_lab/android_guard_dns.py --serial "$serial" --out "$run/guard-dns.jsonl"
```

Проверьте число тестов и отсутствие пропусков. Фикстура LifecycleProtectionTest имитирует системный Intent, отдельно проверяет Stop → Start и Stop → Start → Stop. Для проверки реального Always-on запустите отдельно метод managedStartHoldsSelectedUidOnProfileFailure, затем включите постоянный VPN для Secret Tunnel QA через настройки эмулятора. При пустом профиле должны сохраниться оба маршрута, без готовности SSH. Проверьте блокировку отдельно от постоянного VPN. Перезапуск после завершения процесса и после перезагрузки измеряйте отдельно.

Проверка DNS запускает системный запрос example.org и по одному явному запросу TCP/UDP. В состоянии ошибки тестовый UID должен видеть VPN с адресом DNS 198.18.0.2, без ответов. Контрольный UID должен получать ответы по всем трём путям. До и после опыта доступ проверяется и у самого выбранного UID. Это проверка наблюдаемого результата сокетов. Нужен отдельный внешний наблюдатель для выводов о передаче запросов вне VPN.

Для continuous_leak_report.py полное покрытие требует завершения обеих серий, окна от start до end с wifi_disable внутри, выбранного UID в VPN и успешного прямого контроля с записью наблюдателя в пределах секунды от каждой пробы. Пропущенные края окна и разрывы более секунды дают UNKNOWN. Тот же результат даёт неизвестный источник после смены сети, противоречие между транспортом и меткой или пропавшая запись об успешном ответе echo. Для DNS с переписыванием адреса отдельный вывод ограничен наблюдаемым назначением. Подтверждённое прямое попадание даёт FAIL даже при незавершённой серии.

В Linux-стенде recovery.py сценарии entry, jump, exit и dns проверяют также tcp6 и udp6 до отказа и при восстановлении. Для повторения используйте команды сборки worker выше, затем --cases entry jump exit dns blackhole_backup с политикой current. Экспериментальную preflight измеряйте отдельной серией. [Замеры и ограничения](../benchmarks/protection-recovery-2026-12-26/README.md).

## Молчание транспорта и резерв multi-hop

Используйте одноразовую VM и Linux worker из раздела A2 и A3. Сравнивайте старый и новый worker на одном агенте. Для каждого запуска нужен новый каталог.

```sh
python3 scripts/fault_lab/recovery.py --binary "$worker" --out "$run/stall" \
  --cases blackhole_backup pause20 downlink hang healthy brief dns jump rtt jitter loss \
  bad_backup bad_stall_backup stop_connect stop_backoff
python3 scripts/fault_lab/recovery_report.py "$run/stall" > "$run/stall.json"
```

В blackhole_backup требуются доставка всех пяти видов проб через второй выход и один активный владелец. В bad_stall_backup основной путь так же теряет пакеты, у резерва неверный ключ. Проверьте terminal после detected_HostKeyRejected, отсутствие второго socks_ready и данных после отказа. Для временных пауз проверяйте unexpected_reconnect независимо от доставки. При сравнении экспериментальных политик этот флаг также приводит к ненулевому коду выхода. Для каждого запуска проверьте direct_check. UNKNOWN недостаточно для заключения о защите.

### Физический Android по USB

Нужны единственный разблокированный телефон с разрешённой отладкой, работающий echo.py в новой VM от vm.py и отдельная установка приложения без настроенных профилей. Для этого опыта не выдавайте разрешение VPN. Соберите актуальную JNI-библиотеку для ABI телефона до сборки APK. Убедитесь, что пакетов protectionlab на устройстве ещё нет. Команды установки без замены существующих пакетов предназначены для одной сессии.

```sh
export ST_ANDROID_PROTECTION_LAB=1
(cd android && ./gradlew :app:assembleMobileDebug :app:assembleMobileDebugAndroidTest)
adb -d install --user 0 android/app/build/outputs/apk/mobile/debug/*.apk
adb -d install --user 0 android/app/build/outputs/apk/androidTest/mobile/debug/*.apk
for scenario in pause badPin stall
do
  python3 scripts/fault_lab/android_chain_stall.py --case "$scenario" --out "$run/$scenario.jsonl" || break
done
adb -d uninstall dev.secrettunnel.android.protectionlab.test
adb -d uninstall dev.secrettunnel.android.protectionlab
```

Сценарий переносит только временный ключ из отдельного LIMA_HOME в закрытый каталог QA, открывает один adb reverse и задерживает обмен на уже открытом соединении. По окончании удаляет ключ и своё правило. При обрыве USB восстановите доступ и удалите обе временные установки. После серии удалите VM и временный каталог по инструкции выше.

Две SSH-сессии проходят через один гостевой хост. Резерв открывает новую сессию к тому же гостю. При pause через 24 секунды должен вернуться новый случайный ответ в том же поколении. При stall проверяйте transport_heartbeat_timeout и backup_data, при badPin требуется pin_rejected без работающего SOCKS. Успех требует instrumentation.success. На телефоне время считают от primary_data до подтверждённого ответа, включая задержку опроса перед инъекцией. Этот тест вызывает Rust Core, решение о резерве и JNI без переключения системного VPN. Перехват и утечки выбранных UID проверяются отдельными сценариями.

[Измерения 26–27 декабря](../benchmarks/transport-stall-2026-12-27/README.md)

[Аудит защитных механизмов, повторение отказа обоих маршрутов и проверка Always-on](../benchmarks/security-p0-2026-12-27/README.md)

### Повторная проверка Always-on после гибели процесса

Только на отдельном устройстве или при согласованном переключении VPN. Установите мобильную сборку protectionlab и отдельный dev.secrettunnel.probe. Импортируйте одноразовый профиль с закреплённым ключом, выберите и защитите UID пробы. Для этого опыта нужен работающий резолвер общего назначения. В системных настройках Android включите постоянный VPN для Secret Tunnel QA и блокировку подключений без VPN. Включение изменяет маршрутизацию всего устройства. Зафиксируйте прежние настройки и владельца VPN.

```sh
python3 scripts/fault_lab/android_managed_restart.py --emulator --kill-qa-process --out output/restart-01.jsonl
```

Для единственного физического устройства USB замените `--emulator` на `--usb`. Указывайте новый файл на каждую попытку. Перед сигналом проверяются пользователь 0, владелец, захват выбранного UID, Always-on, блокировка, явные DNS TCP/UDP и системный резолвер. SIGKILL выполняется через run-as только с правами QA. Force-stop применяется только к приложению пробы, чтобы оно запустило новый запрос. После смерти процесса требуются новый PID, захват и передача данных. Время измеряется на хосте, включает опрос и задержку ADB. Проверка не моделирует системный Force Stop или перезагрузку устройства и сама по себе не доказывает отсутствие утечек.

Для непрерывной серии с прямым контрольным UID системная блокировка должна быть отключена. Проверьте отсутствие VPN у контроля и включённую защиту выбранного UID. Для каждой серии используйте свежие маркеры и отдельный журнал наблюдателя. Сохраните файлы предыдущего запуска до повторения. В конце восстановите исходный VPN, системные настройки и Wi-Fi, удалите только временные пакеты, ключи, правила и наблюдатель. Сверьте владельца VPN и захват приложений.

[Результаты на эмуляторе и realme](../benchmarks/managed-recovery-2026-12-27/README.md)
