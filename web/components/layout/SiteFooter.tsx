import Link from "next/link";
import s from "./SiteFooter.module.css";

export function SiteFooter() {
  return (
    <footer className={s.footer}>
      <span className={s.brand}>Shadow</span>
      <span>Test money on Solana devnet.</span>
      <nav aria-label="Footer">
        <Link href="/#fair">Why it&apos;s fair</Link>
        <Link href="/explore">Explore</Link>
        <Link href="/combo/new">Build</Link>
        <Link href="/portfolio">Portfolio</Link>
      </nav>
    </footer>
  );
}
