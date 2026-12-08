import { Button } from "../ui/Button";
import { Chevron } from "../ui/icons";
import s from "./Sections.module.css";

const STEPS = [
  ["Pick a combo", "A group of top Phoenix traders."],
  ["Back or Fade", "Back if they gain. Fade if they lose."],
  ["Paid when it ends", "Most you can lose is your stake."],
];

const FAIR = [
  ["Profit and loss is ignored", "Only position sizes and price moves count."],
  ["Moves are clipped", "Price moves count at most ±5% per step. Positions count two steps late."],
  ["Payout is capped", "0 to 2× your stake. Unmatched stake is refunded."],
];

const QA = [
  ["Is this real money?", "No. Test USDC on Solana devnet. The trader data is real, from Phoenix mainnet."],
  ["Who takes the other side?", "Other players. A house bot tops up the thinner side. Anything still unmatched is refunded."],
  ["What's the most I can lose?", "Your stake. No liquidation, no funding."],
  ["Can a whale game their own combo?", "Not easily. Positions count late, price moves are capped, and a combo needs 5 different traders."],
  ["What if the keeper bot stops?", "Anyone can end the round. Everyone claims their full stake back."],
];

export function HowItWorks() {
  return (
    <section id="how" className="card section" aria-labelledby="how-h">
      <h2 className="h2" id="how-h">How it works</h2>
      <div className={s.how}>
        {STEPS.map(([h, p], i) => (
          <article key={h}>
            <span className={s.no}>{i + 1}</span>
            <h3>{h}</h3>
            <p>{p}</p>
          </article>
        ))}
      </div>
    </section>
  );
}

export function Fair() {
  return (
    <section id="fair" className="card section" aria-labelledby="fair-h">
      <h2 className="h2" id="fair-h">Why it&apos;s fair</h2>
      <div className={s.fair}>
        {FAIR.map(([h, p]) => (
          <article key={h}>
            <h3>{h}</h3>
            <p>{p}</p>
          </article>
        ))}
      </div>
      <p className={s.note}>One trust point: our keeper bot posts trader positions and prices. The program checks them.</p>
    </section>
  );
}

export function Faq() {
  return (
    <section id="faq" className="card section" aria-labelledby="faq-h">
      <h2 className="h2" id="faq-h">FAQ</h2>
      <div className={s.acc}>
        {QA.map(([q, a]) => (
          <details key={q}>
            <summary>{q}</summary>
            <p>{a}</p>
          </details>
        ))}
      </div>
    </section>
  );
}

export function EndCta() {
  return (
    <section className={`card ${s.end}`} aria-label="Get started">
      <h2>Ready to pick a side?</h2>
      <Button href="/explore">
        Launch app <Chevron />
      </Button>
    </section>
  );
}
