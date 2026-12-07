"use client";

import { THEME_KEY } from "@/lib/theme";

export function ThemeToggle() {
  const toggle = () => {
    const root = document.documentElement;
    const current =
      root.dataset.theme ??
      (window.matchMedia("(prefers-color-scheme: dark)").matches ? "dark" : "light");
    const next = current === "dark" ? "light" : "dark";
    root.dataset.theme = next;
    try {
      localStorage.setItem(THEME_KEY, next);
    } catch (e) {
      console.warn("theme not saved: localStorage unavailable", e);
    }
  };
  return (
    <button className="theme-toggle" onClick={toggle} aria-label="Switch light or dark mode" title="Switch light or dark mode" />
  );
}
