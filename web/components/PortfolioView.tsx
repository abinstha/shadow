"use client";

import Link from "next/link";
import { formatReturn, formatTs, formatUsdc, shortKey } from "@/lib/format";
import { claim, claimCombo, positionClaimAmount } from "@/lib/program";
import { explorerAddressUrl } from "@/lib/solana";
import { useCtx, useMyComboPositions, useMyPositions } from "@/lib/useChain";
import { ActionButton } from "./ActionButton";
import { ErrorBox, Loading } from "./Status";
import { WalletBanner } from "./WalletBanner";

/** The connected wallet's positions, read from devnet, with claim buttons. */
export function PortfolioView() {
  const ctx = useCtx();
  const mine = useMyPositions();
  const combos = useMyComboPositions();

  if (!mine.owner) {
    return (
      <div className="stack">
        <h1>Portfolio</h1>
        <WalletBanner />
      </div>
    );
  }
  const owner = mine.owner.toBase58();
  const rows = [...(mine.data ?? [])].sort((a, b) => (b.round?.startTs ?? 0) - (a.round?.startTs ?? 0));

  return (
    <div className="stack">
      <section>
        <h1>Portfolio</h1>
        <p className="mono small" style={{ overflowWrap: "anywhere" }}>
          <a href={explorerAddressUrl(owner)} target="_blank" rel="noreferrer">
            {owner}
          </a>
        </p>
      </section>
      <WalletBanner />
      <section className="card">
        <h2>Combo positions</h2>
        <ErrorBox error={combos.error} />
        {combos.loading && <Loading what="combo positions" />}
        {combos.data && combos.data.length === 0 && (
          <p className="muted">
            No combo positions yet. <Link href="/combo/new">Build a combo</Link> or bet on a preset on the front page.
          </p>
        )}
        {combos.data && combos.data.length > 0 && (
          <div className="table-wrap">
            <table>
              <thead>
                <tr>
                  <th>Combo</th>
                  <th>Start</th>
                  <th>Status</th>
                  <th>Side</th>
                  <th className="num">Deposit</th>
                  <th className="num">Return</th>
                  <th className="num">Gets on claim</th>
                  <th>Claim</th>
                </tr>
              </thead>
              <tbody>
                {[...combos.data]
                  .sort((a, b) => (b.round?.startTs ?? 0) - (a.round?.startTs ?? 0))
                  .map(({ position: p, round: r }) => (
                    <tr key={p.address.toBase58()}>
                      <td>
                        <Link href={`/combo/${p.round.toBase58()}`} className="mono" title={p.round.toBase58()}>
                          {shortKey(p.round.toBase58())}
                        </Link>
                        {r && <span className="small muted"> · {r.members.length} traders</span>}
                      </td>
                      <td>{r ? formatTs(r.startTs) : "?"}</td>
                      <td>
                        {r ? (
                          <span className={`badge badge-${r.status}`}>{r.refundOnly ? "refund only" : r.status}</span>
                        ) : (
                          <span className="down small">round account missing</span>
                        )}
                      </td>
                      <td>{p.side === "back" ? "Back" : "Fade"}</td>
                      <td className="num">{formatUsdc(p.amount)}</td>
                      <td className="num">{r?.status === "settled" && !r.refundOnly ? formatReturn(r.finalReturn) : "–"}</td>
                      <td className="num">{r?.status === "settled" ? formatUsdc(positionClaimAmount(r, p)) : "after settle"}</td>
                      <td>
                        {p.claimed ? (
                          <span className="muted">claimed</span>
                        ) : r?.status === "settled" ? (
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
        <h2>Index positions on devnet</h2>
        <ErrorBox error={mine.error} />
        {mine.loading && <Loading what="positions" />}
        {mine.data && mine.data.length === 0 && <p className="muted">No positions yet.</p>}
        {rows.length > 0 && (
          <div className="table-wrap">
            <table>
              <thead>
                <tr>
                  <th>Round start</th>
                  <th>Status</th>
                  <th>Side</th>
                  <th className="num">Deposit</th>
                  <th className="num">Gets on claim</th>
                  <th>Claim</th>
                </tr>
              </thead>
              <tbody>
                {rows.map(({ position: p, round: r }) => (
                  <tr key={p.address.toBase58()}>
                    <td>
                      {r ? formatTs(r.startTs) : "?"}{" "}
                      <a href={explorerAddressUrl(p.round.toBase58())} target="_blank" rel="noreferrer" className="small">
                        round ↗
                      </a>
                    </td>
                    <td>
                      {r ? (
                        <span className={`badge badge-${r.status}`}>{r.refundOnly ? "refund only" : r.status}</span>
                      ) : (
                        <span className="down small">round account missing</span>
                      )}
                    </td>
                    <td>{p.side === "back" ? "Back" : "Fade"}</td>
                    <td className="num">{formatUsdc(p.amount)}</td>
                    <td className="num">{r?.status === "settled" ? formatUsdc(positionClaimAmount(r, p)) : "after settle"}</td>
                    <td>
                      {p.claimed ? (
                        <span className="muted">claimed</span>
                      ) : r?.status === "settled" ? (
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
                        <span className="muted small">after settle</span>
                      )}
                    </td>
                  </tr>
                ))}
              </tbody>
            </table>
          </div>
        )}
        <p className="small muted" style={{ marginTop: "0.75rem" }}>
          Matched stake is fixed when the round starts; the rest is refunded. After settlement, Claim sends payout plus
          refund to your wallet.
        </p>
      </section>
    </div>
  );
}
