"use client";

import { THEME_KEY } from "@/lib/theme";
import { MoonIcon, SunIcon } from "../ui/icons";
import s from "./SiteHeader.module.css";

/** Light/dark switch: icon swap, and a page crossfade where the browser supports view transitions. */
export function ThemeToggle() {
  const toggle = () => {
    const root = document.documentElement;
    const next = root.dataset.theme === "dark" ? "light" : "dark";
    const apply = () => {
      root.dataset.theme = next;
      try {
        localStorage.setItem(THEME_KEY, next);
      } catch (e) {
        console.warn("theme not saved: localStorage unavailable", e);
      }
    };
    if (!document.startViewTransition || matchMedia("(prefers-reduced-motion: reduce)").matches) return apply();
    root.classList.add("theming");
    document.startViewTransition(apply).finished.finally(() => root.classList.remove("theming"));
  };
  return (
    <button type="button" className={s.icon} onClick={toggle} aria-label="Switch theme" title="Switch theme">
      <MoonIcon className={s.moon} />
      <SunIcon className={s.sun} />
    </button>
  );
}
