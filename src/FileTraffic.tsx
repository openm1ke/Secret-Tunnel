import { useEffect, useRef, useState } from "react";
import { invoke } from "@tauri-apps/api/core";
import { Gauge } from "lucide-react";
import { t, translateMessage } from "./i18n";

type Policy = { limit_kib_s: number; prioritize_tunnel: boolean };
type Status = { policy: Policy; priority_kib_s: number; delayed_kib_s: number; effective_kib_s: number; tunnel_active: boolean };

function speed(rate: number) {
  if (!rate) return t("Без лимита");
  return rate < 1024 ? t("{0} КиБ/с", rate) : t("{0} МиБ/с", rate / 1024);
}

export default function FileTraffic() {
  const [status, setStatus] = useState<Status>();
  const [saving, setSaving] = useState(false);
  const [error, setError] = useState("");
  const [readError, setReadError] = useState("");
  const sequence = useRef(0);

  useEffect(() => {
    if (saving) return;
    let timer: ReturnType<typeof setTimeout>;
    const id = ++sequence.current;
    async function read() {
      try {
        const value = await invoke<Status>("files_traffic", { policy: null });
        if (sequence.current === id) {
          setStatus(value);
          setReadError("");
        }
      } catch (e) {
        if (sequence.current === id) setReadError(String(e));
      }
      if (sequence.current === id) timer = setTimeout(read, 1500);
    }
    void read();
    return () => { sequence.current++; clearTimeout(timer); };
  }, [saving]);

  async function change(policy: Policy) {
    if (saving) return;
    sequence.current++;
    setSaving(true);
    setError("");
    try {
      setStatus(await invoke<Status>("files_traffic", { policy }));
      setReadError("");
    } catch (e) {
      setError(String(e));
    } finally {
      setSaving(false);
    }
  }

  if (!status) return readError ? <section className="filesTraffic">
    <p role="alert" className="filesError">{translateMessage(error || readError)}</p>
    <button type="button" disabled={saving} onClick={() => void change({ limit_kib_s: 0, prioritize_tunnel: true })}>
      {t("Сбросить настройки скорости файлов")}
    </button>
  </section> : null;
  const { policy, effective_kib_s: rate, tunnel_active } = status;
  const reduced = tunnel_active && policy.prioritize_tunnel && rate !== policy.limit_kib_s;
  return <section className="filesTraffic" aria-label={t("Скорость файлов")}>
    <label>
      <Gauge size={16}/>{t("Скорость файлов")}
      <select value={policy.limit_kib_s} disabled={saving}
        aria-label={t("Скорость файлов")} onChange={event => void change({ ...policy, limit_kib_s: Number(event.target.value) })}>
        {[0, 256, 512, 1024, 2048, 4096, 8192, 16384].map(n => <option key={n} value={n}>{speed(n)}</option>)}
      </select>
    </label>
    <label>
      <input type="checkbox" checked={policy.prioritize_tunnel} disabled={saving}
        onChange={event => void change({ ...policy, prioritize_tunnel: event.target.checked })}/>
      {t("Приоритет туннеля")}
    </label>
    {reduced && <strong role="status">{rate === status.delayed_kib_s
      ? t("Высокая задержка · лимит {0}", speed(rate))
      : t("Действует лимит {0}", speed(rate))}</strong>}
    <details>
      <summary>{t("Как это работает")}</summary>
      <p>{t("Один лимит на отправку и скачивание через это приложение на всех серверах, включая создание ссылок Share. Пока по туннелю идут данные, скорость файлов ограничена до {0} или вашего лимита, если он меньше. Через 2 секунды без трафика возвращается обычный лимит.", speed(status.priority_kib_s))}</p>
      <p>{t("Если задержка встроенного SSH заметно растёт, лимит временно снижается до {0}.", speed(status.delayed_kib_s))}</p>
      <p>{t("Настройка не влияет на фоновые загрузки Download и скачивание по публичным ссылкам.")}</p>
    </details>
    {(error || readError) && <p role="alert" className="filesError">{translateMessage(error || readError)}</p>}
  </section>;
}
