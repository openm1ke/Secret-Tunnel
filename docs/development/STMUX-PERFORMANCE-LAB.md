# STMUX Performance Lab

[Network Fault Lab](NETWORK-FAULT-LAB.md) содержит требования к окружению и правила очистки. Прямой эталон живёт только внутри unshare в отдельной VM без маршрута в интернет. Никогда не передавайте реальные профили или серверы. Сравнения требуют одинаковой сборки, числа vCPU и фоновой нагрузки. Собирайте Rust перед замерами.

## Запуск

Apple Silicon, Lima, Python 3.11+, Rust из rust-toolchain.toml с target aarch64-unknown-linux-musl, clang и llvm-ar из NDK. В госте нужны OpenSSH, iproute2 с netem, iptables, tcpdump и util-linux. Для конкретного снимка OS проверьте digest в lab.yaml. Для следующей сборки создайте новый временный каталог.

```sh
labdir=$(mktemp -d /tmp/stlab.XXXXXX)
export LIMA_HOME="$labdir/lima"
run="output/fault-lab/perf-$(date +%Y%m%d-%H%M%S)"
mkdir -p "$run"
ndk="$HOME/Library/Android/sdk/ndk/27.0.12077973/toolchains/llvm/prebuilt/darwin-x86_64/bin"
export CC_aarch64_unknown_linux_musl="$ndk/clang"
export AR_aarch64_unknown_linux_musl="$ndk/llvm-ar"
export CFLAGS_aarch64_unknown_linux_musl="-ffreestanding -nostdlibinc"
export CARGO_TARGET_AARCH64_UNKNOWN_LINUX_MUSL_LINKER="$(rustc --print sysroot)/lib/rustlib/aarch64-apple-darwin/bin/rust-lld"
cargo build --manifest-path udp-agent/Cargo.toml --release --locked --target aarch64-unknown-linux-musl
cargo test --manifest-path tunnel-core/Cargo.toml --release --lib --locked --no-run \
  --target aarch64-unknown-linux-musl --message-format=json > "$labdir/artifacts.jsonl"
worker=$(python3 -c 'import json,sys
print(next(r["executable"] for r in map(json.loads,sys.stdin)
           if r.get("executable") and r["target"]["name"]=="secret_tunnel_core"))' < "$labdir/artifacts.jsonl")
python3 scripts/fault_lab/vm.py udp-agent/target/aarch64-unknown-linux-musl/release/secret-tunnel-agent
cargo run --manifest-path stream-mux/Cargo.toml --example performance --release --locked > "$run/mux.jsonl"
python3 scripts/fault_lab/recovery.py --binary "$worker" --out "$run/measure" --trials 30 \
  --bench direct openssh core1 core2 core3 reserve chacha aes openssh-aes small_window
python3 scripts/fault_lab/recovery.py --binary "$worker" --out "$run/before" --trials 100 --bench core1 core3 openssh
python3 scripts/fault_lab/recovery.py --binary "$worker" --out "$run/stress" --bench limit multi crash slow fixed delay lossy
python3 scripts/fault_lab/recovery.py --binary "$worker" --out "$run/ack" --repeat 30 --bench plain2 local_ack2
python3 scripts/fault_lab/performance_report.py "$run" > "$run/summary.json"
```

При тайм-ауте runner возвращает ненулевой статус. Сводку формируйте и при ошибках. Выходной каталог должен быть новым. При повторном сравнении чередуйте порядок сборок A B B A и B A A B. Сохраняйте manifests и все попытки. В конце остановите и удалите только свою VM по инструкции Network Fault Lab. Не архивируйте секреты Lima.

## Как читать результаты

- Вариант direct проверяет генератор и veth. OpenSSH использует закреплённый ключ и динамический SOCKS только для TCP. Core всегда использует поставляемый агент и STMUX003. В reserve до нагрузки требуется успешный переход всех трёх протоколов на второй выход. Отдельный Rust example сравнивает duplex с STMUX в памяти с тем же payload, без SSH. Нельзя вычитать производительность разных тестов для оценки стоимости одного модуля.
- Открытие владельца измеряется до SOCKS, затем выполняется прогрев 64 КиБ. В каждой ступени 1, 10, 50, 100, 250, 500, 1000 потоков удерживаются вместе, допуск ограничен 48 одновременными рукопожатиями. После барьера суммарно отправляется около 4 МиБ с побайтовой проверкой эха. Мбит/с равны проверенным байтам одного направления × 8 / секунды / 10⁶. Работа эха входит в время. open_ms включает SOCKS, чистый open_ns есть только в Rust example. trials повторяет 4 МиБ на новых потоках одного прогретого владельца, repeat создаёт новые namespace.
- UDP отправляет 32 блока из 1 либо 32 датаграмм по 1200 байт. RTT до совпавшего ответа, jitter как среднее абсолютное изменение последовательных RTT, пропажа за 800 мс учитывается потерей. Потери netem на TCP-сегментах не обязаны давать столько же потерь прикладных датаграмм. UDP-метрики анализируйте отдельно от tcp_ok.
- Профили /proc дают RSS, CPU ticks, частоту, FD, сокеты, потоки ОС, syscr/syscw, объёмы чтения и записи. Это счётчики процессов, включая служебный обмен. Для сравнения стоимости используйте дельты repeat_start → repeated. mux хранит активность, кредит, очереди, пакеты записи и задержки. tcpdump на исходящем path1 считает пакеты к тестовому порту. Два положительных обмена и нулевые drops обязательны для туннеля. Фильтр не покрывает другие интерфейсы.
- limit задаёт предел Core 64, ожидаются 64 из 100 и затем 10 из 10. multi проверяет второй открытый поток после убийства первого владельца. crash обрывает агента при 10 передачах и требует нового эха. slow задерживает чтение одного клиента на 250 мс. fixed задаёт 30 мс в одном направлении, delay добавляет разброс 8 мс, lossy задаёт потерю 1%. netem применяется после прогрева. Точный порядок случайных потерь не фиксирован.
- plain2 и local_ack2 сравнивают два перехода с обычным TCP и маршрутным QUICKACK только на loopback тестового клиента. Варианты exit_ack2, jump_ack2, both_ack2 меняют подтверждения межсерверного veth. Эти пробы не меняют настройки хоста.
- Статистика использует выборочное стандартное отклонение, обычную медиану и ближайший ранг p90 от 10, p95 от 20 и p99 от 100 наблюдений. Зависимые потоки и пакеты одного запуска не заменяют независимые прогоны. В incomplete попадают оборванные файлы. Успешная запись finished сама по себе не подтверждает доставку.

## Диагностика остановки multi-hop и задержки ACK

Используйте переменные из раздела запуска и свежую VM. Каждый вариант запускается в своём namespace. Для парного сравнения повторите в обратном порядке в новом каталоге. У исходного пути возможны ожидаемые ненулевые коды. Не исключайте такие JSONL из расчётов.

```sh
python3 scripts/fault_lab/recovery.py --binary "$worker" --out "$run/pressure" --bench fan3 drain3 --repeat 15
python3 scripts/fault_lab/recovery.py --binary "$worker" --out "$run/reverse" --bench drain3 fan3 --repeat 15
python3 scripts/fault_lab/recovery.py --binary "$worker" --out "$run/load" --bench trace3 --repeat 30 --trials 100
python3 scripts/fault_lab/recovery.py --binary "$worker" --out "$run/depth" --bench tight1 tight2 tight3 wide3
python3 scripts/fault_lab/recovery.py --binary "$worker" --out "$run/jitter" --bench fixed upper delay ordered correlated lossy --repeat 3
python3 scripts/fault_lab/recovery.py --binary "$worker" --out "$run/acks" --bench baseline2 socket2 baseline3 socket3 route3 --repeat 30
python3 scripts/fault_lab/performance_report.py "$run" > "$run/summary.json"
```

- fan3 и drain3 открывают 250 потоков через три SSH-сервера с обычной глубиной очереди 32 сообщения. Первый вложенный читатель после 128 КиБ задерживает следующий poll на 100 мс. В fan3 выключено опережающее чтение, в drain3 работает штатный JumpStream. original3 и pause3 повторяют опыт с 10 потоками. legacy3 и small3 дополнительно задают размер пакета входного SSH 4096. tight ограничивает канал одним сообщением, wide даёт 128. trace3 сохраняет обычную глубину и не вносит пауз.
- В progress четыре позиции io соответствуют внешнему TCP, первому и второму вложенным каналам, затем каналу агента. rx и tx считают прочитанные и принятые на запись байты. delivered — байты, переданные russh в канал, с раздельной выборкой счётчиков. Разность delivered и rx даёт оценку непрочитанного объёма. pending_write_ms показывает ожидание записи. Данные собираются примерно каждые 250 мс. blocked_samples учитывает ожидание от секунды. Сопоставьте его с reader_pause, reader_resumed, write_failed и TCP_INFO. Отсутствие выборки не означает нулевой очереди. Отдельно проверяйте UDP lost и sent, поскольку success характеризует TCP и контроль захвата.
- В baseline2/3 опция быстрого подтверждения выключена, в socket2/3 применена к первому сокету Core. В route3 подсказка дополнительно действует на весь гостевой loopback, включая локальный SOCKS. Маршруты хоста не меняются. Для первых 32 одиночных UDP-запросов tcpdump в namespace фиксирует заголовки SSH на lo. Скрипт сопоставляет конец TCP-диапазона с первым кумулятивным ACK по паре портов. В JSONL остаются только интервалы в миллисекундах, пропуски и drops. 32101 соответствует ответам входного узла, 32102 — промежуточного. При пропусках, потерях наблюдателя и отсутствии ожидаемого участка оценка UNKNOWN. Счётчик over_30_ms описывает длинные интервалы на локальном стенде. Он не является порогом для WAN.
- upper задаёт 38 мс постоянно. ordered добавляет дочернюю pfifo после netem с разбросом 30 ± 8 мс. Имя описывает гипотезу, реальное сохранение порядка проверяйте по TCPOFOQueue на получателе. correlated задаёт тому же netem корреляцию 99,9%. Это меняет последовательность задержек. link_counters показывает разность TcpExt до и после опыта в двух изолированных сетевых пространствах, включая восстановление по SACK и события вне порядка. tcp_peaks показывает максимумы выборок TCP_INFO внешнего сокета. Эти два источника имеют разные единицы и охват.
- Переключатели ST_LAB_* реализованы только для тестового worker. Подготовка SSH, проверка ключа, запуск агента и обмен STMUX сохраняются во всех вариантах Core.

[Отчёт, ограничения и исходные трассы](../benchmarks/stability-2026-12-21/README.md)

### Сопоставимые профили задержки

Для каждого из direct, openssh и core доступны суффиксы -fixed (30 мс), -ramp (22–38 мс с шагом 2 мс каждые 60 мс) и -delay (30 ± 8 мс netem). Используйте одинаковое число повторов и сравнивайте 1 и 10 одновременных передач. Вариант core использует один SSH hop. Нарастание задержки внутри передачи позволяет проверить влияние изменения RTT отдельно от частых перестановок. Проверяйте фактические TCPOFOQueue и TCPSackRecovery по link_start и link_end. Случайные последовательности netem между повторами различаются. Сравнение с direct измеряет также цену общей TCP-сессии SSH. По нему нельзя приписать всю разницу STMUX.
