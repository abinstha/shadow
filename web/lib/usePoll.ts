"use client";

import { useEffect, useState } from "react";

export type PollState<T> = { data?: T; error?: string; loading: boolean };

type Stored<T> = { key: string; data?: T; error?: string };

/**
 * Load data for `key` and reload it every `intervalMs` (0 = load once).
 * A failed reload keeps the last good data and shows the error next to it.
 * Pass key = null to skip loading.
 */
export function usePoll<T>(
  key: string | null,
  load: (signal: AbortSignal) => Promise<T>,
  intervalMs: number,
): PollState<T> {
  const [state, setState] = useState<Stored<T> | null>(null);

  useEffect(() => {
    if (key === null) return;
    let ctrl = new AbortController();
    const run = () => {
      ctrl.abort();
      ctrl = new AbortController();
      const signal = ctrl.signal;
      load(signal).then(
        (data) => {
          if (!signal.aborted) setState({ key, data });
        },
        (e: unknown) => {
          if (signal.aborted) return;
          const msg = e instanceof Error ? e.message : String(e);
          setState((prev) => ({ key, data: prev?.key === key ? prev.data : undefined, error: msg }));
        },
      );
    };
    run();
    const timer = intervalMs > 0 ? setInterval(run, intervalMs) : undefined;
    return () => {
      ctrl.abort();
      if (timer !== undefined) clearInterval(timer);
    };
    // `load` is recreated by callers each render; `key` captures its inputs.
    // eslint-disable-next-line react-hooks/exhaustive-deps
  }, [key, intervalMs]);

  if (key === null || state === null || state.key !== key) return { loading: key !== null };
  return { data: state.data, error: state.error, loading: false };
}
