import { useCallback, useRef, useState } from "react";

export type DraftSnapshot<T> = { value: T; revision: number; identity: number };

/** Equality is used only for IPC values (JSON), never native objects. */
function equal<T>(left: T, right: T) {
  return JSON.stringify(left) === JSON.stringify(right);
}

/** A request owns the version it started with, not the next visible form. */
export function useDraft<T>(initial: T) {
  const [value, setValue] = useState(initial);
  const current = useRef({ value: initial, revision: 0, identity: 0, dirty: false });

  const snapshot = useCallback((): DraftSnapshot<T> => ({ ...current.current }), []);
  const isCurrent = useCallback((request: DraftSnapshot<T>, identityOnly = false) =>
    current.current.identity === request.identity && (identityOnly || current.current.revision === request.revision), []);

  const open = useCallback((next: T, dirty = false) => {
    current.current = { value: next, dirty, revision: current.current.revision + 1, identity: current.current.identity + 1 };
    setValue(next);
  }, []);

  const update = useCallback((change: (previous: T) => T) => {
    const next = change(current.current.value);
    current.current = { ...current.current, value: next, revision: current.current.revision + 1, dirty: true };
    setValue(next);
  }, []);

  const reconcile = useCallback((next: T, identityChanged = false) => {
    if (current.current.dirty || equal(current.current.value, next)) return;
    current.current = { ...current.current, value: next, revision: current.current.revision + 1,
      identity: current.current.identity + (identityChanged ? 1 : 0) };
    setValue(next);
  }, []);

  const saved = useCallback((request: DraftSnapshot<T>, canonical: T) => {
    if (!isCurrent(request)) return;
    current.current = { ...current.current, value: canonical, dirty: false,
      revision: current.current.revision + (equal(current.current.value, canonical) ? 0 : 1) };
    setValue(canonical);
  }, [isCurrent]);

  // A panel may save its own fields without discarding drafts in another panel.
  const savedFields = useCallback((request: DraftSnapshot<T>, canonical: T, keys: (keyof T)[]) => {
    if (!isCurrent(request, true)) return;
    const next = { ...current.current.value };
    for (const key of keys) {
      if (equal(next[key], request.value[key])) next[key] = canonical[key];
    }
    current.current = { ...current.current, value: next, dirty: !equal(next, canonical), revision: current.current.revision + 1 };
    setValue(next);
  }, [isCurrent]);

  return { value, dirty: current.current.dirty, snapshot, isCurrent, open, update, reconcile, saved, savedFields };
}
