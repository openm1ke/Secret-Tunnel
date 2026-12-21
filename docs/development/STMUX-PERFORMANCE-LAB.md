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
