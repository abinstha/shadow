"use client";

import Link from "next/link";
import type { ComboSummary } from "@/lib/api";
import { formatReturn, formatTs } from "@/lib/format";
import { useComboOnChain } from "@/lib/useChain";
import { formatCountdown } from "@/lib/useNow";
import { ComboBetPanel } from "./ComboBetPanel";

const retClass = (r: bigint | null) => (r === null ? "" : r > 0n ? "up" : r < 0n ? "down" : "");
const minutes = (c: ComboSummary) => `${Math.round((c.endTs - c.startTs) / 60)} min`;

/** One preset combo on the front page: its live round and the next round to bet on. */
export function ComboCard({
  name,
  next,
  live,
  now,
}: {
  name: string;
  next: ComboSummary | null;
  live: ComboSummary | null;
  now: number | null;
}) {
  const chain = useComboOnChain(next?.round ?? null);
  const members = (next ?? live)?.members.length;
  return (
    <section className="card combo-card stack" style={{ gap: "0.6rem" }} aria-label={`${name} combo`}>
      <div>
        <h2 style={{ marginBottom: "0.1rem" }}>{name}</h2>
        <p className="small muted" style={{ margin: 0 }}>
          {members === undefined ? "No round from the keeper yet." : `${members} Phoenix traders, equal weight.`}
        </p>
      </div>
      <div className="countdowns">
        <div className="countdown">
          <div className="stat-label">Live return</div>
          <div className={`stat-value ${retClass(live?.liveReturn ?? null)}`}>
            {live ? (live.liveReturn === null ? "–" : formatReturn(live.liveReturn)) : "no live round"}
          </div>
          {live && now !== null && (
            <div className="small muted">
              {live.endTs > now ? `ends in ${formatCountdown(live.endTs - now)}` : "settling…"} ·{" "}
              <Link href={`/combo/${live.round}`}>watch</Link>
            </div>
          )}
        </div>
        <div className="countdown">
          <div className="stat-label">Next round starts in</div>
          <div className="stat-value">
            {now === null ? "…" : next ? formatCountdown(next.startTs - now) : "no open round"}
          </div>
          {next && (
            <div className="small muted">
              {formatTs(next.startTs)} · runs {minutes(next)}
            </div>
          )}
        </div>
      </div>
      {next ? (
        <>
          <ComboBetPanel chain={chain.data} chainError={chain.error} now={now} idPrefix={`preset-${name.replace(/\W+/g, "-")}`} />
          <Link href={`/combo/${next.round}`} className="small">
            Members, chart and share link →
          </Link>
        </>
      ) : (
        <p className="small muted" style={{ margin: 0 }}>
          The keeper opens a {name} round every period. None is open right now.
        </p>
      )}
    </section>
  );
}
