"use client";

import { CartesianGrid, ComposedChart, Line, ReferenceArea, ReferenceLine, ResponsiveContainer, Tooltip, XAxis, YAxis } from "recharts";
import type { GroupPoint } from "@/lib/groupHistory";
import { hhmm } from "@/lib/comboView";

const tick = { fill: "var(--muted)", fontSize: 11 };
const pct = (v: number, dp = 0) => (Math.abs(v) < 0.005 ? "0%" : `${v > 0 ? "+" : "−"}${Math.abs(v).toFixed(dp)}%`);

function Tip({ active, payload }: { active?: boolean; payload?: { value: number; payload: GroupPoint }[] }) {
  if (!active || !payload?.length) return null;
  return (
    <div style={{ background: "var(--card)", border: "1px solid var(--line-2)", borderRadius: 8, padding: "6px 10px", fontSize: 12, color: "var(--strong)", boxShadow: "var(--shadow-pop)" }}>
      <span style={{ color: "var(--muted)" }}>{hhmm(payload[0].payload.ts)} · </span>
      {pct(payload[0].value, 2)}
    </div>
  );
}

/** % change over time. `shade` marks the round window when the chart ends before it. */
export function Chart({ points, from, to, shade, label }: { points: GroupPoint[]; from: number; to: number; shade?: [number, number]; label: string }) {
  const vals = points.map((p) => p.pct);
  const lo = Math.min(0, ...vals);
  const hi = Math.max(0, ...vals);
  const pad = Math.max((hi - lo) * 0.15, 0.05);
  return (
    <div role="img" aria-label={label} className="reveal" style={{ flex: 1, minHeight: 380 }}>
      <ResponsiveContainer width="100%" height="100%">
        <ComposedChart data={points} margin={{ top: 18, right: 4, bottom: 0, left: 0 }}>
          <CartesianGrid vertical={false} stroke="var(--line)" />
          {shade && <ReferenceArea x1={shade[0]} x2={shade[1]} fill="var(--soft)" fillOpacity={1} stroke="none" label={{ value: hhmm(shade[0]), position: "insideTopLeft", ...tick }} />}
          <ReferenceLine y={0} stroke="var(--line-2)" strokeDasharray="3 3" />
          <XAxis dataKey="ts" type="number" domain={[from, to]} tickCount={4} tickFormatter={hhmm} tick={tick} axisLine={false} tickLine={false} />
          <YAxis orientation="right" domain={[lo - pad, hi + pad]} tickCount={4} tickFormatter={(v: number) => pct(v, hi - lo < 2 ? 1 : 0)} tick={tick} axisLine={false} tickLine={false} width={44} />
          <Tooltip isAnimationActive={false} content={<Tip />} cursor={{ stroke: "var(--line-2)" }} />
          <Line dataKey="pct" type="linear" stroke="var(--strong)" strokeWidth={2} dot={false} activeDot={{ r: 4, fill: "var(--strong)", stroke: "var(--card)", strokeWidth: 2 }} isAnimationActive={false} />
        </ComposedChart>
      </ResponsiveContainer>
    </div>
  );
}
