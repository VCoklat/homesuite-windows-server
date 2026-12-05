// End-to-end check of the Android page against Google's real emulator (CI, Linux with KVM):
//   node build/test-android.cjs <HomeSuite folder> <screenshot folder>
// installs (downloads from Google), boots, shows the screen in Chromium, rotates it through the
// control channel, stops (state saved), and opens it again (quick boot).
const { chromium } = require('playwright');
const fs = require('fs');
const path = require('path');
const { execFileSync } = require('child_process');

const root = path.resolve(process.argv[2]);
const shots = path.resolve(process.argv[3] || 'shots');
fs.mkdirSync(shots, { recursive: true });
const base = 'https://localhost:9407/';
const sleep = (ms) => new Promise((r) => setTimeout(r, ms));
const t0 = Date.now();
const log = (...a) => console.log(`[${((Date.now() - t0) / 1000).toFixed(0)}s]`, ...a);

async function api(p, method = 'GET') {
  const r = await fetch(base + p, { method });
  return r.json();
}

async function view(page, name) {
  await page.goto(base);
  await page.waitForSelector('#go', { timeout: 60000 });
  const t = Date.now();
  await page.click('#go');
  await page.waitForFunction(() => document.getElementById('cover').hidden, null, { timeout: 15 * 60000 });
  log(`${name}: picture after ${((Date.now() - t) / 1000).toFixed(0)}s`);
  await sleep(3000);
  await page.screenshot({ path: path.join(shots, `${name}.png`) });
  return Date.now() - t;
}

(async () => {
  process.env.NODE_TLS_REJECT_UNAUTHORIZED = '0';
  for (let i = 0; i < 60; i++) {
    try { await api('api/status'); break; } catch (e) { await sleep(1000); }
  }
  let st = await api('api/install', 'POST');
  log('install started', JSON.stringify(st));
  let last = '';
  for (;;) {
    st = await api('api/status');
    if (!st.installing) break;
    const line = `${st.installing.step} ${(st.installing.done / 1048576) | 0}/${(st.installing.total / 1048576) | 0} MB`;
    if (line.split(' ')[0] !== last.split(' ')[0] || Math.random() < 0.05) log(line);
    last = line;
    await sleep(2000);
  }
  if (!st.installed) throw new Error('not installed: ' + st.error);
  log('installed');

  const b = await chromium.launch();
  const ctx = await b.newContext({ ignoreHTTPSErrors: true, viewport: { width: 420, height: 820 } });
  const page = await ctx.newPage();
  page.on('console', (m) => { if (m.type() !== 'debug') log('console', m.type(), m.text().slice(0, 200)); });
  page.on('pageerror', (e) => log('PAGEERROR', e.message));

  await view(page, '1-first-boot');
  // the picture is not black (right after boot the home screen may still be drawing: up to 2 minutes)
  const litCount = () => page.evaluate(() => {
    const c = document.getElementById('screen');
    const d = c.getContext('2d').getImageData(0, 0, c.width, c.height).data;
    let n = 0; for (let i = 0; i < d.length; i += 4 * 97) if (d[i] + d[i + 1] + d[i + 2] > 60) n++;
    return n;
  });
  let lit = 0;
  for (let i = 0; i < 60 && lit < 50; i++) {
    if (i === 5 || i === 30) await page.click('#b-home');
    await sleep(2000);
    lit = await litCount();
  }
  log('lit samples', lit);
  await page.screenshot({ path: path.join(shots, '1b-lit.png') });
  if (lit < 50) throw new Error('the picture stays black');

  // control: Home, then rotate; the video turns landscape (a new size from the device)
  await page.click('#b-home');
  await sleep(1500);
  const before = await page.evaluate(() => [screen.width, document.getElementById('screen').width, document.getElementById('screen').height]);
  await page.click('#b-menu');
  await page.click('#m-rotate');
  let after;
  for (let i = 0; i < 30; i++) {
    await sleep(1000);
    after = await page.evaluate(() => [document.getElementById('screen').width, document.getElementById('screen').height]);
    if (after[0] > after[1]) break;
  }
  log('size before', before.slice(1), 'after rotate', after);
  await page.screenshot({ path: path.join(shots, '2-rotated.png') });
  if (!(after[0] > after[1])) throw new Error('rotating did not reach the phone');
  await page.click('#b-menu');
  await page.click('#m-rotate');
  await sleep(2000);

  // a tap opens the app drawer (swipe up on the home screen)
  const box = await page.locator('canvas').boundingBox();
  await page.mouse.move(box.x + box.width / 2, box.y + box.height * 0.85);
  await page.mouse.down();
  await page.mouse.move(box.x + box.width / 2, box.y + box.height * 0.3, { steps: 8 });
  await page.mouse.up();
  await sleep(2500);
  await page.screenshot({ path: path.join(shots, '3-swipe.png') });

  // stop: the emulator saves its state and exits
  await page.click('#b-menu');
  await page.click('#m-stop');
  for (let i = 0; i < 120; i++) {
    st = await api('api/status');
    if (st.phase === 'stopped') break;
    await sleep(1000);
  }
  log('after stop', JSON.stringify(st));
  if (st.phase !== 'stopped') throw new Error('Android did not stop');
  const snap = path.join(root, 'data/android/avd/homesuite.avd/snapshots/default_boot');
  log('snapshot saved:', fs.existsSync(snap));

  const quick = await view(page, '4-quick-boot');
  if (fs.existsSync(snap) && quick > 120000) log('warning: quick boot took', quick / 1000, 's');

  // a second viewer takes over, the first is told
  const page2 = await ctx.newPage();
  await view(page2, '5-second-viewer');
  await sleep(2000);
  const told = await page.evaluate(() => document.getElementById('card').innerText);
  log('first viewer shows:', told.replace(/\s+/g, ' ').slice(0, 80));
  if (!/tempat lain|perangkat lain/.test(told)) throw new Error('the first viewer was not told');

  await b.close();
  try { execFileSync('du', ['-sh', path.join(root, 'data/android/sdk'), path.join(root, 'data/android/avd')], { stdio: 'inherit' }); } catch (e) {}
  log('all good');
  process.exit(0);
})().catch((e) => { console.error('FAILED:', e.message); process.exit(1); });
