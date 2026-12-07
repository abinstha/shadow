"use client";

import { useSyncExternalStore } from "react";

// A version number that bumps after every confirmed transaction, so chain reads
// that include it in their poll key reload at once instead of at the next poll.

let version = 0;
const listeners = new Set<() => void>();

export function bumpChainVersion(): void {
  version += 1;
  for (const l of listeners) l();
}

export function useChainVersion(): number {
  return useSyncExternalStore(
    (l) => {
      listeners.add(l);
      return () => listeners.delete(l);
    },
    () => version,
    () => 0,
  );
}
