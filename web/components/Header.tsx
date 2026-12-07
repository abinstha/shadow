import Link from "next/link";
import { FaucetButton } from "./FaucetButton";
import { ThemeToggle } from "./ThemeToggle";
import { WalletButton } from "./WalletButton";

export function Header() {
  return (
    <header className="header">
      <div className="header-inner">
        <Link href="/" className="brand">
          Shadow
        </Link>
        <nav className="nav" aria-label="Main">
          <Link href="/">Fade the whales</Link>
          <Link href="/combo/new">Build a combo</Link>
          <Link href="/portfolio">Portfolio</Link>
          <Link href="/why">Why it can&apos;t be gamed</Link>
        </nav>
        <div className="header-actions">
          <span className="badge" title="Shadow runs on Solana devnet with test USDC">
            devnet
          </span>
          <FaucetButton />
          <ThemeToggle />
          <WalletButton />
        </div>
      </div>
    </header>
  );
}
