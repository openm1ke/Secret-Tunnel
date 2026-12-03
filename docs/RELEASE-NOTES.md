Secret Tunnel 0.3.45 — промежуточный предварительный выпуск.

- Windows: добавлена необязательная настройка «Системный DNS Windows через SSH». Обычные DNS-запросы TCP/UDP 53 идут через туннель; настройка применяется при открытом приложении.
- Добавлена экспериментальная защита выбранных приложений через отдельную системную службу. Она удерживает блокировку при закрытии или аварии GUI, падении перехватчика и восстановлении службы. Для установки и управления службой нужны права администратора. Закрытие окна не снимает защиту: используйте явную остановку.
- Исправлено восстановление локального SOCKS после аварийного перезапуска приложения. Порт начинает принимать соединения после готовности SSH. В строгом режиме UDP-ответы сохраняют получателя, закрытые ассоциации очищаются, зависший worker заменяется автоматически.
- Обновление Windows требует явно остановить защиту. При обычном удалении установщик освобождает фильтры и удаляет службу до удаления приложения. Если состояние защиты или удаление службы не подтверждено, файлы приложения сохраняются для восстановления.

Обе новые настройки Windows по умолчанию выключены. Этот выпуск помечен **Pre-release** и предназначен для дальнейших проверок; он доступен для ручной установки.

Пока строгая служба восстанавливает неработающий перехватчик, удерживается TCP/UDP всего компьютера. После восстановления обычные правила вновь разделяют выбранные и остальные приложения. Системный DNS при этой защите также зависит от SSH; явная остановка возвращает прямой трафик.

На Windows 10 с Clash прошли 8/8 перезапусков GUI (внешний SOCKS за 5,80–5,84 с), первые DNS UDP через оба пути, 3/3 отключения/восстановления SSH и повторные падения worker/службы. В контрольных GUI-циклах 460 исходных тестовых пакетов наблюдались выше фильтра и 0 ниже. CI отдельно проверяет 26 сценариев службы, DNS, перехватчик и установщик. Это результаты описанных стендов, а не гарантия всех сетевых сценариев.

**Открытая приёмка:** общий UDP через настоящий VPS и второй SSH на Windows, физическая смена сети и сон, глобальный IPv6, совпавший исходный порт на другом локальном адресе, настоящий установщик и системные запросы UAC. DNS-only не получает гарантий службы при аварии GUI; DoH/DoT приложений и mDNS/LLMNR не следует считать покрытыми одной настройкой системного DNS. Подробности: [матрица проверок](https://github.com/openm1ke/Secret-Tunnel/blob/v0.3.45/docs/WINDOWS-GUARD-FINAL-QA.md).

**Обновляйте приложение и агент конечного SSH-сервера вместе до 0.3.45.** Публикация релиза не меняет рабочие серверы. В комплекте Windows x64 (установщик и portable), macOS universal, Android, Android TV, Linux x86_64 агент и независимо подписанные SHA256SUMS.txt / SHA256SUMS.txt.sig. iOS остаётся экспериментальным и в этот выпуск не входит.

---

Secret Tunnel 0.3.45 is an intermediate pre-release for manual installation and further acceptance testing.

Windows adds optional system DNS capture through SSH and an opt-in persistent application guard. Both remain disabled by default. The protected SCM service retains capture through GUI/worker/service failures; an explicit Stop releases protection. Installing and controlling the service requires administrator privileges. Closing the GUI does not stop protection.

While the strict service is recovering an unavailable interceptor, TCP/UDP for the whole computer is held. Normal application selection resumes after recovery. System DNS also depends on SSH in this mode; an explicit Stop restores direct traffic.

SOCKS recovery handles changes of the listener process owner and waits for SSH readiness before listening. Strict UDP keeps client identities, reclaims closed associations and replaces hung workers. Updates require an explicit Stop. Ordinary uninstall releases capture and removes the service before deleting the client; errors retain application files for recovery.

Windows 10 with Clash passed eight GUI restart cycles (external SOCKS ready in 5.80–5.84 seconds), first DNS UDP through interception and direct SOCKS, three SSH off/on cycles and repeated worker/service crashes. CI covers 26 SCM scenarios plus DNS, native capture and installer regressions. These are bounded observations, not universal leak or performance guarantees.

Acceptance remains open for real VPS UDP/second SSH, physical network changes/sleep, global IPv6, a matching source port on another local address and the actual release installer/UAC. DNS-only capture does not retain the service's GUI-crash guarantees; application DoH/DoT and mDNS/LLMNR remain outside the system-DNS switch's scope. See the linked matrix above.

Update both the app and final SSH server agent to 0.3.45. Publishing does not update existing servers. Downloads include Windows x64 installer/portable, universal macOS, Android/TV, Linux x86_64 agent and independently signed checksums. Experimental iOS is excluded.
