// node tests/engine.mjs http://127.0.0.1:8765/  (live Rust HUD with a model listed)
import { chromium } from 'playwright-core';
import assert from 'node:assert/strict';
import { json } from 'node:stream/consumers';

const url = new URL(process.argv[2]);
assert(['127.0.0.1', 'localhost', '[::1]'].includes(url.hostname));
const browser = await chromium.launch({executablePath: process.env.CHROMIUM_PATH});
try {
  const page = await browser.newPage({viewport:{width:1440, height:920}, locale:'en-US'});
  page.setDefaultTimeout(6000);
  const errors = [];
  page.on('pageerror', error => errors.push(String(error)));
  // Only reads can reach the server, even if a control takes an unexpected path.
  await page.route('**/*', route => {
    const request = route.request();
    if (request.method() === 'GET') return route.continue();
    errors.push(request.method() + ' ' + request.url());
    return route.abort();
  });
  // Playwright fulfills in one buffer. Split it inside UTF-8 characters and JSON lines.
  await page.addInitScript(() => {
    const fetch = window.fetch;
    window.fetch = async (...args) => {
      const res = await fetch(...args);
      if (!['/api/batch', '/api/batch/tune'].includes(new URL(res.url).pathname)) return res;
      const bytes = new Uint8Array(await res.arrayBuffer());
      return new Response(new ReadableStream({
        start(controller) {
          for (const byte of bytes) controller.enqueue(Uint8Array.of(byte));
          controller.close();
        }
      }), {headers:res.headers, status:res.status});
    };
  });

  async function run(button, path, reply, cancel) {
    const endpoint = new URL(path, url).href;
    let release;
    const gate = new Promise(resolve => { release = resolve; });
    await page.route(endpoint, async route => {
      await gate;
      if (cancel) return route.abort();
      return Array.isArray(reply)
        ? route.fulfill({contentType:'application/x-ndjson', body:reply.map(item => JSON.stringify(item)).join('\n')})
        : route.fulfill({json:reply});
    }, {times:1});
    const sent = page.waitForRequest(endpoint);
    await page.click(button);
    const req = await sent;
    assert.equal(req.method(), 'POST');
    assert(await page.isDisabled('#tf-go'));
    if (cancel) await page.click(cancel);
    else release();
    try {
      await page.waitForSelector(button + ':enabled');
    } finally {
      if (cancel) release();
    }
    return req.postDataJSON();
  }

  await page.goto(url.href);
  await page.selectOption('#lang-select','en');
  await page.locator('#layers').scrollIntoViewIfNeeded();
  await page.waitForTimeout(300);
  await page.evaluate(() => {
    window.layerLabels = [];
    const write = CanvasRenderingContext2D.prototype.fillText;
    CanvasRenderingContext2D.prototype.fillText = function (text, ...args) {
      if (this.canvas.id === 'layers') window.layerLabels.push(text);
      return write.call(this, text, ...args);
    };
  });
  // Keep the layer canvas in view while switching languages.
  const changeLanguage = value => page.locator('#lang-select').evaluate((el, value) => {
    el.value = value;
    el.dispatchEvent(new Event('change', {bubbles:true}));
  }, value);
  await changeLanguage('zh');
  await page.waitForFunction(() => window.layerLabels.some(s => /层/.test(s)));
  await changeLanguage('en');
  await page.waitForFunction(() => window.layerLabels.some(s => /layer/i.test(s)));
  await page.selectOption('#layout-select','bench');
  await page.waitForSelector('#tf-warm:enabled');
  const model = await page.inputValue('#tf-model');
  await page.selectOption('#tf-ctx','2048');
  await page.check('#tf-cold');
  assert(await page.isDisabled('#tf-warm'));
  await page.uncheck('#tf-cold');
  const warm = await run('#tf-warm','/ollama/api/generate',{model, done:true, done_reason:'load', load_duration:123000000});
  assert.deepEqual(warm, {model, stream:false, keep_alive:'10m', options:{num_ctx:2048}});
  assert.match(await page.innerText('#tf-status'), /preloaded/i);
  await run('#tf-warm','/ollama/api/generate',null,'#tf-abort');
  assert.match(await page.innerText('#tf-status'), /abort|cancel|stop/i);

  await page.click('#batch > summary');
  await page.click('#batch-example');
  assert.match(await page.inputValue('#batch-prompts'), /^---$/m);
  const prompts = ['a---b\nnext line','第二题','a---b\nlast line'];
  await page.fill('#batch-prompts', prompts.join('\n---\n'));
  await page.fill('#tf-max','37');
  await page.selectOption('#tf-think','off');
  await page.selectOption('#batch-order','prefix');
  const answers = ['甲','<img src=x onerror=alert(1)>','丙'];
  const rows = answers.map((response,index) => ({
    index, response, prompt_tokens:10, cached_tokens:null, decoded:2, elapsed_ms:12, ttft_ms:3,
  }));
  const reply = [...rows.toReversed(), {done:true, elapsed_ms:40, reordered:true}];
  const body = await run('#batch-run','/api/batch', reply);
  assert.deepEqual(body,{model,prompts,order:'prefix',max_tokens:37,ctx:2048,think:false});
  const list = page.locator('#batch-results li[data-index]');
  assert.deepEqual(await list.evaluateAll(items => items.map(li => li.dataset.index)), ['0','1','2']);
  assert.deepEqual(await list.locator('pre').allTextContents(), answers);
  assert.equal(await list.locator('img').count(), 0);
  const download = page.waitForEvent('download');
  await page.click('#batch-download');
  const file = await download;
  assert.match(file.suggestedFilename(), /\.json$/i);
  const saved = await json(await file.createReadStream());
  assert.deepEqual(saved.results.map(row => row.response), answers);
  assert.equal(saved.summary.reordered, true);

  assert(await page.isDisabled('#batch-merge'));
  await page.fill('#batch-seed','0');
  await page.fill('#batch-prompts', [prompts[0],prompts[1],prompts[0]].join('\n---\n'));
  const duplicates = [rows[0], rows[1], {...rows[0], index:2}].map(row => ({...row,queue_ms:0}));
  const base = {done:true, elapsed_ms:600, reordered:false, parallel:1, generated:3,
    reused:0, decoded:6, throughput_tps:10, ttft_p50_ms:3, ttft_p95_ms:4, cached_tokens:null};
  const serial = await run('#batch-run','/api/batch',[...duplicates,base]);
  assert(!serial.merge_duplicates);
  assert.equal(serial.seed,0);
  assert(!(await page.isVisible('#batch-comparison')));
  await page.check('#batch-merge');
  await page.selectOption('#batch-parallel','2');
  const parallel = await run('#batch-run','/api/batch',[
    duplicates[0], {...duplicates[2], reused_from:0, prompt_tokens:null, decoded:null, ttft_ms:null}, duplicates[1],
    {...base, elapsed_ms:200, parallel:2, generated:2, reused:1, decoded:4, throughput_tps:20},
  ]);
  assert.deepEqual(parallel, {...serial, parallel:2, merge_duplicates:true});
  assert.match(await list.nth(2).innerText(), /Reused #1/i);
  assert.match(await page.innerText('#batch-metrics'), /20(?:\.0+)?\s*tok\/s/i);
  assert.match(await page.innerText('#batch-comparison'), /Identical answers 3\s*\/\s*3/i);
  await page.fill('#batch-seed','');
  assert(await page.isDisabled('#batch-merge'));
  assert(!(await page.isChecked('#batch-merge')));

  const tune = (reply, cancel) => run('#batch-tune','/api/batch/tune',reply,cancel);
  await tune(null,'#batch-abort');
  assert.match(await page.innerText('#batch-status'), /aborted/i);
  await tune([{error:'mock calibration failure'}]);
  assert.match(await page.innerText('#batch-status'), /calibration failed/i);
  assert(await page.isDisabled('#batch-tune-apply'));
  const profiles = [1,2,4].map(parallel => ({parallel,throughput_tps:10*parallel,ttft_p50_ms:5*parallel}));
  const trials = [1,2].flatMap(round => profiles.map(p => ({...p,round,decoded:10*p.parallel,elapsed_ms:1000})));
  const tuning = await tune([...trials,{done:true,recommended:4,elapsed_ms:6000,profiles}]);
  assert.deepEqual(tuning,{model,ctx:2048,think:false});
  assert.match(await page.innerText('#batch-status'), /recommended/i);
  assert.equal(await page.locator('#batch-profiles [data-parallel]').count(),3);
  assert.equal(await page.inputValue('#batch-parallel'),'2');
  await page.click('#batch-tune-apply');
  assert.equal(await page.inputValue('#batch-parallel'),'4');
  await page.selectOption('#tf-ctx','4096');
  assert(await page.isDisabled('#batch-tune-apply'));
  assert(await page.isHidden('#batch-profiles'));

  for (const layout of ['bench', 'compact', 'operations', 'cockpit']) {
    await page.selectOption('#layout-select',layout);
    for (const width of [960, 390, 320]) {
      await page.setViewportSize({width, height:844});
      assert(await page.locator('#batch').evaluate(el => el.clientWidth >= 240 && el.scrollWidth <= el.clientWidth));
    }
  }
  await page.selectOption('#batch-order','input');
  await page.fill('#batch-seed','0');
  const failed = await run('#batch-run','/api/batch',[{error:'mock upstream failure'}]);
  assert.equal(failed.order,'input');
  assert.equal(failed.seed,0);
  assert.match(await page.innerText('#batch-status'), /batch failed/i);
  await run('#batch-run','/api/batch',null,'#batch-abort');
  assert.match(await page.innerText('#batch-status'), /abort|cancel|stop/i);
  assert.deepEqual(errors, []);
  console.log('Warmup, batch and calibration UI OK (mock inference)');
} finally {
  await browser.close();
}
