"use client";

import { useEffect, useRef } from "react";
import {
  ColorType,
  CrosshairMode,
  LineSeries,
  createChart,
  type IChartApi,
  type UTCTimestamp,
} from "lightweight-charts";
import { cssVar, useTheme } from "./useTheme";

export type ChartPoint = { time: number; value: number };
export type ChartSeries = {
  name: string;
  /** CSS custom property that holds the series color, e.g. "--series-1". */
  colorVar: string;
  points: ChartPoint[];
};

/**
 * Time-series line chart (lightweight-charts). One y-axis; several series share it only
 * when they share a unit. Points must have strictly increasing time.
 */
export function LineChart({
  series,
  format,
  className = "chart",
  label,
}: {
  series: ChartSeries[];
  format: (v: number) => string;
  className?: string;
  label: string;
}) {
  const ref = useRef<HTMLDivElement>(null);
  const theme = useTheme();
  const formatRef = useRef(format);
  useEffect(() => {
    formatRef.current = format;
  }, [format]);

  useEffect(() => {
    const el = ref.current;
    if (!el) return;
    const text2 = cssVar("--text-2");
    const chart: IChartApi = createChart(el, {
      autoSize: true,
      layout: {
        background: { type: ColorType.Solid, color: cssVar("--surface") },
        textColor: text2,
        fontFamily: "system-ui, -apple-system, Segoe UI, sans-serif",
        attributionLogo: true,
      },
      grid: {
        vertLines: { visible: false },
        horzLines: { color: cssVar("--grid") },
      },
      rightPriceScale: { borderColor: cssVar("--axis") },
      timeScale: { borderColor: cssVar("--axis"), timeVisible: true, secondsVisible: false },
      localization: { priceFormatter: (v: number) => formatRef.current(v) },
      crosshair: { mode: CrosshairMode.Normal },
    });
    for (const s of series) {
      const line = chart.addSeries(LineSeries, {
        color: cssVar(s.colorVar),
        lineWidth: 2,
        title: series.length > 1 ? s.name : "",
        priceLineVisible: false,
      });
      line.setData(s.points.map((p) => ({ time: p.time as UTCTimestamp, value: p.value })));
    }
    chart.timeScale().fitContent();
    return () => chart.remove();
  }, [series, theme]);

  return (
    <figure style={{ margin: 0 }}>
      {series.length > 1 && (
        <div className="legend" aria-hidden="true">
          {series.map((s) => (
            <span key={s.name}>
              <span className="swatch" style={{ background: `var(${s.colorVar})` }} />
              {s.name}
            </span>
          ))}
        </div>
      )}
      <div ref={ref} className={className} role="img" aria-label={label} />
    </figure>
  );
}

/** Sort by time and reject duplicate timestamps (lightweight-charts requires strictly increasing time). */
export function toSeriesPoints<T>(rows: T[], ts: (r: T) => number, value: (r: T) => number, what: string): ChartPoint[] {
  const pts = rows.map((r) => ({ time: ts(r), value: value(r) })).sort((a, b) => a.time - b.time);
  for (let i = 1; i < pts.length; i++) {
    if (pts[i].time === pts[i - 1].time) {
      throw new Error(`${what}: two points share timestamp ${pts[i].time}`);
    }
  }
  return pts;
}
