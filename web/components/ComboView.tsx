"use client";

import Link from "next/link";
import { useMemo } from "react";
import { useParams } from "next/navigation";
import { PublicKey } from "@solana/web3.js";
import { api } from "@/lib/api";
import { directionOf } from "@/lib/combo";
import { ASSETS, STEP_SECS } from "@/lib/config";
import { INDEX_DECIMALS, formatIndex, formatReturn, formatTs, formatUsd, formatUsdc, formatWeight, shortKey } from "@/lib/format";
import { claimCombo, positionClaimAmount, roundMatchedTotal } from "@/lib/program";
import { matchedAmount } from "@/lib/shadowMath";
import { explorerAddressUrl } from "@/lib/solana";
import { useComboOnChain, useCtx, useFeed } from "@/lib/useChain";
import { formatCountdown, useNow } from "@/lib/useNow";
import { usePoll } from "@/lib/usePoll";
import { ActionButton } from "./ActionButton";
import { ComboBetPanel } from "./ComboBetPanel";
import { LineChart, toSeriesPoints, type ChartSeries } from "./LineChart";
import { ErrorBox, Loading } from "./Status";
import { WalletBanner } from "./WalletBanner";

const POLL_MS = STEP_SECS * 1000;
const retClass = (r: bigint | null) => (r === null ? "" : r > 0n ? "up" : r < 0n ? "down" : "");
const formatIndexNumber = (v: number) => v.toFixed(4); // chart axis only

function parseRound(raw: string): { key: string | null; error: string | null } {
  try {
    return { key: new PublicKey(raw).toBase58(), error: null };
  } catch {
    return { key: null, error: `"${raw}" is not a combo round address.` };
  }
}

/** /combo/[round]: members, replay chart, totals, your position, Back/Fade before start, Claim after settle. */
export function ComboView() {
  const params = useParams<{ round: string }>();
  const { key, error: keyError } = parseRound(decodeURIComponent(params.round));
  const ctx = useCtx();
  const now = useNow();
  const chain = useComboOnChain(key);
  const feed = useFeed();
  const summary = usePoll(key ? `combo-api:${key}` : null, (s) => api.combo(key ?? "", s), POLL_MS);
  const history = usePoll(key ? `combo-history:${key}` : null, (s) => api.comboHistory(key ?? "", s), POLL_MS);
  const universe = usePoll("universe", (s) => api.universe(s), POLL_MS);

  const chart = useMemo((): { series?: ChartSeries[]; error?: string } => {
    if (!history.data) return {};
    try {
      const points = toSeriesPoints(history.data, (p) => p.ts, (p) => Number(p.value) / 10 ** INDEX_DECIMALS, "combo replay");
      return { series: [{ name: "Combo value", colorVar: "--series-1", points }] };
    } catch (e) {
      return { error: e instanceof Error ? e.message : String(e) };
    }
  }, [history.data]);

  if (keyError) return <ErrorBox error={keyError} />;
  const round = chain.data?.round ?? null;
  const owner = ctx?.wallet.publicKey ?? null;
  const mine = owner ? (chain.data?.positions ?? []).filter((p) => p.owner.equals(owner)) : [];

  // Members: on-chain slots; trader keys only when the round's universe epoch is the Feed's.
  const sameEpoch = round !== null && feed.data != null && feed.data.universeEpoch === round.universeEpoch;
  const statsByKey = new Map((universe.data ?? []).map((t) => [t.pubkey, t]));

  const ret =
    round?.status === "settled" && !round.refundOnly
      ? round.finalReturn
      : round?.status === "live"
        ? (summary.data?.liveReturn ?? null)
        : null;

  return (
    <div className="stack">
      <section>
        <h1>{summary.data?.name ?? "Custom combo"}</h1>
        <p className="muted" style={{ margin: 0 }}>
          {round ? (
            <>
              <span className={`badge badge-${round.status}`}>{round.refundOnly ? "refund only" : round.status}</span>{" "}
              {round.members.length} traders · {formatTs(round.startTs)} to {formatTs(round.endTs)} ·{" "}
              {now === null
                ? "…"
                : round.status === "open" && now < round.startTs
                  ? `starts in ${formatCountdown(round.startTs - now)}`
                  : round.status === "live" && now < round.endTs
                    ? `ends in ${formatCountdown(round.endTs - now)}`
                    : round.status === "settled"
                      ? "settled"
                      : "waiting for the keeper"}
            </>
          ) : (
            "Reading the round from devnet…"
          )}
        </p>
        {key && (
          <p className="small muted" style={{ margin: "0.25rem 0 0" }}>
            Share: <span className="mono">/combo/{key}</span> ·{" "}
            <a href={explorerAddressUrl(key)} target="_blank" rel="noreferrer">
              round account ↗
            </a>
            {round && (
              <>
                {" "}
                · opened by{" "}
                <a href={explorerAddressUrl(round.opener.toBase58())} target="_blank" rel="noreferrer" className="mono">
                  {shortKey(round.opener.toBase58())} ↗
                </a>
              </>
            )}
          </p>
        )}
      </section>

      <WalletBanner />
      <ErrorBox error={chain.error ? `Round on devnet: ${chain.error}` : undefined} />
      {chain.data && round === null && <ErrorBox error={`No combo round at ${key} on devnet.`} />}

      <div className="grid-2">
        <section className="card">
          <h2>Combo value (replay)</h2>
          <ErrorBox error={history.error ?? chart.error} />
          {history.loading && <Loading what="history" />}
          {chart.series && chart.series[0].points.length === 0 && (
            <p className="muted">No steps yet. The chart starts when the round goes live.</p>
          )}
          {chart.series && chart.series[0].points.length > 0 && (
            <LineChart series={chart.series} format={formatIndexNumber} label="Combo value during the round" />
          )}
          <p className="small muted" style={{ marginBottom: 0 }}>
            Starts at 1.0000. The keeper replays the shared feed for this chart. The on-chain settle is the source of truth.
          </p>
        </section>
        <section className="card stack" style={{ gap: "0.6rem" }}>
          <h2 style={{ margin: 0 }}>Totals</h2>
          {round && (
            <dl className="kv">
              <dt>Back</dt>
              <dd>{formatUsdc(round.backTotal)}</dd>
              <dt>Fade</dt>
              <dd>{formatUsdc(round.fadeTotal)}</dd>
              <dt>Matched</dt>
              <dd>{round.status === "open" ? `${formatUsdc(roundMatchedTotal(round))} if it started now` : formatUsdc(round.matchedTotal)}</dd>
              <dt>{round.status === "settled" ? "Final return" : "Live return"}</dt>
              <dd className={retClass(ret)}>
                {ret === null ? "–" : formatReturn(ret)}
                {round.status === "live" && summary.data?.liveTs != null && (
                  <span className="small muted"> at {formatTs(summary.data.liveTs)}</span>
                )}
              </dd>
              {round.status === "settled" && !round.refundOnly && (
                <>
                  <dt>End value</dt>
                  <dd>{formatIndex(round.endValue)}</dd>
                </>
              )}
              <dt>Positions</dt>
              <dd>{round.positions}</dd>
              <dt>Paid out</dt>
              <dd>{formatUsdc(round.paidOut)}</dd>
            </dl>
          )}
          {round?.refundOnly && <p className="small muted" style={{ margin: 0 }}>Refund only: every deposit is returned in full.</p>}
          <ErrorBox error={summary.error ? `GET /combos/${shortKey(key ?? "")}: ${summary.error}` : undefined} />
        </section>
      </div>

      {round?.status === "open" && (
        <section className="card">
          <h2>Back or Fade</h2>
          <ComboBetPanel chain={chain.data} chainError={undefined} now={now} idPrefix="combo" />
        </section>
      )}

      <section className="card">
        <h2>Your position</h2>
        {!owner && <p className="muted">Connect a wallet to see your position.</p>}
        {owner && round && mine.length === 0 && <p className="muted">You have no position in this round.</p>}
        {round && mine.length > 0 && (
          <div className="table-wrap">
            <table>
              <thead>
                <tr>
                  <th>Side</th>
                  <th className="num">Deposit</th>
                  <th className="num">Matched</th>
                  <th className="num">Gets on claim</th>
                  <th>Claim</th>
                </tr>
              </thead>
              <tbody>
                {mine.map((p) => (
                  <tr key={p.address.toBase58()}>
                    <td>{p.side === "back" ? "Back" : "Fade"}</td>
                    <td className="num">{formatUsdc(p.amount)}</td>
                    <td className="num">
                      {round.refundOnly ? "0 (refund)" : formatUsdc(matchedAmount(p.offset, p.amount, roundMatchedTotal(round)))}
                      {round.status === "open" && " if it started now"}
                    </td>
                    <td className="num">{round.status === "settled" ? formatUsdc(positionClaimAmount(round, p)) : "after settle"}</td>
                    <td>
                      {p.claimed ? (
                        <span className="muted">claimed</span>
                      ) : round.status === "settled" ? (
                        <ActionButton
                          className="btn-primary"
                          doneLabel="Claimed"
                          disabled={!ctx}
                          run={async () => {
                            if (!ctx) throw new Error("Connect a wallet first.");
                            return claimCombo(ctx, { round: p.round, side: p.side });
                          }}
                        >
                          Claim
                        </ActionButton>
                      ) : (
                        <span className="muted small">after settle</span>
                      )}
                    </td>
                  </tr>
                ))}
              </tbody>
            </table>
          </div>
        )}
      </section>

      <section className="card">
        <h2>Members</h2>
        <ErrorBox error={feed.error ? `Feed account: ${feed.error}` : undefined} />
        {round && feed.data != null && !sameEpoch && (
          <p className="small muted">
            This round uses universe epoch {round.universeEpoch.toString()}; the feed now holds epoch{" "}
            {feed.data.universeEpoch.toString()}. Only the slot numbers are known.
          </p>
        )}
        {round && (
          <div className="table-wrap">
            <table>
              <thead>
                <tr>
                  <th className="num">#</th>
                  <th>Trader</th>
                  <th className="num">Equity</th>
                  {ASSETS.map((a) => (
                    <th key={a}>{a}</th>
                  ))}
                </tr>
              </thead>
              <tbody>
                {round.members.map((slot) => {
                  const pk = sameEpoch ? feed.data?.universe[slot]?.toBase58() : undefined;
                  const t = pk ? statsByKey.get(pk) : undefined;
                  return (
                    <tr key={slot}>
                      <td className="num">{slot + 1}</td>
                      <td>
                        {pk ? (
                          <Link href={`/trader/${pk}`} className="mono" title={pk}>
                            {shortKey(pk)}
                          </Link>
                        ) : (
                          <span className="muted">slot {slot}</span>
                        )}
                      </td>
                      <td className="num">
                        {!t ? "–" : t.equity === null ? <span className="muted small">not active</span> : formatUsd(t.equity)}
                      </td>
                      {[0, 1, 2].map((k) => {
                        const w = t?.weightsBps[k];
                        return (
                          <td key={k} className={w === undefined ? "" : w > 0 ? "up" : w < 0 ? "down" : "muted"}>
                            {w === undefined ? "–" : `${directionOf(w)} ${formatWeight(Math.abs(w))}`}
                          </td>
                        );
                      })}
                    </tr>
                  );
                })}
              </tbody>
            </table>
          </div>
        )}
        <p className="small muted" style={{ marginTop: "0.75rem", marginBottom: 0 }}>
          Members are fixed when the round opens. Weights are each trader&apos;s current positions from the read API.
        </p>
      </section>
    </div>
  );
}
