// Release check: do the apps that promise to work offline really open with the server off?
//   bun build/offline-check.mjs prepare <chrome> <profile folder>   while HomeSuite runs: a device's first visit
//   bun build/offline-check.mjs check   <chrome> <profile folder>   after it was stopped: every app must open
// The same Chrome profile both times, closed in between, like a device on which the apps are installed.
// A fourth word tries only the app of that name.
import { spawn } from 'node:child_process';
import { existsSync, readFileSync, rmSync } from 'node:fs';
import { join } from 'node:path';

const [step, chrome, profile, only] = process.argv.slice(2);
const sleep = (ms) => new Promise((ok) => setTimeout(ok, ms));
const port = join(profile, 'DevToolsActivePort');
rmSync(port, { force: true });
const browser = spawn(chrome, ['--headless=new', '--no-sandbox', '--no-first-run', '--no-proxy-server', '--ignore-certificate-errors',
  '--remote-debugging-port=0', `--user-data-dir=${profile}`, 'about:blank'], { stdio: 'ignore' });
for (let i = 0; i < 120 && !existsSync(port); i++) await sleep(500);
await sleep(500);
const [number, path] = readFileSync(port, 'utf8').trim().split('\n');
const ws = new WebSocket(`ws://127.0.0.1:${number}${path}`);
await new Promise((ok, no) => { ws.onopen = ok; ws.onerror = () => no(new Error('Chrome does not answer')); });
let last = 0;
const waiting = new Map();
ws.onmessage = (m) => {
  const d = JSON.parse(m.data);
  if (waiting.has(d.id)) { waiting.get(d.id)(d); waiting.delete(d.id); }
};
const call = (method, params = {}, sessionId) => new Promise((ok) => {
  waiting.set(++last, ok);
  ws.send(JSON.stringify({ id: last, method, params, sessionId }));
  setTimeout(ok, 10000, {});
});

/** Opens a page and waits until `ready`, a JavaScript expression (or promise) in it, gives a true value. */
async function open(name, url, ready, seconds) {
  const { result: { targetId } } = await call('Target.createTarget', { url: 'about:blank' });
  const { result: { sessionId } } = await call('Target.attachToTarget', { targetId, flatten: true });
  await call('Page.enable', {}, sessionId);
  const start = Date.now();
  let error, value;
  call('Page.navigate', { url }, sessionId).then((r) => { error = r.result?.errorText; });
  while (!error && !value && Date.now() - start < seconds * 1000) {
    await sleep(300);
    const r = await call('Runtime.evaluate', { expression: `(async()=>{try{return await (${ready})}catch(e){return ''}})()`, awaitPromise: true, returnByValue: true }, sessionId);
    value = r.result?.result?.value;
  }
  console.log(`${value ? 'ok  ' : 'FAIL'} ${name}: ${url} after ${((Date.now() - start) / 1000).toFixed(1)} s (${value || error || 'not ready'})`);
  await call('Target.closeTarget', { targetId });
  return !!value;
}

const kept = (file) => `navigator.serviceWorker.ready.then(()=>caches.match('${file}',{ignoreSearch:true})).then(r=>r&&navigator.serviceWorker.controller&&'kept')`;
const pack = `new Promise(ok=>{const c=new MessageChannel();c.port1.onmessage=e=>ok(e.data.left===0&&'complete: '+e.data.total+' files');navigator.serviceWorker.controller.postMessage({type:'OFFLINE_PACK'},[c.port2]);setTimeout(ok,2000)})`;
// the PDF program, put together from its parts and kept whole
const program = `navigator.serviceWorker.ready.then(()=>caches.open('pdfcraft-program')).then(c=>c.keys()).then(k=>k.length===1&&navigator.serviceWorker.controller&&window.wasmBindings&&'kept')`;
// the editor's own frame shows its toolbar and page, and no longer the loading mask
const editor = `(()=>{const d=document.querySelector('iframe').contentDocument;const seen=e=>e&&e.offsetWidth>0;return seen(d.querySelector('#toolbar .toolbar'))&&seen(d.querySelector('#id_viewer, #ws-canvas'))&&!seen(d.querySelector('.asc-loadmask, .loadmask'))&&'editor ready'})()`;
const at = (n) => `https://localhost:${n}`;
const steps = {
  prepare: [
    ['start page', at(9408) + '/', kept('/ports.json'), 60],
    ['player', at(9406) + '/', kept('/index.html'), 60],
    ['game', at(9407) + '/', kept('/mgba/mgba.data'), 60],
    ['assistant', at(9401) + '/hs-asisten/', kept('/hs-asisten/index.html'), 60],
    ['PDF', at(9403) + '/', program, 180],
    ['Office', at(9402) + '/home', pack, 300],
    // once an editor had been used, its own empty worker took Office's place
    ['Office, a document', at(9402) + '/editor?new=docx', editor, 180],
  ],
  check: [
    ['start page', at(9408) + '/', `document.querySelector('[data-app=office]').href.includes(':9402')&&document.title`, 30],
    ['player', at(9406) + '/', `document.getElementById('v')&&document.title`, 30],
    // the emulator itself starts, too
    ['game', at(9407) + '/', `emulator().then(m=>m.version&&document.title+', mGBA '+m.version.projectVersion)`, 60],
    ['assistant', at(9401) + '/hs-asisten/', `document.querySelector('h1').textContent==='Asisten'&&document.querySelector('#main .empty')&&document.title`, 30],
    ['PDF', at(9403) + '/', `window.wasmBindings&&document.title`, 60],
    ['Office', at(9402) + '/home', `document.querySelector('a[href*="new=docx"]')&&document.title`, 30],
    ['Office, a document', at(9402) + '/editor?new=docx', editor, 120],
    ['Office, a spreadsheet', at(9402) + '/editor?new=xlsx', editor, 120],
    ['Office, a presentation', at(9402) + '/editor?new=pptx', editor, 120],
  ],
}[step].filter(([name]) => !only || name === only);
let bad = 0;
for (const s of steps) if (!(await open(...s))) bad++;
await call('Browser.close').catch(() => {});
await Promise.race([new Promise((ok) => browser.on('exit', ok)), sleep(15000)]);
process.exit(bad ? 1 : 0);
