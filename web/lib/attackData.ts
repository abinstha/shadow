// Static numbers copied from the attack simulator output (no live data).
// Sources: simulator/out_fee0.txt and simulator/out_cross.txt (simulator/sim.rs).
// "edge" = E[Fade payout] - 0.5, in % of the 0.5 stake; "se" = one standard error.

export const SOURCE_FEE0 = "simulator/out_fee0.txt";
export const SOURCE_CROSS = "simulator/out_cross.txt";

export type DesignKey = "A" | "F" | "I";
export const DESIGNS: { key: DesignKey; label: string; simName: string; colorVar: string }[] = [
  { key: "A", label: "Naive: clamp payout at the end", simName: "A current k2.5 w2 clamp@end", colorVar: "--series-1" },
  { key: "F", label: "Freeze trading at the cap", simName: "F freeze k2.5 w2", colorVar: "--series-2" },
  { key: "I", label: "Shadow: leverage taper + 5% step clip", simName: "I taper j5% + bucket clip 5% k2.5", colorVar: "--series-3" },
];

export type Scenario = { key: string; label: string };
export const SCENARIOS: Scenario[] = [
  { key: "v5", label: "5% daily vol" },
  { key: "v8", label: "8% daily vol" },
  { key: "v12", label: "12% daily vol" },
  { key: "v8j", label: "8% vol + one 6% jump" },
];

/** Best zero-skill attack found by DP, measured by Monte Carlo ("MC ... attack edge"). From out_fee0.txt. */
export const ATTACK_EDGE: Record<DesignKey, Record<string, { edge: number; se: number }>> = {
  A: { v5: { edge: 0.76, se: 0.1 }, v8: { edge: 5.15, se: 0.15 }, v12: { edge: 15.64, se: 0.18 }, v8j: { edge: 10.22, se: 0.16 } },
  F: { v5: { edge: 0.2, se: 0.1 }, v8: { edge: 0.53, se: 0.16 }, v12: { edge: 0.99, se: 0.2 }, v8j: { edge: 2.46, se: 0.17 } },
  I: { v5: { edge: 0.0, se: 0.0 }, v8: { edge: 0.0, se: 0.0 }, v12: { edge: 0.0, se: 0.0 }, v8j: { edge: 0.0, se: 0.0 } },
};

/** Same attack on real 1-minute SOL/BTC/ETH data, 267 asset-days, both signs. From out_fee0.txt. */
export const REAL_DATA: Record<DesignKey, { all: string; topVol: string }> = {
  A: { all: "+0.13% ± 0.46", topVol: "+0.65% ± 0.71" },
  F: { all: "−0.09% ± 0.49", topVol: "+0.50% ± 0.75" },
  I: { all: "+0.00% ± 0.00", topVol: "+0.00% ± 0.00" },
};

/** Market facts from the data header of out_fee0.txt (90 days of 1-minute candles). */
export const MARKET_FACTS = [
  { asset: "SOL", maxMinute: "2.25%", above3: 0, medianDailyVol: "3.13%" },
  { asset: "BTC", maxMinute: "1.50%", above3: 0, medianDailyVol: "1.96%" },
  { asset: "ETH", maxMinute: "2.24%", above3: 0, medianDailyVol: "2.56%" },
];

/** Cross-test rows from out_cross.txt: design-A attack policy and a churn policy under each design. */
export const CROSS = [
  { scenario: "8% vol", design: "A", churnNoFee: "+0.79% ± 0.52", aPolicy: "+4.89% ± 0.21", churnFee: "+100.00%" },
  { scenario: "8% vol", design: "I", churnNoFee: "+0.36% ± 0.52", aPolicy: "+0.27% ± 0.21", churnFee: "+100.00%" },
  { scenario: "12% vol", design: "A", churnNoFee: "+3.62% ± 0.66", aPolicy: "+15.49% ± 0.25", churnFee: "+100.00%" },
  { scenario: "12% vol", design: "I", churnNoFee: "−0.01% ± 0.70", aPolicy: "+0.08% ± 0.27", churnFee: "+100.00%" },
  { scenario: "8% vol + jump", design: "A", churnNoFee: "+1.44% ± 0.52", aPolicy: "+10.21% ± 0.23", churnFee: "+100.00%" },
  { scenario: "8% vol + jump", design: "I", churnNoFee: "−0.62% ± 0.52", aPolicy: "−0.15% ± 0.23", churnFee: "+100.00%" },
];
