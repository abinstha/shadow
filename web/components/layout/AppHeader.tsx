"use client";

import Link from "next/link";
import { Suspense } from "react";
import { usePathname } from "next/navigation";
import { ThemeToggle } from "./ThemeToggle";
import { WalletButton } from "./WalletButton";
import { FaucetLink } from "./FaucetLink";
import s from "./SiteHeader.module.css";

const LINKS = [
  { href: "/explore", label: "Explore", on: (p: string) => p.startsWith("/explore") || (p.startsWith("/combo/") && p !== "/combo/new") },
  { href: "/combo/new", label: "Build", on: (p: string) => p === "/combo/new" },
  { href: "/portfolio", label: "Portfolio", on: (p: string) => p.startsWith("/portfolio") },
];

/** Nav links with the current page marked. `path` null = not known yet (prerender): no link marked. */
function Links({ path }: { path: string | null }) {
  return LINKS.map((l) => (
    <Link key={l.href} href={l.href} aria-current={path !== null && l.on(path) ? "page" : undefined}>
      {l.label}
    </Link>
  ));
}

function CurrentLinks() {
  return <Links path={usePathname()} />;
}

export function AppHeader() {
  return (
    <header className={`${s.header} ${s.app}`}>
      <Link href="/explore" className={s.brand}>
        <i aria-hidden="true" />
        Shadow
      </Link>
      <nav className={s.links} aria-label="Main">
        {/* the URL of a dynamic page (/combo/[round]) isn't known at prerender: Next 16 needs a boundary here */}
        <Suspense fallback={<Links path={null} />}>
          <CurrentLinks />
        </Suspense>
      </nav>
      <div className={s.faucet}>
        <FaucetLink />
      </div>
      <div className={s.theme}>
        <ThemeToggle />
      </div>
      <div className={s.wallet}>
        <WalletButton />
      </div>
    </header>
  );
}
