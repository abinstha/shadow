import type { Metadata } from "next";
import { AttackBarChart } from "@/components/AttackBarChart";
import { DESIGNS, SOURCE_FEE0 } from "@/lib/attackData";

export const metadata: Metadata = { title: "Why it can't be gamed · Shadow" };

export default function Why() {
  return (
    <div className="stack" style={{ maxWidth: 860 }}>
      <section className="hero">
        <h1>Why it can&apos;t be gamed</h1>
        <p className="muted">
          A bet on a trader is fair only if the trader cannot steer the result. Two attacks, and what Shadow does about them.
          Numbers come from our attack simulator (<code>simulator/sim.rs</code>).
        </p>
      </section>

      <section className="card">
        <h2>The rules</h2>
        <ul>
          <li>
            <strong>Profit and loss is ignored.</strong> The index reads only position sizes and multiplies them by oracle
            price moves: <code>I_next = I × (1 + Σ w × ρ)</code>. Losing on purpose, paying fees or wash trading does not move
            it.
          </li>
          <li>
            <strong>Step clip:</strong> each 60-second price move counts at most ±5%. In 90 days of 1-minute SOL, BTC and ETH
            data, no move was above 3%.
          </li>
          <li>
            <strong>Leverage taper:</strong> total leverage is capped at <code>min(2x, (0.20 − |r|) / (0.05 × (1 + r)))</code>
            , so the return stays inside ±20% and the payout cap is never hit.
          </li>
          <li>
            <strong>Two-step lag:</strong> weights seen at step k apply from step k+2. A trader cannot react inside a step.
          </li>
          <li>
            <strong>No fees inside the index.</strong> With a 3.5 bps index fee, a churn policy drains the Back side in every
            design. Shadow charges none.
          </li>
          <li>
            <strong>Max loss = your stake.</strong> Payout on matched stake is between 0 and 2×. Unmatched stake is refunded.
          </li>
          <li>
            <strong>Trust point (disclosed):</strong> a keeper posts weights and prices; the program enforces clip, lag, limit
            and a 120 s price age.
          </li>
        </ul>
      </section>

      <section className="card">
        <h2>The clamp attack, measured</h2>
        <p>
          A zero-skill trader bets Fade on his own index and shapes his leverage near the payout cap. The naive design (A)
          pays him extra. Shadow (I) leaves almost nothing.
        </p>
        <AttackBarChart />
        <p className="small muted" style={{ marginTop: "0.5rem" }}>
          The closest simulated design is <strong>I</strong> (<code>{DESIGNS[2].simName}</code>). The simulator uses a one-step
          lag; Shadow uses two. Source: <code>{SOURCE_FEE0}</code>.
        </p>
      </section>
    </div>
  );
}
