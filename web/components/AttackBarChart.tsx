"use client";

import { useState } from "react";
import { ATTACK_EDGE, DESIGNS, SCENARIOS, SOURCE_FEE0 } from "@/lib/attackData";

// Grouped bar chart: attack edge (% of stake) per volatility scenario and payout design.
const W = 640;
const H = 280;
const M = { top: 16, right: 8, bottom: 40, left: 44 };
const Y_MAX = 16;
const TICKS = [0, 4, 8, 12, 16];
const BAR_W = 26;
const GAP = 2;

const plotH = H - M.top - M.bottom;
const plotW = W - M.left - M.right;
const groupW = plotW / SCENARIOS.length;
const y = (v: number) => M.top + plotH - (Math.max(0, v) / Y_MAX) * plotH;

/** Bar with 4px rounded data end, square at the baseline. */
function barPath(x: number, top: number, w: number, base: number): string {
  const h = base - top;
  if (h <= 0) return "";
  const r = Math.min(4, h, w / 2);
  return `M${x},${base} V${top + r} Q${x},${top} ${x + r},${top} H${x + w - r} Q${x + w},${top} ${x + w},${top + r} V${base} Z`;
}

type Hover = { x: number; y: number; text: string } | null;

export function AttackBarChart() {
  const [hover, setHover] = useState<Hover>(null);
  const base = y(0);
  const clusterW = DESIGNS.length * BAR_W + (DESIGNS.length - 1) * GAP;

  return (
    <figure style={{ margin: 0 }}>
      <div className="legend" style={{ marginBottom: "0.5rem" }}>
        {DESIGNS.map((d) => (
          <span key={d.key}>
            <span className="swatch" style={{ background: `var(${d.colorVar})` }} />
            {d.key}: {d.label}
          </span>
        ))}
      </div>
      <div className="table-wrap">
      <div style={{ position: "relative", minWidth: 480 }}>
        <svg
          viewBox={`0 0 ${W} ${H}`}
          width="100%"
          role="img"
          aria-label="Attack edge in percent of stake, by volatility scenario and design. The table below has the same numbers."
          onMouseLeave={() => setHover(null)}
        >
          {TICKS.map((t) => (
            <g key={t}>
              <line x1={M.left} x2={W - M.right} y1={y(t)} y2={y(t)} stroke={t === 0 ? "var(--axis)" : "var(--grid)"} strokeWidth={1} />
              <text x={M.left - 6} y={y(t)} dy="0.32em" textAnchor="end" fontSize={11} fill="var(--text-2)" style={{ fontVariantNumeric: "tabular-nums" }}>
                {t}%
              </text>
            </g>
          ))}
          {SCENARIOS.map((sc, gi) => {
            const x0 = M.left + gi * groupW + (groupW - clusterW) / 2;
            return (
              <g key={sc.key}>
                {DESIGNS.map((d, di) => {
                  const { edge, se } = ATTACK_EDGE[d.key][sc.key];
                  const x = x0 + di * (BAR_W + GAP);
                  const top = y(edge);
                  const text = `${d.key} · ${sc.label}: ${edge.toFixed(2)}% ± ${se.toFixed(2)}`;
                  const showLabel = d.key !== "F"; // selective direct labels: naive and Shadow
                  return (
                    <g key={d.key}>
                      <path d={barPath(x, top, BAR_W, base)} fill={`var(${d.colorVar})`} />
                      {edge === 0 && <rect x={x} y={base - 2} width={BAR_W} height={2} fill={`var(${d.colorVar})`} />}
                      {showLabel && (
                        <text x={x + BAR_W / 2} y={Math.min(top, base - 2) - 4} textAnchor="middle" fontSize={10} fill="var(--text)">
                          {edge.toFixed(edge >= 10 ? 1 : 2)}
                        </text>
                      )}
                      <rect
                        x={x - GAP / 2}
                        y={M.top}
                        width={BAR_W + GAP}
                        height={plotH}
                        fill="transparent"
                        onMouseEnter={() => setHover({ x: ((x + BAR_W / 2) / W) * 100, y: (Math.min(top, base - 2) / H) * 100, text })}
                        onFocus={() => setHover({ x: ((x + BAR_W / 2) / W) * 100, y: (Math.min(top, base - 2) / H) * 100, text })}
                        onBlur={() => setHover(null)}
                        tabIndex={0}
                        aria-label={text}
                      />
                    </g>
                  );
                })}
                <text x={M.left + gi * groupW + groupW / 2} y={H - M.bottom + 18} textAnchor="middle" fontSize={11} fill="var(--text-2)">
                  {sc.label}
                </text>
              </g>
            );
          })}
        </svg>
        {hover && (
          <div className="bar-tooltip" style={{ left: `${hover.x}%`, top: `${hover.y}%` }}>
            {hover.text}
          </div>
        )}
      </div>
      </div>
      <figcaption className="small muted">
        Attack edge = expected Fade payout above fair, in % of stake, for the best zero-skill weight policy.
        Monte Carlo, ± one standard error. Source: <code>{SOURCE_FEE0}</code>.
      </figcaption>
    </figure>
  );
}
