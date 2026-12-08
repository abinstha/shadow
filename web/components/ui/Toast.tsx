"use client";

import Link from "next/link";
import { createContext, useCallback, useContext, useEffect, useRef, useState, type ReactNode } from "react";
import { CheckIcon, CloseIcon } from "./icons";
import s from "./Toast.module.css";

export type ToastMsg = {
  title: string;
  body?: string;
  tone?: "ok" | "error";
  /** Optional action link; external links open in a new tab. */
  link?: { href: string; label: string; external?: boolean };
};

const ToastCtx = createContext<(t: ToastMsg) => void>(() => {});

/** Show a toast from anywhere under <ToastProvider>. One at a time; a new one replaces the old. */
export const useToast = () => useContext(ToastCtx);

const SHOW_MS = 5000;
const RESUME_MS = 2000;

export function ToastProvider({ children }: { children: ReactNode }) {
  const [msg, setMsg] = useState<ToastMsg | null>(null);
  const [open, setOpen] = useState(false);
  const [said, setSaid] = useState("");
  const [seq, setSeq] = useState(0);
  const timer = useRef<ReturnType<typeof setTimeout>>(undefined);
  const box = useRef<HTMLDivElement>(null);

  const hide = useCallback(() => {
    clearTimeout(timer.current);
    setOpen(false);
  }, []);
  const arm = useCallback((ms: number) => {
    clearTimeout(timer.current);
    timer.current = setTimeout(hide, ms);
  }, [hide]);

  const show = useCallback((t: ToastMsg) => {
    setMsg(t);
    setSeq((n) => n + 1);
    setOpen(true);
    setSaid(`${t.title}. ${t.body ?? ""}`); // separate live region: announced even as the box fades in
    arm(SHOW_MS);
  }, [arm]);

  useEffect(() => () => clearTimeout(timer.current), []);

  return (
    <ToastCtx.Provider value={show}>
      {children}
      <div className="sr-only" role="status" aria-live="polite">{said}</div>
      <div
        ref={box}
        className={s.toast}
        data-open={open || undefined}
        data-tone={msg?.tone ?? "ok"}
        onMouseEnter={() => clearTimeout(timer.current)}
        onMouseLeave={() => !box.current?.contains(document.activeElement) && open && arm(RESUME_MS)}
        onFocus={() => clearTimeout(timer.current)}
        onBlur={(e) => !box.current?.contains(e.relatedTarget as Node) && open && arm(RESUME_MS)}
      >
        <span className={s.icon} aria-hidden="true">
          {msg?.tone === "error" ? <CloseIcon width={14} height={14} /> : <CheckIcon width={14} height={14} />}
        </span>
        <div className={s.text} key={seq}>
          <b>{msg?.title}</b>
          {msg?.body && <p>{msg.body}</p>}
          {msg?.link &&
            (msg.link.external ? (
              <a href={msg.link.href} target="_blank" rel="noreferrer">{msg.link.label}</a>
            ) : (
              <Link href={msg.link.href}>{msg.link.label}</Link>
            ))}
        </div>
        <button type="button" className={s.close} onClick={hide} aria-label="Dismiss">
          <CloseIcon width={14} height={14} />
        </button>
      </div>
    </ToastCtx.Provider>
  );
}
