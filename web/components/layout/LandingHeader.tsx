import Link from "next/link";
import { ThemeToggle } from "./ThemeToggle";
import s from "./SiteHeader.module.css";

const LINKS = [
  { href: "#how", label: "How it works" },
  { href: "#fair", label: "Why it's fair" },
  { href: "#faq", label: "FAQ" },
];

export function LandingHeader() {
  return (
    <header className={`${s.header} ${s.landing}`}>
      <Link href="/" className={s.brand}>
        <i aria-hidden="true" />
        Shadow
      </Link>
      <nav className={s.links} aria-label="Sections">
        {LINKS.map((l) => (
          <a key={l.href} href={l.href}>{l.label}</a>
        ))}
      </nav>
      <div className={s.right}>
        <ThemeToggle />
        <Link href="/explore" className={s.cta}>Launch app</Link>
      </div>
    </header>
  );
}
