"use client";

import { useMemo } from "react";
import { useParams } from "next/navigation";
import { api } from "@/lib/api";
import { ASSETS, STEP_SECS } from "@/lib/config";
import { USDC_DECIMALS, formatBaseSize, formatUsd, formatWeight } from "@/lib/format";
import { usePoll } from "@/lib/usePoll";
import { LineChart, toSeriesPoints, type ChartSeries } from "./LineChart";
import { ErrorBox, Loading } from "./Status";

const POLL_MS = STEP_SECS * 1000;
const usdAxis = (v: number) => v.toLocaleString(undefined, { maximumFractionDigits: 0 });
const weightAxis = (v: number) => `${v.toFixed(2)}x`;
const COLOR_VARS = ["--series-1", "--series-2", "--series-3"] as const;

export function TraderView() {
  const { pubkey: raw } = useParams<{ pubkey: string }>();
  const pubkey = decodeURIComponent(raw);
  const trader = usePoll(`trader:${pubkey}`, (s) => api.trader(pubkey, s), POLL_MS);
  const history = usePoll(
    `trader-history:${pubkey}`,
    (s) => {
      // Last 24 h: the API rejects ranges over 20,000 rows instead of cutting them.
      const to = Math.floor(Date.now() / 1000);
      return api.traderHistory(pubkey, to - 24 * 60 * 60, to, s);
    },
    POLL_MS,
  );

  const charts = useMemo((): { equity?: ChartSeries[]; weights?: ChartSeries[]; error?: string } => {
    const rows = history.data;
    if (!rows) return {};
    try {
      const equity = toSeriesPoints(rows, (p) => p.ts, (p) => Number(p.equity) / 10 ** USDC_DECIMALS, "equity history");
      const weights = ASSETS.map((asset, k) => ({
        name: asset,
        colorVar: COLOR_VARS[k],
        points: toSeriesPoints(rows, (p) => p.ts, (p) => p.weightsBps[k] / 10_000, `${asset} weight history`),
      }));
      return { equity: [{ name: "Equity", colorVar: "--series-1", points: equity }], weights };
    } catch (e) {
      return { error: e instanceof Error ? e.message : String(e) };
    }
  }, [history.data]);

  return (
    <div className="stack">
      <section>
        <h1>Trader</h1>
        <p className="mono small" style={{ overflowWrap: "anywhere" }}>{pubkey}</p>
        <p className="muted small">View only. You bet on group indexes, not on single traders.</p>
      </section>

      <ErrorBox error={trader.error} />
      {trader.loading && <Loading what="trader" />}
      {trader.data && (
        <section className="card">
          <div className="stats">
            <div>
              <div className="stat-label">Equity</div>
              <div className="stat-value">{formatUsd(trader.data.equity)}</div>
            </div>
            {ASSETS.map((a, k) => (
              <div key={a}>
                <div className="stat-label">{a} weight</div>
                <div className="stat-value">{formatWeight(trader.data!.weightsBps[k])}</div>
              </div>
            ))}
          </div>
        </section>
      )}

      <div className="grid-2" style={{ gridTemplateColumns: "minmax(0,1fr) minmax(0,1fr)" }}>
        <section className="card">
          <h2>Equity (USD), last 24 hours</h2>
          <ErrorBox error={history.error ?? charts.error} />
          {history.loading && <Loading what="history" />}
          {charts.equity && charts.equity[0].points.length === 0 && <p className="muted">No history yet.</p>}
          {charts.equity && charts.equity[0].points.length > 0 && (
            <LineChart series={charts.equity} format={usdAxis} className="chart chart-sm" label="Trader equity over time" />
          )}
        </section>
        <section className="card">
          <h2>Weights (x equity), last 24 hours</h2>
          {charts.weights && charts.weights[0].points.length > 0 && (
            <LineChart series={charts.weights} format={weightAxis} className="chart chart-sm" label="Trader weights per asset over time" />
          )}
        </section>
      </div>

      {trader.data && (
        <section className="card">
          <h2>Positions</h2>
          {trader.data.positions.length === 0 ? (
            <p className="muted">No open positions.</p>
          ) : (
            <div className="table-wrap">
              <table>
                <thead>
                  <tr>
                    <th>Asset</th>
                    <th className="num">Size (+ long, − short)</th>
                    <th className="num">Notional</th>
                  </tr>
                </thead>
                <tbody>
                  {trader.data.positions.map((p, i) => (
                    <tr key={`${p.asset}-${i}`}>
                      <td>{p.asset}</td>
                      <td className="num">{formatBaseSize(p.baseSize)} {p.asset}</td>
                      <td className="num">{formatUsd(p.notional)}</td>
                    </tr>
                  ))}
                </tbody>
              </table>
            </div>
          )}
        </section>
      )}
    </div>
  );
}
