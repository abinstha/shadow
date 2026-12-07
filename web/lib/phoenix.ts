// Links to the Phoenix web app (www.phoenix.trade).
// Checked Dec 5 2026 in the app's JS bundle: the leaderboard opens a trader with
// `/portfolio?ghost=<authority>` ("view trader portfolio", ghost mode). The value is
// the trader's owner wallet (authority), not the trader account address.
// Paths like /trader/<key> and /portfolio/<key> return HTTP 404.

export const PHOENIX_APP_URL = "https://www.phoenix.trade";
export const PHOENIX_LEADERBOARD_URL = `${PHOENIX_APP_URL}/leaderboard`;

/** Per-trader portfolio view when the owner wallet is known; otherwise null. */
export function phoenixTraderUrl(authority: string | null): string | null {
  if (authority === null || !/^[1-9A-HJ-NP-Za-km-z]{32,44}$/.test(authority)) return null;
  return `${PHOENIX_APP_URL}/portfolio?ghost=${encodeURIComponent(authority)}`;
}
