import type { CSSProperties } from "react";

/** One grey placeholder shape. Width/height in px or any CSS length. */
export function Bar({ w, h = 12, r, style }: { w: number | string; h?: number | string; r?: number; style?: CSSProperties }) {
  return <span className="sk" style={{ width: w, height: h, borderRadius: r, ...style }} aria-hidden="true" />;
}

/** n placeholder list rows: optional avatar, a name, a value on the right.
 *  `className` gives each row its height, padding and border so it sits exactly where a real row will. */
export function SkRows({ n, className, avatar = false }: { n: number; className: string; avatar?: boolean }) {
  return Array.from({ length: n }, (_, i) => (
    <div key={i} className={`sk-row ${className}`} aria-hidden="true">
      {avatar && <Bar w={24} h={24} r={12} />}
      <Bar w={`${32 - (i % 3) * 6}%`} />
      <Bar w={56} />
    </div>
  ));
}
