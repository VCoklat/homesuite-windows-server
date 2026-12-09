// Runs on every Cari page: !yt / !r / !m shortcuts, and YouTube / Reddit links sent to HomeSuite's apps.
(async () => {
  let cfg = {};
  try {
    cfg = await (await fetch(`/api/plugin/${__PLUGIN_ID__}/config`)).json();
  } catch {}
  const host = location.hostname.includes(":") ? `[${location.hostname}]` : location.hostname;
  // a target given in homesuite.env, else the app on this same machine
  const base = (url, port) => (url || `http://${host}:${port}`).replace(/\/+$/, "");
  const tube = base(cfg.youtube, cfg.tubePort || 8080);
  const reddit = base(cfg.reddit, cfg.redditPort || 8484);
  const manga = base(cfg.manga, cfg.mangaPort || 4567);
  const bangs = {
    yt: (q) => `${tube}/results?search_query=${encodeURIComponent(q)}`,
    r: (q) => (q ? `${reddit}/search?q=${encodeURIComponent(q)}` : reddit),
    m: (q) => `${manga}/sources/all/search?query=${encodeURIComponent(q)}`,
  };

  // a search for "!yt cats" or "cats !yt" goes straight to the app
  const bang = (q) => {
    const m = /^\s*!(yt|r|m)\b\s*(.*)$/i.exec(q) || /^(.*?)\s*!(yt|r|m)\s*$/i.exec(q);
    if (!m) return null;
    const [key, terms] = m[1] && bangs[m[1].toLowerCase()] ? [m[1], m[2]] : [m[2], m[1]];
    return bangs[key.toLowerCase()](terms.trim());
  };
  const q = new URLSearchParams(location.search).get("q");
  if (q) {
    const to = bang(q);
    if (to) {
      location.replace(to);
      return;
    }
  }
  document.addEventListener(
    "submit",
    (e) => {
      const input = e.target.querySelector?.('input[name="q"]');
      const to = input && bang(input.value);
      if (to) {
        e.preventDefault();
        e.stopImmediatePropagation();
        location.href = to;
      }
    },
    true,
  );

  if (cfg.redirect === false) return;
  // result links: YouTube to TubeHaus, Reddit to Redlib (same paths)
  const rewrite = (href) => {
    let u;
    try {
      u = new URL(href);
    } catch {
      return null;
    }
    const h = u.hostname.replace(/^(www|m|music)\./, "");
    if (h === "youtube.com" || h === "youtube-nocookie.com") return tube + u.pathname + u.search;
    if (h === "youtu.be") return `${tube}/watch?v=${u.pathname.slice(1)}${u.search.replace("?", "&")}`;
    if (h === "reddit.com" || h === "old.reddit.com" || h === "redd.it") return reddit + u.pathname + u.search;
    return null;
  };
  const fix = (root) => {
    for (const a of root.querySelectorAll?.('a[href^="http"]') || []) {
      if (a.dataset.hs) continue;
      a.dataset.hs = "1";
      const to = rewrite(a.href);
      if (to) a.href = to;
    }
  };
  fix(document);
  new MutationObserver((ms) => ms.forEach((m) => m.addedNodes.forEach((n) => n.nodeType === 1 && fix(n)))).observe(
    document.documentElement,
    { childList: true, subtree: true },
  );
})();
