import Link from "next/link";
import type { ButtonHTMLAttributes, ReactNode } from "react";
import s from "./Button.module.css";

type Variant = "dark" | "light" | "invert" | "invert-outline";

type Common = { variant?: Variant; block?: boolean; className?: string; children: ReactNode };

/**
 * The one button. `busy` shows a spinner without moving the label and keeps focus
 * (aria-disabled, not disabled); callers must ignore clicks while busy.
 * Pass `href` for a link that looks like a button.
 */
export function Button(
  props: Common & ({ href: string } | ({ href?: undefined; busy?: boolean } & ButtonHTMLAttributes<HTMLButtonElement>)),
) {
  const cls = (p: Common) => [s.btn, s[p.variant ?? "dark"], p.block && s.block, p.className].filter(Boolean).join(" ");
  if (props.href !== undefined) {
    return (
      <Link href={props.href} className={cls(props)}>
        {props.children}
      </Link>
    );
  }
  const { variant, block, className, children, busy, ...rest } = props;
  return (
    <button
      type="button"
      {...rest}
      className={cls({ variant, block, className, children })}
      aria-busy={busy || undefined}
      aria-disabled={busy || rest["aria-disabled"]}
    >
      <span className={`spin ${s.spin}`} aria-hidden="true" data-on={busy || undefined} />
      {children}
    </button>
  );
}
