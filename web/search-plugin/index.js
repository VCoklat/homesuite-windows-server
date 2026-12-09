// HomeSuite's own degoog plugin: shortcuts (!yt, !r, !m) and links that open in HomeSuite's apps
// (YouTube in TubeHaus, Reddit in Redlib). HomeSuite-Server.exe writes config.json next to this file
// at every start, from homesuite.env.
let cfg = {};

const _json = (body) =>
  new Response(JSON.stringify(body), {
    headers: { "Content-Type": "application/json", "Cache-Control": "no-store" },
  });

export default {
  name: "HomeSuite",
  description:
    "Shortcuts !yt (TubeHaus), !r (Reddit) and !m (Manga), and YouTube and Reddit results opened in HomeSuite.",
  trigger: "homesuite",
  isClientExposed: true,
  async init(ctx) {
    try {
      cfg = JSON.parse(await ctx.readFile("config.json"));
    } catch {
      cfg = {};
    }
  },
  routes: [{ method: "get", path: "/config", handler: async () => _json(cfg) }],
  async execute() {
    return {
      title: "HomeSuite",
      html: `<div class="command-result help-container">
        <div class="help-hint"><code>!yt kata</code> mencari di TubeHaus, <code>!r kata</code> di Reddit, <code>!m judul</code> di Manga.</div>
        <div class="help-hint">Tautan YouTube dan Reddit di hasil pencarian ${cfg.redirect === false ? "tidak" : ""} dibuka di HomeSuite.</div>
      </div>`,
    };
  },
};
