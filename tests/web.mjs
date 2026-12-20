// Run with Node and playwright-core installed. Optionally pass a local
// "serve --replay demo/demo.json" URL to exercise the shared Rust clock.
import { chromium } from 'playwright-core';
import assert from 'node:assert/strict';
import { fileURLToPath } from 'node:url';

const browser = await chromium.launch({executablePath: process.env.CHROMIUM_PATH});
const errors = [];
async function openPage(url) {
  const page = await browser.newPage({viewport:{width:1440, height:920}, locale:'zh-CN'});
  page.on('pageerror', e => errors.push(String(e)));
  page.on('console', m => { if (m.type() === 'error' && !m.text().includes('Failed to load resource')) errors.push(m.text()); });
  page.setDefaultTimeout(6000);
  if (!url) {
    await page.route('**/*', route => {
      const file = new URL(route.request().url()).pathname.slice(1) || 'index.html';
      if (!['index.html','guides.js','demo/demo.json'].includes(file)) return route.fulfill({status:404});
      return route.fulfill({path:fileURLToPath(new URL('../' + file, import.meta.url))});
    });
  }
  await page.addInitScript(() => {
    const clear = CanvasRenderingContext2D.prototype.clearRect;
    window.paints = {};
    CanvasRenderingContext2D.prototype.clearRect = function (...args) {
      const id = this.canvas.id;
      window.paints[id] = (window.paints[id] || 0) + 1;
      return clear.apply(this, args);
    };
  });
  await page.goto(url || 'http://localhost:7856/');
  await page.waitForSelector('#play-peak:visible');
  return page;
}

async function checkPlayback(url) {
  const page = await openPage(url);
  await page.click('#play-peak');
  await page.waitForFunction(() => document.querySelector('#sum-tps').textContent === '20.6 tok/s');
  assert.equal(await page.getAttribute('#play-toggle','data-paused'), 'true');
  await page.waitForSelector('#compare:visible');
  const before = await page.inputValue('#run-a');
  await page.click('#swap-runs');
  assert.equal(await page.inputValue('#run-b'), before);
  assert.match(await page.innerText('#comparison'), /%/);
  await page.evaluate(() => window.scrollTo(0,0));
  await page.waitForTimeout(450);
  const still = await page.evaluate(() => window.paints);
  await page.waitForTimeout(550);
  assert.deepEqual(await page.evaluate(() => window.paints), still);
  if (url) {
    const peer = await openPage(url);
    await peer.waitForFunction(() => document.querySelector('#sum-tps').textContent === '20.6 tok/s');
    await peer.locator('#play-seek').press('Home');
    await page.waitForFunction(() => document.querySelector('#play-seek').value === '0');
    await peer.close();
  } else {
    await page.locator('#play-seek').press('Home');
  }
  await page.waitForFunction(() => snap && hist.length && hist.at(-1).t <= snap.t && D.phase === 'IDLE');
  await page.locator('#play-seek').press('Shift+ArrowRight');
  await page.waitForFunction(() => playback.positionMs === 5000);
  await page.selectOption('#play-speed','4');
  await page.waitForFunction(() => playback.speed === 4);
  await page.click('#play-toggle');
  await page.waitForFunction(() => !playback.paused && Number(document.querySelector('#play-seek').value) > 5500);
  await page.click('#play-peak');
  await page.waitForFunction(() => playback.paused && D.phase === 'DECODE');
  for (const lang of ['en','zh']) {
    await page.selectOption('#lang-select',lang);
    for (const layout of ['operations','bench','compact','cockpit']) {
      await page.selectOption('#layout-select',layout);
      for (const width of [1440,960,390,320]) {
        await page.setViewportSize({width,height:844});
        assert.equal(await page.evaluate(() => document.documentElement.scrollWidth),width,lang + ' ' + layout + ' ' + width);
      }
    }
  }
  await page.click('#guide-btn');
  assert(await page.isVisible('#guide-modal'));
  await page.keyboard.press('Escape');
  await page.locator('#radar').scrollIntoViewIfNeeded();
  await page.click('#radar-osb button[data-w="60"]');
  await page.waitForFunction(() => window.paints.radar > 0);
  await page.locator('#radar').press('End');
  await page.waitForSelector('#sample-tip:visible');
  assert.match(await page.innerText('#sample-tip'), /tok\/s/);
  await page.locator('#radar').press('Escape');
  assert.equal(await page.isVisible('#sample-tip'), false);
  const download = page.waitForEvent('download');
  await page.click('#log-csv');
  assert.match((await download).suggestedFilename(),/\.csv$/);
  await page.close();
  console.log(url ? 'Shared replay OK' : 'Static replay OK');
}

async function checkStream() {
  const page = await openPage();
  const slotProof = await page.evaluate(() => {
    const sample = {slotOk:true,slotCount:2};
    return [true,false,undefined].map(slotSpeculative => slotSpeculation({...sample,slotSpeculative}).v)
      .concat(slotSpeculation({slotOk:true}),slotSpeculation({...sample,slotOk:false}));
  });
  assert.deepEqual(slotProof, ['开启','关闭','N/A',null,null]);
  const placement = await page.evaluate(() =>
    ['MTL0_Mapped', 'MTL0', 'Metal', 'CPU_Mapped', 'CPU', 'CUDA0'].map(isGpuDev));
  assert.deepEqual(placement, [true, true, true, false, false, true]);
  const result = await page.evaluate(async () => {
    const first = JSON.stringify({thinking:'思考', response:'<b>hello</b>'});
    const token = JSON.stringify({response:'你好'});
    const final = JSON.stringify({done:true, eval_count:1000});
    out.textContent = '';
    flight.t0 = performance.now();
    const response = await streamFlight(new Response([first,...Array(1000).fill(token),final].join('\n')));
    return [response.eval_count, out.children.length, out.textContent, out.firstChild.className, flight.tFirst >= flight.t0];
  });
  assert.deepEqual(result, [1000,2, '思考<b>hello</b>' + '你好'.repeat(1000),'think',true]);
  await page.close();
  console.log('Streaming OK');
}

try {
  await checkPlayback();
  await checkStream();
  if (process.argv[2]) await checkPlayback(process.argv[2]);
  assert.deepEqual(errors, []);
} finally {
  await browser.close();
}
