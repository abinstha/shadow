import s from "./Avatars.module.css";

/** Stable two-tone gradient for a wallet or trader key (no images to load). */
export function keyGradient(key: string): string {
  const hue = [...key].reduce((h, c) => (h * 31 + c.charCodeAt(0)) % 360, 7);
  return `linear-gradient(135deg, hsl(${hue} 70% 60%), hsl(${(hue + 60) % 360} 70% 45%))`;
}

/** Overlapping avatars for up to `max` keys, then "+N". */
export function Avatars({ keys, max = 4, label }: { keys: string[]; max?: number; label?: string }) {
  const extra = keys.length - max;
  return (
    <span className={s.avs} role={label ? "img" : undefined} aria-label={label} aria-hidden={label ? undefined : true}>
      {keys.slice(0, max).map((k) => (
        <span key={k} style={{ background: keyGradient(k) }} />
      ))}
      {extra > 0 && <em>+{extra}</em>}
    </span>
  );
}
