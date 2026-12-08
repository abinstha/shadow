"use client";

import Link from "next/link";
import { useEffect, useState } from "react";
import { api } from "@/lib/api";
import { STEP_SECS } from "@/lib/config";
import { hhmm, traderKeys, upcoming } from "@/lib/comboView";
import { useNow } from "@/lib/useNow";
import { usePoll } from "@/lib/usePoll";
import { Avatars } from "../ui/Avatars";
import { Chevron } from "../ui/icons";
import s from "./Demo.module.css";

const NAMES = ["Top 10", "Top 5", "Biggest longs", "Biggest shorts"];
const CYCLE_MS = 4000;
const SAMPLE_TIMES = ["12:05", "12:10", "12:15", "12:20"];

/** Auto-cycling preview of a combo round. No betting, no wallet: the whole card links to the app. */
export function Demo() {
  const now = useNow();
  const open = usePoll("combos:open", (sig) => api.combos("open", sig), STEP_SECS * 1000);
  const universe = usePoll("universe", (sig) => api.universe(sig), STEP_SECS * 1000);
  const [i, setI] = useState(0);
  const [paused, setPaused] = useState(false);
  const [pinned, setPinned] = useState(false); // a dot was clicked: stop cycling

  useEffect(() => {
    if (paused || pinned || matchMedia("(prefers-reduced-motion: reduce)").matches) return;
    const t = setInterval(() => setI((n) => (n + 1) % NAMES.length), CYCLE_MS);
    return () => clearInterval(t);
  }, [paused, pinned]);

  const name = NAMES[i];
  const rounds = upcoming(open.data, name, now, 4);
  const live = rounds.length > 0;
  const times = live ? rounds.map((r) => hhmm(r.startTs)) : SAMPLE_TIMES;
  const keys = live ? traderKeys(rounds[0].members, universe.data) : [1, 2, 3, 4, 5].map((n) => `sample-${name}-${n}`);

  return (
    <div
      className={s.demo}
      onMouseEnter={() => setPaused(true)}
      onMouseLeave={() => setPaused(false)}
      onFocus={() => setPaused(true)}
      onBlur={() => setPaused(false)}
    >
      <Link href="/explore" className={s.link} aria-label={`Open the app. Preview: ${name}, Back or Fade.`}>
        <div className={`${s.body} ${s.swap}`} key={`b-${name}`}>
          <Avatars keys={keys} max={5} />
          <span className={s.team}>Combo</span>
          <span className={s.name}>{name}</span>
          <span className={s.q}>Will this group make money in 5 minutes?</span>
        </div>
        <div className={s.label}>
          <span>Round starts</span>
          {!live && <span>Sample data</span>}
        </div>
        <div className={`${s.tiles} ${s.swap}`} key={`t-${name}`}>
          {times.map((t, n) => (
            <span key={n} className={s.tile} data-on={n === 0 || undefined}>{t}</span>
          ))}
        </div>
        <div className={s.slots} aria-hidden="true">
          <span className={s.slot}>Back</span>
          <span className={s.slot}>Fade</span>
        </div>
        <div className={s.foot}>
          <span className={s.stake}>25 USDC</span>
          <span className={s.open} aria-hidden="true">Open in app <Chevron /></span>
        </div>
      </Link>
      <div className={s.dots} role="group" aria-label="Preview combos">
        {NAMES.map((n, k) => (
          <button key={n} type="button" aria-label={`Show ${n}`} aria-pressed={k === i} onClick={() => { setI(k); setPinned(true); }}>
            <i data-on={k === i || undefined} />
          </button>
        ))}
      </div>
    </div>
  );
}
