import { useCallback, useEffect, useRef, useState } from "react";

/** Charge une ressource, avec rafraîchissement périodique optionnel (pour suivre un run en cours). */
export function useAsync<T>(load: () => Promise<T>, deps: unknown[], pollMs?: (value: T | undefined) => number | null) {
  const [data, setData] = useState<T>();
  const [error, setError] = useState<Error>();
  const [loading, setLoading] = useState(true);
  const loadRef = useRef(load);
  loadRef.current = load;
  const pollRef = useRef(pollMs);
  pollRef.current = pollMs;
  const reload = useCallback(async () => {
    try { setData(await loadRef.current()); setError(undefined); } catch (e) { setError(e as Error); } finally { setLoading(false); }
  }, []);
  useEffect(() => {
    let timer: ReturnType<typeof setTimeout>;
    let stop = false;
    const tick = async () => {
      let value: T | undefined;
      try { value = await loadRef.current(); if (!stop) { setData(value); setError(undefined); } } catch (e) { if (!stop) setError(e as Error); }
      if (!stop) setLoading(false);
      let next: number | null | undefined;
      try { next = pollRef.current?.(value); } catch { next = null; } // une forme de réponse inattendue ne doit pas faire planter l'écran
      if (!stop && next) timer = setTimeout(tick, next);
    };
    setLoading(true);
    tick();
    return () => { stop = true; clearTimeout(timer); };
    // eslint-disable-next-line react-hooks/exhaustive-deps
  }, deps);
  return { data, error, loading, reload };
}
