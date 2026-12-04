import { useCallback, useEffect, useId, useRef, useState } from "react";
import { invoke } from "@tauri-apps/api/core";
import { t, translateMessage } from "./i18n";

type KeyState = { encrypted: boolean; unlocked: boolean; fingerprint: string; remembered?: boolean; can_remember?: boolean; save_error?: string };

/** Remounted for each path: a late response must never validate another key. */
export default function SSHKeyUnlock({ path }: { path: string }) {
  const [state, setState] = useState<KeyState | null>(null);
  const [error, setError] = useState("");
  const [busy, setBusy] = useState(false);
  const [remember, setRemember] = useState(false);
  const [hasPhrase, setHasPhrase] = useState(false);
  const input = useRef<HTMLInputElement | null>(null);
  const id = useId();
  const attachInput = useCallback((node: HTMLInputElement | null) => {
    if (!node && input.current) input.current.value = "";
    input.current = node;
  }, []);
  const alive = useRef(false);

  useEffect(() => {
    alive.current = true;
    const timer = window.setTimeout(() => {
      invoke<KeyState>("ssh_key_state", { keyPath: path }).then(value => {
        if (alive.current) { setState(value); setError(value.save_error ?? ""); }
      }).catch(() => { /* The ordinary SSH check reports missing/unsupported files. */ });
    }, 250);
    return () => { alive.current = false; window.clearTimeout(timer); if (input.current) input.current.value = ""; };
  }, [path]);

  async function unlock() {
    if (!input.current || busy) return;
    setBusy(true); setError("");
    // Keep the phrase out of React drafts, configuration and notifications.
    const request = invoke<KeyState>("ssh_key_unlock", { keyPath: path, passphrase: input.current.value, remember });
    input.current.value = ""; setHasPhrase(false);
    try { const value = await request; if (alive.current) { setState(value); setError(value.save_error ?? ""); } }
    catch (value) { if (alive.current) setError(String(value)); }
    finally { if (alive.current) setBusy(false); }
  }
  async function forget() {
    if (!state || busy) return;
    setBusy(true); setError("");
    try {
      if(state.remembered) await invoke("ssh_key_remove_saved", {keyPath:path});
      else await invoke("ssh_key_forget", { fingerprint: state.fingerprint });
      if (alive.current) { setState(current => current ? { ...current, unlocked: false, remembered:false } : current); setRemember(false); }
    } catch (value) { if (alive.current) setError(String(value)); }
    finally { if (alive.current) setBusy(false); }
  }

  if (!state?.encrypted) return null;
  return <div className="wide">
    {state.unlocked || state.remembered ? <div className="actions">
      <span role="status">{state.remembered ? t("Фраза сохранена в системном хранилище") : t("Ключ разблокирован до закрытия приложения")}</span>
      <button type="button" className="ghost" disabled={busy} onClick={forget}>{state.remembered ? t("Удалить сохранённую фразу") : t("Забыть разблокировку")}</button>
    </div> : <form onSubmit={event => { event.preventDefault(); void unlock(); }}>
      <label htmlFor={id}>{t("Парольная фраза ключа")}</label>
        <div className="keyUnlockField"><input ref={attachInput} id={id} type="password" autoComplete="off" spellCheck={false}
          aria-describedby={`${id}-hint`}
          disabled={busy} onInput={event => setHasPhrase(event.currentTarget.value.length > 0)} />
          <button type="submit" disabled={busy || !hasPhrase}>{busy ? t("Разблокируем…") : t("Разблокировать ключ")}</button>
        </div>
      {state.can_remember && <label className="checkboxLabel"><input type="checkbox" checked={remember} disabled={busy} onChange={event=>setRemember(event.target.checked)}/>{t("Запомнить фразу в системном хранилище")}</label>}
    </form>}
    <p className="fieldNote" id={`${id}-hint`}>{t("Без сохранения фраза нужна после закрытия приложения. С сохранением её открывает Keychain или Credential Manager текущего пользователя. Исходный ключ остаётся зашифрованным. Удаление сохранения не обрывает уже открытый SSH.")}</p>
    {error && <p className="fieldNote" role="alert">{translateMessage(error)}</p>}
  </div>;
}
