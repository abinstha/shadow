"use client";

import Link from "next/link";
import { useMemo } from "react";
import { api } from "@/lib/api";
import { FEATURED_INDEX_ID, STEP_SECS } from "@/lib/config";
import { INDEX_DECIMALS, formatBpsChange, formatIndex, formatReturn } from "@/lib/format";
import { usePoll } from "@/lib/usePoll";
import { BetPanel } from "./BetPanel";
import { LineChart, toSeriesPoints, type ChartSeries } from "./LineChart";
import { liveReturn, liveRoundEndingFirst } from "@/lib/rounds";
import { ErrorBox, Loading } from "./Status";
import { WalletBanner } from "./WalletBanner";
import { ComboCard } from "./ComboCard";
import { pickPresetRounds } from "@/lib/combo";
import { useNow } from "@/lib/useNow";

const POLL_MS = STEP_SECS * 1000;
const CHART_SECS = 2 * 60 * 60;
const formatIndexNumber = (v: number) => v.toFixed(4);
const changeClass = (v: number | bigint | null) => (v === null ? "" : v > 0 ? "up" : v < 0 ? "down" : "");

export function HomeView() {
  return (
    <div className="stack">
      <section className="hero hero-whales">
        <h1>Fade the whales.</h1>
        <p className="muted" style={{ maxWidth: "62ch" }}>
          Pick a group of top Phoenix traders and bet against them, or ride with them. Short rounds: deposit, watch the
          round settle, claim, all in one sitting. <strong>Max loss = your stake.</strong>{" "}
          <Link href="/why">Why it can&apos;t be gamed →</Link>
        </p>
      </section>

      <WalletBanner />

      <PresetCombos />

      <section className="card build-cta">
        <div>
          <h2 style={{ marginBottom: "0.25rem" }}>Your own combo</h2>
          <p className="small muted" style={{ margin: 0 }}>
            Pick 5 to 10 of the top 20 traders, a length and a start. Share the link, then Back or Fade it.
          </p>
        </div>
        <Link href="/combo/new" className="btn btn-primary btn-big">
          Build your own combo
        </Link>
      </section>

      <FeaturedIndex />
    </div>
  );
}

/** Preset combo cards (Top 10, Top 5, Biggest longs, Biggest shorts) from GET /combos. */
function PresetCombos() {
  const now = useNow();
  const open = usePoll("combos:open", (s) => api.combos("open", s), POLL_MS);
  const live = usePoll("combos:live", (s) => api.combos("live", s), POLL_MS);
  const presets = open.data && live.data && now !== null ? pickPresetRounds(open.data, live.data, now) : null;
  return (
    <section className="stack" style={{ gap: "0.75rem" }} aria-labelledby="presets-title">
      <h2 id="presets-title" style={{ margin: 0 }}>
        Preset combos
      </h2>
      <p className="small muted" style={{ margin: 0 }}>
        <strong>Back</strong> wins when the combo rises, <strong>Fade</strong> wins when it falls. Payout on matched stake:
        Back × (1 + 5r), Fade × (1 − 5r), between 0 and 2×. A house wallet may join the thin side; each book shows how much
        it matched.
      </p>
      <ErrorBox error={open.error} />
      <ErrorBox error={live.error} />
      {(open.loading || live.loading) && <Loading what="combos" />}
      {presets && (
        <div className="combo-cards">
          {presets.map((p) => (
            <ComboCard key={p.name} name={p.name} next={p.next} live={p.live} now={now} />
          ))}
        </div>
      )}
    </section>
  );
}

/** The Index-1 card (round 2 flow), shown when the API serves the featured index. */
function FeaturedIndex() {
  const id = FEATURED_INDEX_ID;
  const indexes = usePoll("indexes", (s) => api.indexes(s), POLL_MS);
  const index = indexes.data?.find((ix) => ix.id === id);
  const rounds = usePoll(index ? `rounds:${id}` : null, (s) => api.rounds(id, s), POLL_MS);
  const history = usePoll(
    index ? `history2h:${id}` : null,
    (s) => {
      const to = Math.floor(Date.now() / 1000);
      return api.indexHistory(id, to - CHART_SECS, to, s);
    },
    POLL_MS,
  );

  const chart = useMemo((): { series?: ChartSeries[]; error?: string } => {
    if (!history.data) return {};
    try {
      const points = toSeriesPoints(history.data, (p) => p.ts, (p) => Number(p.value) / 10 ** INDEX_DECIMALS, "index history");
      return { series: [{ name: "Index value", colorVar: "--series-1", points }] };
    } catch (e) {
      return { error: e instanceof Error ? e.message : String(e) };
    }
  }, [history.data]);

  const live = rounds.data ? liveRoundEndingFirst(rounds.data) : null;
  const sinceStart = live?.startValue != null && index ? liveReturn(live.startValue, index.value) : null;

  return (
    <>
      <ErrorBox error={indexes.error} />
      {indexes.loading && <Loading what="index" />}
      {indexes.data && !index && (
        <p className="small muted" style={{ margin: 0 }}>
          Classic index: &quot;{id}&quot; is not in GET /indexes, so its card is hidden. The API has:{" "}
          {indexes.data.map((ix) => `${ix.id} (${ix.name})`).join(", ") || "no indexes"}.
        </p>
      )}

      {index && (
        <section className="card feature" aria-labelledby="featured-title">
          <div className="stack" style={{ gap: "0.75rem" }}>
            <div>
              <h2 id="featured-title" style={{ marginBottom: "0.25rem" }}>
                {index.name}
              </h2>
              <p className="small muted" style={{ margin: 0 }}>
                {index.members.length} Phoenix traders, ranked by net directional exposure, one account per owner. Index
                updates every {STEP_SECS} s from their SOL, BTC and ETH positions.
              </p>
            </div>
            <div className="row" style={{ alignItems: "baseline" }}>
              <span className="big-value">{formatIndex(index.value)}</span>
              <span className={changeClass(index.change24hBps)}>24h {formatBpsChange(index.change24hBps)}</span>
              {sinceStart !== null && (
                <span className={changeClass(sinceStart)}>live round {formatReturn(sinceStart)}</span>
              )}
            </div>
            <ErrorBox error={history.error ?? chart.error} />
            {chart.series && chart.series[0].points.length > 0 && (
              <LineChart series={chart.series} format={formatIndexNumber} className="chart chart-sm" label="Index value, last 2 hours" />
            )}
            {chart.series && chart.series[0].points.length === 0 && <p className="muted">No steps in the last 2 hours.</p>}
            <ul className="small" style={{ margin: 0, paddingLeft: "1.1rem" }}>
              <li>
                <strong>Back</strong> wins when the index rises, <strong>Fade</strong> wins when it falls.
              </li>
              <li>Payout on matched stake: Back × (1 + 5r), Fade × (1 − 5r), between 0 and 2×.</li>
              <li>A house wallet joins the thin side so a lone bet can be matched. The book shows how much it matched.</li>
            </ul>
            <Link href={`/index/${encodeURIComponent(index.id)}`}>Rounds, members and your claims →</Link>
          </div>
          <div>
            <ErrorBox error={rounds.error} />
            <BetPanel indexId={index.id} rounds={rounds.data} />
          </div>
        </section>
      )}
    </>
  );
}
