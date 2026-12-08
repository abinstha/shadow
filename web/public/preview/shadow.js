// Shared helpers for the preview screens. Mockup only.
const S = (() => {
  const hue = s => [...s].reduce((h, c) => (h * 31 + c.charCodeAt(0)) % 360, 7);
  const av = s => `linear-gradient(135deg,hsl(${hue(s)} 70% 60%),hsl(${(hue(s) + 60) % 360} 70% 45%))`;
  const short = pk => pk.slice(0, 4) + "…" + pk.slice(-4);
  const usd = n => n == null ? "—" : n >= 1e6 ? "$" + (n / 1e6).toFixed(2) + "M" : n >= 1e4 ? "$" + (n / 1e3).toFixed(1) + "K" : "$" + n.toLocaleString("en-US", { maximumFractionDigits: 0 });
  const x = v => (v > 0 ? "+" : v < 0 ? "−" : "") + Math.abs(v).toFixed(2) + "×";
  const cls = v => v > 0 ? "up" : v < 0 ? "dn" : "";
  // Diverging bar: 1× fills 10% of the track, capped at the half.
  const bar = (asset, v) => {
    const w = Math.min(50, Math.abs(v) * 10);
    const pos = v >= 0 ? `left:50%;width:${w}%;background:var(--back)` : `right:50%;width:${w}%;background:var(--fade)`;
    return `<div class="st"><span>${asset}</span><span class="track"><i style="${pos}"></i></span><b class="${cls(v)}">${x(v)}</b></div>`;
  };
  const mini = w => `<div class="mini">${["SOL", "BTC", "ETH"].map((a, i) => `<span>${a} <b class="${cls(w[i])}">${x(w[i])}</b></span>`).join("")}</div>`;
  const avs = (slots, n = 5) => `<div class="avs">${slots.slice(0, n).map(s => `<span style="background:${av(U[s].pk)}"></span>`).join("")}${slots.length > n ? `<em>+${slots.length - n}</em>` : ""}</div>`;
  const avgW = slots => [0, 1, 2].map(i => slots.reduce((t, s) => t + U[s].w[i], 0) / (slots.length || 1));

  const header = (active, connected = active !== "home.html") => {
    const links = [["home.html", "Arena"], ["explore.html", "Explore"], ["combo-new.html", "Build a combo"], ["portfolio.html", "Portfolio"], ["why.html", "Why it's fair"]];
    document.getElementById("hdr").innerHTML = `<div class="wrap bar">
      <a class="logo" href="home.html"><i aria-hidden="true"></i>Shadow</a>
      <nav aria-label="Main">${links.map(([h, t]) => `<a href="${h}"${h === active ? ' aria-current="page"' : ""}>${t}</a>`).join("")}</nav>
      <span class="sp"></span><span class="chip">devnet</span>
      <button class="btn ghost">Get 1,000 test USDC</button>
      ${!connected ? '<button class="btn solid">Connect wallet</button>' : `<span class="wallet"><i style="background:${av("HrRbdsVaSJRurtPyQhicFQ5jCERmXR8bDnkUL9CkXiGS")}"></i>HrRb…XiGS · 1,000 USDC</span>`}
    </div>`;
  };

  const tick = () => {
    const cds = [...document.querySelectorAll("[data-cd]")], t0 = Date.now();
    const draw = () => {
      const e = Math.floor((Date.now() - t0) / 1000);
      cds.forEach(el => { const s = Math.max(0, +el.dataset.cd - e); el.textContent = String(Math.floor(s / 60)).padStart(2, "0") + ":" + String(s % 60).padStart(2, "0"); });
    };
    draw(); setInterval(draw, 1000);
  };

  // Line path for an SVG chart from [x, y] points scaled into w x h.
  const path = (pts, w, h, pad = 6) => {
    const xs = pts.map(p => p[0]), ys = pts.map(p => p[1]);
    const x0 = Math.min(...xs), x1 = Math.max(...xs), y0 = Math.min(...ys), y1 = Math.max(...ys);
    const sx = v => ((v - x0) / (x1 - x0 || 1)) * w, sy = v => pad + (1 - (v - y0) / (y1 - y0 || 1)) * (h - 2 * pad);
    return pts.map((p, i) => (i ? "L" : "M") + sx(p[0]).toFixed(1) + " " + sy(p[1]).toFixed(1)).join(" ");
  };

  return { av, short, usd, x, cls, bar, mini, avs, avgW, header, tick, path };
})();
