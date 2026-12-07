"use client";

import Link from "next/link";
import { useMemo, useState } from "react";
import { useParams } from "next/navigation";
import { api, type Round, type Trader } from "@/lib/api";
import { STEP_SECS, indexChainIds } from "@/lib/config";
import {
  INDEX_DECIMALS,
  formatBpsChange,
  formatIndex,
  formatReturn,
  formatTs,
  formatUsd,
  formatUsdc,
  formatWeight,
  shortKey,
} from "@/lib/format";
import { PHOENIX_LEADERBOARD_URL, phoenixTraderUrl } from "@/lib/phoenix";
import { claim, positionClaimAmount, roundAddress } from "@/lib/program";
import { apiIdForRoute, onChainIndexId } from "@/lib/solana";
import { useCtx, useMyPositions, type MyPosition } from "@/lib/useChain";
import { usePoll } from "@/lib/usePoll";
import { ActionButton } from "./ActionButton";
import { BetPanel } from "./BetPanel";
import { LineChart, toSeriesPoints, type ChartSeries } from "./LineChart";
import { liveReturn } from "@/lib/rounds";
import { ErrorBox, Loading } from "./Status";
import { WalletBanner } from "./WalletBanner";

const DAY_SECS = 24 * 60 * 60;
const POLL_MS = STEP_SECS * 1000;
const ROUNDS_SHOWN = 12;
const formatIndexNumber = (v: number) => v.toFixed(4); // chart axis only

function roundLength(r: Round): string {
  const m = Math.round((r.endTs - r.startTs) / 60);
  return m >= 60 && m % 60 === 0 ? `${m / 60} h` : `${m} min`;
}

export function IndexView() {
  const params = useParams<{ id: string }>();
  const [showAllRounds, setShowAllRounds] = useState(false);
  const routeId = decodeURIComponent(params.id);
  const ctx = useCtx();
  const mine = useMyPositions();

  const indexes = usePoll("indexes", (s) => api.indexes(s), POLL_MS);
  // The route takes an API id ("top10-phoenix") or a mapped on-chain id ("1").
  const { id, mapError } = useMemo(() => {
    if (!indexes.data) return { id: routeId, mapError: null };
    try {
      const resolved = apiIdForRoute(routeId, indexes.data.map((ix) => ix.id), indexChainIds());
      return { id: resolved ?? routeId, mapError: null };
    } catch (e) {
      return { id: routeId, mapError: e instanceof Error ? e.message : String(e) };
    }
  }, [routeId, indexes.data]);
  const index = indexes.data?.find((ix) => ix.id === id);
  const history = usePoll(
    index ? `history:${id}` : null,
    (s) => {
      const to = Math.floor(Date.now() / 1000);
      return api.indexHistory(id, to - DAY_SECS, to, s);
    },
    POLL_MS,
  );
  const rounds = usePoll(index ? `rounds:${id}` : null, (s) => api.rounds(id, s), POLL_MS);
  const members = index?.members ?? [];
  const traders = usePoll(
    index ? `members:${members.join(",")}` : null,
    (s) => Promise.allSettled(members.map((m) => api.trader(m, s))),
    POLL_MS,
  );

  const chart = useMemo((): { series?: ChartSeries[]; error?: string } => {
    if (!history.data) return {};
    try {
      const points = toSeriesPoints(
        history.data,
        (p) => p.ts,
        (p) => Number(p.value) / 10 ** INDEX_DECIMALS,
        `index ${id} history`,
      );
      return { series: [{ name: "Index value", colorVar: "--series-1", points }] };
    } catch (e) {
      return { error: e instanceof Error ? e.message : String(e) };
    }
  }, [history.data, id]);

  // Round address per API round, to join the wallet's on-chain positions.
  const { addressOf, chainError } = useMemo(() => {
    try {
      const chainId = onChainIndexId(id, indexChainIds());
      return { addressOf: (r: Round) => roundAddress(chainId, r.startTs).toBase58(), chainError: null };
    } catch (e) {
      return { addressOf: null, chainError: e instanceof Error ? e.message : String(e) };
    }
  }, [id]);
  const myByRound = useMemo(() => {
    const m = new Map<string, MyPosition[]>();
    for (const p of mine.data ?? []) {
      const k = p.position.round.toBase58();
      m.set(k, [...(m.get(k) ?? []), p]);
    }
    return m;
  }, [mine.data]);

  if (mapError) return <ErrorBox error={mapError} />;
  if (indexes.data && !index) {
    return (
      <ErrorBox
        error={`Index "${routeId}" was not found in GET /indexes (API ids: ${indexes.data.map((ix) => ix.id).join(", ") || "none"}).`}
      />
    );
  }

  // Open first, then live, then settled; newest first inside each group.
  const order = { open: 0, live: 1, settled: 2 } as const;
  const sortedRounds = [...(rounds.data ?? [])].sort(
    (a, b) => order[a.status] - order[b.status] || b.startTs - a.startTs,
  );
  const shownRounds = showAllRounds ? sortedRounds : sortedRounds.slice(0, ROUNDS_SHOWN);

  return (
    <div className="stack">
      <ErrorBox error={indexes.error} />
      {indexes.loading && <Loading what="index" />}
      {index && (
        <section>
          <h1>{index.name}</h1>
          <p className="muted">
            Value <strong className="mono">{formatIndex(index.value)}</strong> · 24h{" "}
            <span className={(index.change24hBps ?? 0) > 0 ? "up" : (index.change24hBps ?? 0) < 0 ? "down" : ""}>
              {formatBpsChange(index.change24hBps)}
            </span>{" "}
            · {index.members.length} members · updates every {STEP_SECS} s
          </p>
        </section>
      )}

      <WalletBanner />

      <div className="grid-2">
        <section className="card">
          <h2>Index value, last 24 hours</h2>
          <ErrorBox error={history.error ?? chart.error} />
          {history.loading && <Loading what="history" />}
          {chart.series && chart.series[0].points.length === 0 && <p className="muted">No steps in the last 24 hours.</p>}
          {chart.series && chart.series[0].points.length > 0 && (
            <LineChart series={chart.series} format={formatIndexNumber} label={`Index ${id} value over 24 hours`} />
          )}
        </section>
        <section className="card" aria-labelledby="bet-title">
          <h2 id="bet-title">Back or Fade</h2>
          <BetPanel indexId={id} rounds={rounds.data} />
        </section>
      </div>

      <section className="card">
        <h2>Rounds</h2>
        <ErrorBox error={rounds.error} />
        <ErrorBox error={mine.error ? `Your positions: ${mine.error}` : undefined} />
        {chainError && <p className="small muted">{chainError} Your positions are not shown here.</p>}
        {rounds.loading && <Loading what="rounds" />}
        {rounds.data && rounds.data.length === 0 && <p className="muted">No rounds yet.</p>}
        {shownRounds.length > 0 && (
          <div className="table-wrap">
            <table>
              <thead>
                <tr>
                  <th>Start</th>
                  <th>Status</th>
                  <th className="num">Length</th>
                  <th className="num">Back</th>
                  <th className="num">Fade</th>
                  <th className="num">Matched</th>
                  <th className="num">Return</th>
                  <th>Your position</th>
                </tr>
              </thead>
              <tbody>
                {shownRounds.map((r) => {
                  const ret =
                    r.status === "settled"
                      ? r.finalReturn
                      : r.status === "live" && r.startValue !== null && index
                        ? liveReturn(r.startValue, index.value)
                        : null;
                  const my = addressOf ? (myByRound.get(addressOf(r)) ?? []) : [];
                  return (
                    <tr key={r.roundId}>
                      <td>{formatTs(r.startTs)}</td>
                      <td>
                        <span className={`badge badge-${r.status}`}>{r.status}</span>
                      </td>
                      <td className="num">{roundLength(r)}</td>
                      <td className="num">{formatUsdc(r.backTotal)}</td>
                      <td className="num">{formatUsdc(r.fadeTotal)}</td>
                      <td className="num">{r.status === "open" ? "at start" : formatUsdc(r.matchedTotal)}</td>
                      <td className={`num ${ret === null ? "" : ret > 0n ? "up" : ret < 0n ? "down" : ""}`}>
                        {ret === null ? "–" : `${formatReturn(ret)}${r.status === "live" ? " now" : ""}`}
                      </td>
                      <td>
                        {!mine.owner ? (
                          <span className="muted small">connect wallet</span>
                        ) : my.length === 0 ? (
                          <span className="muted small">–</span>
                        ) : (
                          <div className="stack" style={{ gap: "0.35rem" }}>
                            {my.map(({ position: p, round: cr }) => (
                              <div key={p.address.toBase58()} className="small">
                                <strong>{p.side === "back" ? "Back" : "Fade"}</strong> {formatUsdc(p.amount)}
                                {cr?.status === "settled" && <> · gets {formatUsdc(positionClaimAmount(cr, p))}</>}
                                {cr?.refundOnly && <> (refund only)</>}{" "}
                                {p.claimed ? (
                                  <span className="muted">· claimed</span>
                                ) : cr?.status === "settled" ? (
                                  <ActionButton
                                    className="btn-primary"
                                    doneLabel="Claimed"
                                    disabled={!ctx}
                                    run={async () => {
                                      if (!ctx) throw new Error("Connect a wallet first.");
                                      return claim(ctx, { round: p.round, side: p.side });
                                    }}
                                  >
                                    Claim
                                  </ActionButton>
                                ) : (
                                  <span className="muted">· claim after settle</span>
                                )}
                              </div>
                            ))}
                          </div>
                        )}
                      </td>
                    </tr>
                  );
                })}
              </tbody>
            </table>
          </div>
        )}
        {sortedRounds.length > ROUNDS_SHOWN && (
          <button style={{ marginTop: "0.75rem" }} onClick={() => setShowAllRounds((v) => !v)}>
            {showAllRounds ? "Show fewer rounds" : `Show all ${sortedRounds.length} rounds`}
          </button>
        )}
        <p className="small muted" style={{ marginTop: "0.75rem", marginBottom: 0 }}>
          Round totals come from the read API. Your positions and claim amounts are read from devnet.
        </p>
      </section>

      <section className="card">
        <h2>Members</h2>
        <p className="small muted">
          Members freeze at round start. Weights per asset: 1.00x = 10,000 bps. &quot;Trade like this&quot; opens the
          trader&apos;s portfolio on Phoenix when the API sends the owner wallet; otherwise it opens the Phoenix leaderboard.
        </p>
        <ErrorBox error={traders.error} />
        {index && (
          <div className="table-wrap">
            <table>
              <thead>
                <tr>
                  <th>Trader</th>
                  <th className="num">Equity</th>
                  <th className="num">SOL</th>
                  <th className="num">BTC</th>
                  <th className="num">ETH</th>
                  <th>On Phoenix</th>
                </tr>
              </thead>
              <tbody>
                {index.members.map((m, i) => {
                  const res = traders.data?.[i];
                  const t: Trader | undefined = res?.status === "fulfilled" ? res.value : undefined;
                  const url = phoenixTraderUrl(t?.authority ?? null);
                  return (
                    <tr key={m}>
                      <td>
                        <Link href={`/trader/${m}`} className="mono" title={m}>
                          {shortKey(m)}
                        </Link>
                        {res?.status === "rejected" && (
                          <div className="small down">{String(res.reason instanceof Error ? res.reason.message : res.reason)}</div>
                        )}
                      </td>
                      <td className="num">{t ? formatUsd(t.equity) : "–"}</td>
                      {[0, 1, 2].map((k) => (
                        <td key={k} className="num">
                          {t ? formatWeight(t.weightsBps[k]) : "–"}
                        </td>
                      ))}
                      <td>
                        {url ? (
                          <a href={url} target="_blank" rel="noreferrer">
                            Trade like this on Phoenix ↗
                          </a>
                        ) : (
                          <a href={PHOENIX_LEADERBOARD_URL} target="_blank" rel="noreferrer" title="No owner wallet from the API: opens the Phoenix leaderboard">
                            Trade like this on Phoenix ↗ <span className="muted small">(leaderboard)</span>
                          </a>
                        )}
                      </td>
                    </tr>
                  );
                })}
              </tbody>
            </table>
          </div>
        )}
      </section>
    </div>
  );
}
