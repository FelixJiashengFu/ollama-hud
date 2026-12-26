// node tests/lab-web.mjs [path/to/experiment.json]
// Uses recorded rows, never a live generation endpoint. Every browser request
// is intercepted here, including attempted writes.
import { createRequire } from 'node:module';
import { readFileSync } from 'node:fs';
import { fileURLToPath } from 'node:url';
import assert from 'node:assert/strict';
import { text, buffer } from 'node:stream/consumers';
const {chromium}=createRequire(import.meta.url)('playwright-core');
const root=new URL('../',import.meta.url);
const data=JSON.parse(readFileSync(process.argv[2] ?? new URL('docs/benchmarks/rtx2080-ab.json',root)));
const inputData=JSON.parse(readFileSync(new URL('docs/benchmarks/rtx2080-input.json',root)));
const formatData=JSON.parse(readFileSync(new URL('docs/benchmarks/rtx2080-format.json',root)));
const editsData=JSON.parse(readFileSync(new URL('docs/benchmarks/rtx2080-edits.json',root)));
const editCount=editsData.summary.pairs.filter(p=>p.proposed>0 && p.acceptance_pct!=null).length;
const formatCount=formatData.summary.pairs.filter(p=>p.proposed>0 && p.acceptance_pct!=null).length;
const tasks=[...new Map([...data.tasks,...inputData.tasks,...editsData.tasks,...formatData.tasks].map(t=>[t.id,t])).values()];
const plainIds=tasks.filter(t=>t.id.startsWith('plain_')).map(t=>t.id);
tasks.push({id:'strict_code'});
const captures=process.env.HUD_TEST_SCREENSHOTS;
const browser=await chromium.launch({executablePath:process.env.CHROMIUM_PATH,args:['--disable-gpu','--disable-extensions','--disable-background-networking']});
const errors=[];
try {
  const page=await browser.newPage({viewport:{width:1440,height:920},locale:'en-US'});
  page.setDefaultTimeout(5000);
  page.on('pageerror',e=>errors.push(String(e.stack)));
  page.on('console',m=>{if(m.type()==='error'&&!m.text().includes('Failed to load resource')) errors.push(m.text());});
  const writes=[],outsideProject=[],plans=[];
  let local=false;
  await page.route('**/*',route=>{
    const req=route.request(),url=new URL(req.url()),path=url.pathname;
    const staticSite=url.hostname==='fixture.github.io';
    if (staticSite && !path.startsWith('/ollama-hud/')) {
      outsideProject.push(path);
      return route.fulfill({status:404});
    }
    const file=(staticSite?path.slice('/ollama-hud/'.length):path.slice(1))||'index.html';
    if (req.method()!=='GET') {
      if (local && path==='/api/lab/plan') {
        const options=req.postDataJSON();
        plans.push(options);
        if (options.requests===16) return route.fulfill({status:400,json:{error:'Unavailable <study>'}});
        const {name:model,digest}=data.model_info[0];
        const ctx=data.config.contexts[0];
        const cold=options.start==='cold';
        return route.fulfill({json:{options,groups:[{model,digest,ctx,workload:'json',n:6,decision:'retest',
          reason:cold?{en:'Median savings disappear in the worst case.',zh:'按最差观测估算无法回本。'}:
            {en:'Only ON meets both limits, but setup costs exceed savings.',zh:'仅开启时满足时限，但准备成本超过节省时间。'},
          net_saved_ms:cold?52440:-6024,break_even_requests:cold?1:114,conservative_requests:cold?137:217,
          extra_load_ms:cold?-7774:50690,saving_per_request_ms:446.66,
          off:{passed:cold?6:0,unknown:0,total:6,load_ms:34045,ready_ms:58464},
          on:{passed:6,unknown:0,total:6,load_ms:33479,ready_ms:50690},
          retest_config:{...data.config,models:[model],contexts:[ctx],workloads:['json'],save_outputs:false}}]}});
      }
      writes.push([path,req.postDataJSON()]);
      if (path==='/api/lab/combine') return route.fulfill({json:{...data,id:'comparison',mode:'compare',
        source_ids:req.postDataJSON().ids,source_names:['Study A','Study B']}});
      return route.fulfill({json:{...data,id:'new-study'}});
    }
    if (['index.html','guides.js','demo/demo.json','demo/draft-flights.json'].includes(file)||/^web\/lab\/[a-z]+\.(mjs|css)$/.test(file))
      return route.fulfill({path:fileURLToPath(new URL(file,root)),...(file.endsWith('.mjs')?{contentType:'text/javascript'}:{})});
    if (file==='docs/benchmarks/m2-planner.json') return route.fulfill({path:fileURLToPath(new URL(file,root))});
    if (file==='docs/benchmarks/rtx2080-ab.json') return route.fulfill({json:data});
    if (file==='docs/benchmarks/rtx2080-input.json') return route.fulfill({path:fileURLToPath(new URL(file,root))});
    if (file==='docs/benchmarks/rtx2080-format.json') return route.fulfill({json:formatData});
    if (file==='docs/benchmarks/rtx2080-edits.json') return route.fulfill({json:editsData});
    if (file==='docs/benchmarks/rtx2080-rejected.json') return route.fulfill({path:fileURLToPath(new URL(file,root))});
    if (!local) return route.fulfill({status:404});
    if (file==='api/health') return route.fulfill({json:{lab:true}});
    if (file==='api/history') return route.fulfill({json:[]});
    if (file==='api/stream') return route.fulfill({contentType:'text/event-stream',body:''});
    if (file==='api/lab/capabilities') return route.fulfill({json:{enabled:true,models:data.model_info,hardware:data.hardware,
      tasks,features:['speculative','ctx','parallel','cache','keep_alive','direct','trace','kv','flash','ngram_n','ngram_m','ngram_hits']}});
    if (file==='api/lab/experiments') {
      const {tasks,records,summary,...h}=data;
      const header={...h,status:'completed',progress:{...h.progress,done:records.length}};
      return route.fulfill({json:[header,{...header,id:'peer',name:'Study B'},
        ...Array.from({length:40},(_,i)=>({...header,id:'pager-'+i,name:'History fixture '+i}))]});
    }
    if (file.startsWith('api/lab/experiments/') && file.endsWith('/raw')) {
      const {summary,...raw}=data;
      return route.fulfill({json:{...raw,id:file.split('/').at(-2)}});
    }
    if (file.startsWith('api/lab/experiments/')) return route.fulfill({json:{...data,id:file.split('/').at(-1)}});
    return route.fulfill({status:404});
  });
  const site='http://localhost:7069/';
  const lab=page.locator('#lab-host');
  const screenshot=async name=>{if(captures) await page.screenshot({path:captures+'/'+name+'.png'});};
  const act=(name,id)=>lab.locator('[data-act="'+name+'"]'+(id?'[data-id="'+id+'"]':'')).first();
  const go=async pageName=>{await act('page',pageName).click();await lab.locator('h1').waitFor();};
  const noOverflow=async name=>{
    const dimensions=await lab.evaluate(el=>{
      const shadow=el.shadowRoot;
      return ['.layout','.viewport','.top','.content','.body'].map(s=>{
        const item=shadow.querySelector(s);
        return [s,item.clientWidth,item.scrollWidth];
      });
    });
    assert.deepEqual(dimensions.filter(([,w,total])=>total>w+1),[],name+' · '+JSON.stringify(dimensions));
  };
  await page.goto(site);
  await page.click('#lab-btn');
  const points=lab.locator('.plot').first().locator('[data-node]');
  await points.first().waitFor({state:'visible'});
  await screenshot('lab-main');
  const count=await points.count();
  assert.equal(count,data.summary.pairs.filter(p=>p.proposed>0 && p.acceptance_pct!=null).length);
  const expectPoints=async n=>{
    // SVG layout follows the container's ResizeObserver notification.
    if(n>0)await points.nth(n-1).waitFor({state:'visible'});
    assert.equal(await points.count(),n);
  };
  const fixture=lab.locator('[data-key=experiment]');
  const expectSource=async value=>page.waitForFunction(expected=>{
    const selector=document.querySelector('#lab-host')?.shadowRoot?.querySelector('[data-key=experiment]');
    return selector?.value===expected && !selector.disabled;
  },value);
  await fixture.selectOption('~inputs');
  await page.waitForFunction(()=>document.querySelector('#lab-host').shadowRoot.querySelector('[data-key=experiment]').value==='~inputs');
  await expectPoints(24);
  assert.equal(new URL(page.url()).hash,'#prefill');
  await page.evaluate(()=>history.back());
  await expectSource('~published');
  await expectPoints(count);
  assert.equal(new URL(page.url()).hash,'#research');
  await page.evaluate(()=>history.forward());
  await expectSource('~inputs');
  await expectPoints(24);
  await fixture.selectOption('~format');
  await expectSource('~format');
  await expectPoints(formatCount);
  assert.equal(new URL(page.url()).hash,'#format');
  assert.equal(await fixture.locator('option:checked').textContent(),'Plain text · 24 pairs');
  assert.match(await lab.locator('.body').innerText(),/B trailing whitespace only/);
  await lab.locator('[data-key=filter-checked]').selectOption('tasks');
  await expectPoints(12);
  await act('clear-filters').click();
  await expectPoints(formatCount);
  await page.evaluate(()=>history.back());
  await expectSource('~inputs');
  await page.evaluate(()=>history.forward());
  await expectSource('~format');
  await expectPoints(formatCount);
  await fixture.selectOption('~published');
  await page.waitForFunction(()=>document.querySelector('#lab-host').shadowRoot.querySelector('[data-key=experiment]').value==='~published');
  await expectPoints(count);
  await points.first().focus();
  await lab.locator('.tooltip').waitFor();
  await page.keyboard.press('ArrowRight');
  await page.keyboard.press('Enter');
  await lab.locator('.detail[open] .waterfall').waitFor();
  await screenshot('lab-detail');
  await page.keyboard.press('Escape');
  if (data.summary.comparisons.some(g=>g.quality_basis==='task_checks')) {
    await lab.locator('[data-key="filter-checked"]').selectOption('tasks');
    const verified=new Set(data.summary.comparisons.filter(g=>g.quality_basis==='task_checks').map(g=>g.workload));
    await expectPoints(data.summary.pairs.filter(p=>verified.has(p.workload) && p.proposed>0).length);
    await act('clear-filters').click();
    await expectPoints(count);
  }
  await act('zoom').click();
  await act('reset-chart').click();
  await expectPoints(count);
  await act('enlarge').click();
  await lab.locator('.detail[open] svg [data-node]').first().waitFor();
  await page.keyboard.press('Escape');
  async function download(action,ext) {
    const completed=page.waitForEvent('download');
    await act(action).click();
    const file=await completed;
    assert(file.suggestedFilename().endsWith(ext));
    return file.createReadStream();
  }
  assert.match(await text(await download('svg','.svg')),/<svg xmlns=/);
  assert.equal((await buffer(await download('png','.png'))).slice(1,4).toString(),'PNG');
  await act('export').click();
  assert.equal(JSON.parse(await text(await download('save-json','.json'))).id,data.id);
  assert.match(await text(await download('save-csv','.csv')),/draft_accepted/);
  assert.match(await text(await download('save-html','.html')),/Content-Security-Policy/);
  await page.keyboard.press('Escape');
  const taskFilter=lab.locator('[data-key="filter-workload"]');
  if (await taskFilter.count()) {
    await taskFilter.selectOption(data.summary.pairs[0].workload);
    await act('clear-filters').click();
    await points.first().waitFor();
  }
  await go('requests');
  await lab.locator('[data-key="time-zoom"]').fill('3');
  assert.equal(await lab.locator('.zoom-area').evaluate(el=>el.style.width),'300%');
  await lab.locator('[data-key="timeB"]').selectOption('');
  assert.equal(await lab.locator('.lanes').count(),1);
  for (const [width,lang] of [[1440,'en'],[1024,'zh'],[768,'en'],[390,'zh'],[320,'en']]) {
    await page.setViewportSize({width,height:900});
    await lab.locator('[data-key=lang]').selectOption(lang);
    for (const pageName of ['speculation','drafts','advisor','requests','quality','models','context','energy','stress','diagnostics','tune','regression','history','live']) {
      await go(pageName);
      assert.equal(await lab.locator('.rail [aria-current="page"]').getAttribute('data-id'),pageName);
      assert.equal(await lab.locator('#batch-planner').count(),0);
      await noOverflow(pageName+' '+width);
      if (width===1440 && ['drafts','requests','models','energy'].includes(pageName)) await screenshot('lab-'+pageName);
      if (width===390 && pageName==='speculation') await screenshot('lab-mobile');
    }
  }
  await page.keyboard.press('Escape');
  assert.equal(await page.isVisible('#lab-dialog'),false);
  await page.locator('#log .draft-link').first().click();
  await lab.locator('.detail[open]').waitFor();
  await page.keyboard.press('Escape');
  await page.keyboard.press('Escape');
  assert.deepEqual(writes,[]);
  await page.goto('https://fixture.github.io/ollama-hud/?standalone=1#prefill');
  await expectPoints(24);
  assert.equal(await fixture.inputValue(),'~inputs');
  await page.evaluate(()=>{ location.hash='#research'; });
  await expectSource('~published');
  await expectPoints(count);
  await page.goto('https://fixture.github.io/ollama-hud/?standalone=2#format');
  await expectSource('~format');
  await expectPoints(formatCount);
  await lab.locator('[data-key=lang]').selectOption('zh');
  assert.equal(await fixture.locator('option:checked').textContent(),'纯文本对照 · 24 对');
  await page.evaluate(()=>{ location.hash='#research'; location.hash='#prefill'; });
  await expectSource('~inputs');
  await expectPoints(24);
  await page.goto('https://fixture.github.io/ollama-hud/?standalone=3#edits');
  await expectSource('~edits');
  await expectPoints(editCount);
  await lab.locator('[data-key=lang]').selectOption('en');
  assert.match(await lab.locator('.body').innerText(),/Requested edits and measured draft counts/);
  await go('energy');
  assert.match(await lab.locator('.body').innerText(),/Early GPU clock vs. first text/);
  const clockPanel=lab.locator('.plot svg[aria-label="Early GPU clock vs. first text"]');
  await clockPanel.locator('[data-node]').first().focus();
  await page.keyboard.press('Enter');
  await lab.locator('.detail[open]').waitFor();
  assert.match(await lab.locator('.detail[open]').innerText(),/MHz/);
  await page.keyboard.press('Escape');
  await go('drafts');
  assert.match(await lab.locator('.body').innerText(),/Input edits vs. acceptance/);
  await page.goto('https://fixture.github.io/ollama-hud/?standalone=4#rejected');
  await expectSource('~rejected');
  await expectPoints(48);
  await lab.locator('[data-key=lang]').selectOption('en');
  assert.match(await lab.locator('.body').innerText(),/All proposals rejected/);
  await points.first().focus();
  await lab.locator('.tooltip').waitFor();
  await page.keyboard.press('Enter');
  await lab.locator('.detail[open] .waterfall').waitFor();
  const pickPair=lab.locator('.detail[open] [data-key=inspect-pair]');
  assert.equal(await pickPair.locator('option').count(),48);
  const selected=await pickPair.inputValue();
  await pickPair.selectOption({index:47});
  assert.notEqual(await pickPair.inputValue(),selected);
  assert((await lab.locator('.detail[open]').textContent()).includes(await pickPair.inputValue()));
  await page.setViewportSize({width:360,height:850});
  assert(await lab.locator('.detail[open]').evaluate(el=>el.scrollWidth<=el.clientWidth+1));
  await page.setViewportSize({width:1440,height:920});
  await page.keyboard.press('Escape');
  await page.goto('https://fixture.github.io/ollama-hud/#planner');
  await expectSource('~planner');
  assert.equal(await lab.locator('#batch-planner').count(),0);
  for (const [volume,decision] of [['1','Keep off'],['20','Retest'],['100','Enable']]) {
    await act('demo-volume',volume).click();
    assert.equal(await act('demo-volume',volume).getAttribute('aria-pressed'),'true');
    assert.equal(await lab.locator('.plan-table tbody tr').first().locator('b').first().innerText(),decision);
  }
  await act('plan-detail').click();
  assert.equal(await act('plan-retest').count(),0);
  await page.keyboard.press('Escape');
  assert.deepEqual(writes,[]);
  await page.goto('https://fixture.github.io/ollama-hud/?recording=drafts');
  await page.locator('#play-peak:visible').waitFor();
  await page.selectOption('#log-source','test');
  const draftLog=page.locator('#log .draft-link');
  await draftLog.first().waitFor();
  assert.equal(await draftLog.count(),4);
  assert.match(await page.locator('#demo-note').textContent(),/Qwen2\.5/);
  await draftLog.first().click();
  await lab.locator('.detail[open]').waitFor();
  assert.deepEqual(outsideProject,[]);
  assert.deepEqual(writes,[]);
  local=true;
  await page.setViewportSize({width:1440,height:920});
  await page.goto(site+'?profile=1#research');
  await expectPoints(count);
  await expectSource(data.id);
  // This is a different dataset source with the same hash and model tag.
  await fixture.selectOption('~published');
  await expectSource('~published');
  await page.evaluate(()=>history.back());
  await expectSource(data.id);
  assert(!page.url().includes(data.id));
  assert.deepEqual(writes,[]);
  if (data.mode==='ab' && data.status==='completed') {
    await go('advisor');
    assert.deepEqual(plans,[]);
    const planner=lab.locator('#batch-planner');
    const calculate=planner.locator('button');
    await planner.locator('[name=ttft_ms]').fill('150');
    await planner.locator('[name=wall_ms]').fill('600');
    await planner.locator('[name=wall_ms]').press('Enter');
    await act('plan-detail').waitFor();
    assert.deepEqual(plans,[{id:data.id,requests:100,start:'off',ttft_ms:150,wall_ms:600}]);
    assert.match(await lab.locator('.plan-table').textContent(),/0\/6 · 6\/6/);
    assert.match(await lab.locator('.plan-table').textContent(),/114 \/ 217/);
    assert.equal(JSON.parse(await text(await download('save-plan','-plan.json'))).groups[0].break_even_requests,114);
    await screenshot('lab-batch');
    await lab.locator('[data-key=lang]').selectOption('zh');
    await page.setViewportSize({width:320,height:844});
    await noOverflow('batch-mobile');
    await screenshot('lab-batch-mobile');
    await act('plan-detail').click();
    await lab.locator('.detail[open]').waitFor();
    assert.match(await lab.locator('.detail').textContent(),/保守估计条数/);
    assert.match(await lab.locator('.detail').textContent(),/50,690 ms/);
    assert.match(await lab.locator('.detail').textContent(),/预加载只计一次/);
    assert.deepEqual(JSON.parse(await text(await download('save-retest','-retest.json'))).workloads,['json']);
    await page.keyboard.press('Escape');
    await planner.locator('[name=requests]').fill('16');
    assert.equal(await act('save-plan').count(),0);
    await calculate.click();
    await lab.locator('.notice:visible').waitFor();
    assert.match(await lab.locator('.notice').textContent(),/Unavailable <study>/);
    assert(await calculate.isEnabled());
    assert.equal(await act('save-plan').count(),0);
    await page.setViewportSize({width:1440,height:920});
    await fixture.selectOption('~published');
    await expectSource('~published');
    await go('advisor');
    await planner.locator('[name=start]').selectOption('cold');
    await calculate.click();
    await act('plan-detail').click();
    assert.deepEqual(plans.at(-1),{example:'ab',requests:100,start:'cold'});
    await act('plan-retest').click();
    await lab.locator('#launch').waitFor();
    assert.equal(await lab.locator('#launch [name=workloads]:checked').inputValue(),'json');
    assert.deepEqual(writes,[]);
  }
  await page.goto(site);
  await page.click('#lab-ab');
  await lab.locator('#launch').waitFor();
  await page.setViewportSize({width:320,height:844});
  await noOverflow('editor-mobile');
  await page.setViewportSize({width:1440,height:920});
  await screenshot('lab-editor');
  await noOverflow('editor');
  if(plainIds.length){
    const control=act('workloads','plain');
    await control.locator('xpath=ancestor::details/summary').click();
    await control.click();
    assert.equal(await lab.locator('[name=max_tokens]').inputValue(),'256');
    assert.deepEqual(await lab.locator('[name=workloads]:checked').evaluateAll(list=>list.map(e=>e.value)),plainIds);
  }
  await act('workloads','strict').click();
  assert.equal(await lab.locator('[name=max_tokens]').inputValue(),'512');
  assert.deepEqual(await lab.locator('[name=workloads]:checked').evaluateAll(list=>list.map(e=>e.value)),
    ['copy','edit','strict_copy','strict_edit']);
  await act('workloads','prefix').click();
  assert.deepEqual(await lab.locator('[name=workloads]:checked').evaluateAll(list=>list.map(e=>e.value)),
    ['prefix_0','prefix_48','prefix_192','prefix_384']);
  assert.equal(await lab.locator('[name=contexts]:checked').inputValue(),'8192');
  assert.deepEqual(writes,[]);
  await lab.locator('[name=mode]').selectOption('stress');
  await act('duration','300').click();
  assert.equal(await lab.locator('[name=duration_s]').inputValue(),'300');
  await lab.locator('[name=mode]').selectOption('tune');
  assert.equal(await lab.locator('[name=objective] option[value=energy]').count(),0);
  await lab.locator('[name=mode]').selectOption('ab');
  if (await lab.locator('[name=backend] option[value="llama-server"]').count()) {
    await lab.locator('[name=backend]').selectOption('llama-server');
    assert.equal(await lab.locator('[name=ngram_n]').count(),1);
    assert.equal(await lab.locator('[name=keep_alive_s]').count(),0);
    await lab.locator('[name=backend]').selectOption('ollama');
    assert.equal(await lab.locator('[name=ngram_n]').count(),0);
  }
  await lab.locator('.advanced summary').click();
  await lab.locator('[name=trace]').check();
  await lab.locator('[name=kv]').selectOption('q8_0');
  assert.equal(await lab.locator('[name=flash]').inputValue(),'on');
  // The final edit stays focused until pointerdown on Start. Its blur must not
  // replace the button between pointerdown and click.
  await lab.locator('[name=max_tokens]').fill('96');
  await lab.locator('#launch [type=submit]').click();
  await lab.locator('.chart').first().waitFor();
  assert.equal(writes.length,1);
  assert.equal(writes[0][0],'/api/lab/experiments');
  assert.equal(writes[0][1].trace,true);
  assert.equal(writes[0][1].max_tokens,96);
  assert.equal(writes[0][1].save_outputs,false);
  await act('export').click();
  const raw=JSON.parse(await text(await download('save-raw','-raw.json')));
  assert.equal(raw.id,'new-study');
  assert.equal(raw.records.length,data.records.length);
  assert.equal(raw.summary,undefined);
  await page.keyboard.press('Escape');
  await go('history');
  const inputs=lab.locator('[data-key="combine-id"]');
  await inputs.first().check();
  assert(await act('combine').isDisabled());
  const pages=lab.locator('.history-table [data-act="list-page"]');
  assert.equal(await inputs.count(),40);
  await pages.last().click();
  assert((await inputs.count())<40);
  await inputs.first().check();
  await pages.first().click();
  assert(await inputs.first().isChecked());
  await act('combine').click();
  await lab.locator('.combined-sources').waitFor();
  await go('advisor');
  assert.equal(await lab.locator('#batch-planner').count(),0);
  assert.equal(writes.at(-1)[0],'/api/lab/combine');
  assert.equal(writes.at(-1)[1].ids.length,2);
  assert.equal(await lab.locator('[data-act="page"][data-id="new"]').count(),0);
  await act('export').click();
  assert.equal(await lab.locator('[data-act="save-config"]').count(),0);
  assert.equal(await lab.locator('[data-act="save-raw"]').count(),0);
  await page.keyboard.press('Escape');
  await act('exit-compare').click();
  await lab.locator('.history-table').waitFor();
  assert.deepEqual(errors,[]);
  console.log('Research Lab · real recorded rows, scoped UI fixtures, both languages, 5 widths, keyboard, downloads and launch payload OK');
} catch(error) {
  console.error(errors);
  throw error;
} finally {await browser.close();}
