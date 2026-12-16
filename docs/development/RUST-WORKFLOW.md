# Rust: разработка и проверка с небольшим контекстом

Сначала `python3 scripts/dev.py context AREA`, затем узкий запрос к графу:
`python3 scripts/codegraph.py query 'DnsPolicy stream-mux'`. Для точных ссылок
на символы используйте Serena или rust-analyzer. Общие сетевые файлы принадлежат tunnel-core; desktop, Android и iOS
используют библиотеку. Не включайте её исходники повторно через #[path].
Проверка границ: `python3 scripts/check-core-boundary.py`.

В проекте установлены два проверенных скилла:

| Задача | Скилл | Что читать по требованию |
| --- | --- | --- |
| Стиль, ownership, ошибки, производительность, ревью | `.agents/skills/rust-best-practices/SKILL.md` — Apollo | Соответствующий раздел справочника; для тестов глава 5 |
| Tokio, lifetimes/traits/FFI, async-тесты и property tests | `.agents/skills/rust-engineer/SKILL.md` — Jeff Allan | `references/async.md` или `references/testing.md` |

Не загружайте оба справочника целиком в каждую задачу. Выберите подходящий
скилл и нужный раздел. Их примеры требуют проверки компилятором и не являются
поводом автоматически добавлять библиотеки, менять edition или toolchain.

Источники закреплены коммитами, лицензии сохранены, локальные изменения описаны
в LOCAL-ADAPTATION.md. Проверка копий: `python3 scripts/check-rust-skills.py`.
Внешние обновления не подтягиваются сами. Скиллы будут доступны при следующем
обнаружении навыков агентом; Codex использует проектную `.agents/skills`, а указатели для Claude Code
лежат в `.claude/skills`; справочники хранятся в одном экземпляре.

## Проверки

У репозитория несколько Cargo.toml, общего workspace в корне нет. Выбирайте
manifest и features по `python3 scripts/dev.py checks --area AREA`. Например:

```sh
cargo test --manifest-path stream-mux/Cargo.toml --locked
cargo clippy --manifest-path stream-mux/Cargo.toml --all-targets --locked
cargo test --manifest-path src-tauri/Cargo.toml --features desktop-files --locked
cargo clippy --manifest-path src-tauri/Cargo.toml --features desktop-files --locked
```

Не запускайте blanket `--all-features`: тестовые варианты имеют отдельные
условия запуска. Форматируйте изменённый участок/файл, избегайте массовой
переформатировки старого кода. Сначала отделите существующие предупреждения
от внесённых правкой. Сохраняйте Cargo.lock и pinned rust-toolchain.toml;
не выполняйте cargo update/rustup update ради прохождения проверки.

Для async/очередей проверяйте отмену, EOF/half-close, возврат credit/permits,
ограничение числа задач/буферов, медленного потребителя и отказ открытия потока.
Дедлайн измеряется временем, не количеством sleep. В тестах используйте
собственные временные файлы и порты; глобальные счётчики не изолированы.
Повтор теста должен показывать flaky-результат, а не скрывать первый отказ.

Обычный cargo test не доказывает перехват ОС или fail-closed. Live-проверки,
реальные устройства, сон, смена интерфейса и RU/FR — отдельные сценарии
с наблюдателем, положительными контролями и восстановлением состояния.
