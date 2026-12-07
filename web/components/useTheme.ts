"use client";

import { useSyncExternalStore } from "react";

export type Theme = "light" | "dark";

function read(): Theme {
  const t = document.documentElement.dataset.theme;
  if (t === "light" || t === "dark") return t;
  return window.matchMedia("(prefers-color-scheme: dark)").matches ? "dark" : "light";
}

function subscribe(cb: () => void): () => void {
  const mo = new MutationObserver(cb);
  mo.observe(document.documentElement, { attributes: true, attributeFilter: ["data-theme"] });
  const mq = window.matchMedia("(prefers-color-scheme: dark)");
  mq.addEventListener("change", cb);
  return () => {
    mo.disconnect();
    mq.removeEventListener("change", cb);
  };
}

/** The resolved theme; changes when the toggle or the OS setting changes. */
export function useTheme(): Theme {
  return useSyncExternalStore(subscribe, read, () => "light");
}

/** Read a CSS custom property from :root (after the theme is applied). */
export function cssVar(name: string): string {
  return getComputedStyle(document.documentElement).getPropertyValue(name).trim();
}
