// ---- HomeSuite: a server that is switched off (build.py puts this into each app's service worker)
// A PC that is off does not refuse a connection, it never answers, and a browser waits minutes for that. So the
// copy kept on this device is used once the server has been silent for HS_PATIENCE, and right away if it was silent
// the last time too. It is asked in the background all the same, so it counts again as soon as it is back.
const HS_PATIENCE = 2500;
const HS_NOTE = 'hs-server-silent'; // outlives this worker, which the browser stops after half a minute
let hsSilent = null; // null: just started, not looked up yet
const hsSetSilent = (now) => {
  if (hsSilent === now) return;
  hsSilent = now;
  (now ? caches.open(HS_NOTE).then((c) => c.put('/', new Response(''))) : caches.delete(HS_NOTE)).catch(() => {});
};
const hsLookUp = caches.open(HS_NOTE).then((c) => c.match('/')).then((note) => { hsSilent ??= !!note; }, () => { hsSilent ??= false; });
const hsWait = (ms) => new Promise((ok) => setTimeout(ok, ms));

/** `asking`: the request to the server; `keeping`: the kept copy, if any. Without a copy the server is waited for. */
const hsServerOr = async (event, asking, keeping, patience = HS_PATIENCE) => {
  let answered = false;
  const answer = asking.then(
    (res) => { answered = true; hsSetSilent(false); return res; },
    () => { answered = true; hsSetSilent(true); },
  );
  const kept = await keeping;
  await hsLookUp;
  if (kept && hsSilent) {
    event.waitUntil(Promise.race([answer, hsWait(20000)]));
    return kept;
  }
  const limit = kept ? patience : hsSilent ? 4 * HS_PATIENCE : 0;
  const res = await (limit ? Promise.race([answer, hsWait(limit)]) : answer);
  if (!answered) hsSetSilent(true);
  return res && (res.ok || res.type === 'opaqueredirect') ? res : kept || res || Response.error();
};
