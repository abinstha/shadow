import Link from "next/link";
import { Button } from "../ui/Button";
import { Chevron } from "../ui/icons";
import { Demo } from "./Demo";
import s from "./Hero.module.css";

export function Hero() {
  return (
    <section className={`card ${s.hero}`} aria-labelledby="hero-title">
      <div>
        <span className="kicker">
          <span className="dot" />
          Solana devnet · test money
        </span>
        <h1 id="hero-title">Bet on traders, not tokens.</h1>
        <p className="lead">Back or Fade top Phoenix traders in 5-minute rounds.</p>
        <div className={s.ctas}>
          <Button href="/explore">
            Launch app <Chevron />
          </Button>
          <Link href="#how" className={s.link}>How it works</Link>
        </div>
      </div>
      <Demo />
    </section>
  );
}
