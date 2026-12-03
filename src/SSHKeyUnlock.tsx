import { useCallback, useEffect, useId, useRef, useState } from "react";
import { invoke } from "@tauri-apps/api/core";
import { t, translateMessage } from "./i18n";

type KeyState = { encrypted: boolean; unlocked: boolean; fingerprint: string };

/** Remounted for each path: a late response must never validate another key. */
export default function SSHKeyUnlock({ path }: { path: string }) {
  const [state, setState] = useState<KeyState | null>(null);
  const [error, setError] = useState("");
  const [busy, setBusy] = useState(false);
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
        if (alive.current) setState(value);
      }).catch(() => { /* The ordinary SSH check reports missing/unsupported files. */ });
    }, 250);
    return () => { alive.current = false; window.clearTimeout(timer); if (input.current) input.current.value = ""; };
  }, [path]);

  async function unlock() {
    if (!input.current || busy) return;
    setBusy(true); setError("");
    // Keep the phrase out of React drafts, configuration and notifications.
    const request = invoke<KeyState>("ssh_key_unlock", { keyPath: path, passphrase: input.current.value });
    input.current.value = ""; setHasPhrase(false);
    try { const value = await request; if (alive.current) setState(value); }
    catch (value) { if (alive.current) setError(String(value)); }
    finally { if (alive.current) setBusy(false); }
  }
  async function forget() {
    if (!state || busy) return;
    setBusy(true); setError("");
    try {
      await invoke("ssh_key_forget", { fingerprint: state.fingerprint });
      if (alive.current) setState(current => current ? { ...current, unlocked: false } : current);
    } catch (value) { if (alive.current) setError(String(value)); }
    finally { if (alive.current) setBusy(false); }
  }

  if (!state?.encrypted) return null;
  return <div className="wide">
    {state.unlocked ? <div className="actions">
      <span role="status">{t("Ключ разблокирован до закрытия приложения")}</span>
      <button type="button" className="ghost" disabled={busy} onClick={forget}>{t("Забыть разблокировку")}</button>
    </div> : <form onSubmit={event => { event.preventDefault(); void unlock(); }}>
      <label htmlFor={id}>{t("Парольная фраза ключа")}</label>
        <div className="keyUnlockField"><input ref={attachInput} id={id} type="password" autoComplete="off" spellCheck={false}
          aria-describedby={`${id}-hint`}
          disabled={busy} onInput={event => setHasPhrase(event.currentTarget.value.length > 0)} />
          <button type="submit" disabled={busy || !hasPhrase}>{busy ? t("Разблокируем…") : t("Разблокировать ключ")}</button>
        </div>
    </form>}
    <p className="fieldNote" id={`${id}-hint`}>{t("Парольная фраза не сохраняется в настройках. После закрытия приложения ключ нужно разблокировать снова. Уже открытое SSH-соединение при забывании разблокировки продолжает работать.")}</p>
    {error && <p className="fieldNote" role="alert">{translateMessage(error)}</p>}
  </div>;
}
