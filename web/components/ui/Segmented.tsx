"use client";

import { useLayoutEffect, useRef, type ReactNode } from "react";
import s from "./Segmented.module.css";

export type SegOption<T> = { value: T; label: ReactNode; sub?: ReactNode; ariaLabel?: string };

/**
 * A row of mutually exclusive options with a highlight that slides to the selected one.
 * `pill`: grey track, white pill (stake, side). `tile`: outlined tiles, dark selected tile (start times).
 * `locked` ignores clicks without disabling (keeps focus where it is).
 */
export function Segmented<T extends string | number>({
  options,
  value,
  onChange,
  label,
  variant = "pill",
  locked = false,
}: {
  options: SegOption<T>[];
  value: T;
  onChange: (v: T) => void;
  label: string;
  variant?: "pill" | "tile";
  locked?: boolean;
}) {
  const root = useRef<HTMLDivElement>(null);
  const thumb = useRef<HTMLSpanElement>(null);
  const placed = useRef(false);

  useLayoutEffect(() => {
    const el = root.current;
    const th = thumb.current;
    if (!el || !th) return;
    const place = (instant: boolean) => {
      const btn = el.querySelector<HTMLButtonElement>('button[aria-pressed="true"]');
      if (!btn) {
        th.style.opacity = "0";
        return;
      }
      if (instant) th.style.transition = "none";
      th.style.opacity = "1";
      th.style.width = `${btn.offsetWidth}px`;
      th.style.height = `${btn.offsetHeight}px`;
      th.style.transform = `translate(${btn.offsetLeft}px, ${btn.offsetTop}px)`;
      if (instant) {
        th.getBoundingClientRect();
        th.style.transition = "";
      }
    };
    // first placement and resizes jump; selection changes slide
    place(!placed.current);
    placed.current = true;
    const ro = new ResizeObserver(() => place(true));
    ro.observe(el);
    return () => ro.disconnect();
  }, [value, options.length]);

  return (
    <div
      ref={root}
      role="group"
      aria-label={label}
      className={`${s.seg} ${s[variant]}`}
      style={{ gridTemplateColumns: `repeat(${options.length}, minmax(0, 1fr))` }}
    >
      <span ref={thumb} className={s.thumb} aria-hidden="true" />
      {options.map((o) => (
        <button
          key={String(o.value)}
          type="button"
          aria-pressed={o.value === value}
          aria-label={o.ariaLabel}
          onClick={() => !locked && o.value !== value && onChange(o.value)}
        >
          {o.label}
          {o.sub !== undefined && <small>{o.sub}</small>}
        </button>
      ))}
    </div>
  );
}
