// node --test tests/lab.mjs · no inference, network, or browser dependency
import {test} from 'node:test';
import assert from 'node:assert/strict';
import {readFileSync} from 'node:fs';
import {normalize,select,overview,drafts,requestTimes,traces,pathFor,comparisonIds,pairedLookup,api,landing,initialSource,savedRun,clockSummary} from '../web/lab/data.mjs';
import {preferences,html,label,listPages,rate,ratio,time} from '../web/lab/ui.mjs';
import {svg,registry,ticks,zoom} from '../web/lab/charts.mjs';
import {scatter,speculation,draftView,advisor} from '../web/lab/analytics.mjs';
import {recordDetails,requests,quality,live} from '../web/lab/inspect.mjs';
import {models,context,stress,energy,diagnostics,kvEstimate} from '../web/lab/views.mjs';
import {editor,template,issues,requestCount,progress,tuning,regression,history,combineBar,historyRows,launchPreview} from '../web/lab/studio.mjs';
import {csv,comparisonCsv,report,exportDialog} from '../web/lab/export.mjs';
import {studyNavigation} from '../web/lab/app.mjs';
import {plannable,planOptions,planDetail,batchPlanner} from '../web/lab/planner.mjs';

const data=JSON.parse(readFileSync(new URL('../docs/benchmarks/rtx2080-ab.json',import.meta.url)));
const example=normalize(data);
const draft=(accepted,generated,status='measured')=>({drafts:{accepted,generated,status}});
const caps={enabled:true,models:[{name:'m',local:true},{name:'n',local:true,direct:true}],
  features:['speculative','direct','ctx','ngram_n','keep_alive','kv','flash','trace'],tasks:[{id:'copy'}]};

test('recorded experiment renders a point per attributable pair, with bounded default axes',()=>{
  const current=select(example),spec=scatter(current),markup=String(svg(spec));
  const expected=data.summary.pairs.filter(p=>p.proposed>0 && p.acceptance_pct!=null);
  assert(expected.length>0);
  assert.equal(spec.points.length,expected.length);
  assert.equal((markup.match(/data-node=/g)||[]).length,expected.length);
  assert.deepEqual(spec.range,[0,100]);
  assert.match(markup,/1\.0×/);
  assert.doesNotMatch(markup,/NaN|Infinity|undefined/);
  for (const point of spec.points) {
    const pair=example.byPair.get(String(point.id));
    const a=example.byId.get(pair.off_id),b=example.byId.get(pair.on_id);
    assert.equal(a.pair,b.pair);
    assert(Math.abs(a.wall_ms/b.wall_ms-point.y)<1e-8);
    assert(Math.abs(100*b.drafts.accepted/b.drafts.generated-point.x)<1e-8);
  }
});

test('no proposal, full rejection, unavailable and ambiguous are distinct',()=>{
  assert.equal(drafts(draft(0,0)).acceptancePct,null);
  assert.equal(drafts(draft(0,3)).acceptancePct,0);
  assert.equal(drafts(draft(3,3)).acceptancePct,100);
  assert.equal(drafts(draft(2,3)).contributionPct,null);
  assert.equal(drafts(draft(2,1)),null);
  assert.equal(drafts(draft(1,3,'ambiguous')),null);
  assert.equal(drafts({}),null);
  const study=select({...example,pairs:[{proposed:0,accepted:0,rejected:0,speedup:1.5},{speedup:.5}]});
  assert.equal(study.eligible.length,0);
  assert.equal(study.none.length,1);
  assert.equal(study.missing,1);
  assert.equal(overview(study).weighted,null);
  assert.equal(overview(study).proposed,0);
});

test('the task-check view preserves whole comparison groups and removes censored speedups',()=>{
  const approved=select(example,{checked:'tasks'});
  assert(approved.comparisons.length>0);
  assert(approved.comparisons.length<example.comparisons.length);
  assert(approved.comparisons.every(g=>g.quality_basis==='task_checks'));
  assert.equal(approved.pairs.length,approved.comparisons.reduce((n,g)=>n+g.n,0));
  assert.equal(approved.records.length,approved.pairs.length*2);
  assert(approved.records.every(r=>r.quality.passed===true));
  assert(!approved.pairs.some(p=>p.workload==='mutate_5'));
  const symbols=scatter(approved).points.map(p=>p.shape);
  assert(new Set(symbols).size>1);
  const none=select(example,{checked:'tasks',workload:'mutate_5'});
  assert.equal(none.pairs.length,0);
  assert.match(String(speculation({study:none})),/clear-filters/);
});

test('published input sweep uses observed prompt lengths and measured wall ratios',()=>{
  const raw=JSON.parse(readFileSync(new URL('../docs/benchmarks/rtx2080-input.json',import.meta.url)));
  const study=select(normalize(raw));
  const specs=[];
  const page=String(speculation({study,chart:spec=>{specs.push(spec);return '';}}));
  const effect=specs.find(s=>s.title==='Actual input vs. wall speedup');
  assert.match(page,/Fixed JSON task/);
  assert.equal(effect.points.length,24);
  assert.equal(new Set(effect.points.map(p=>p.x)).size,4);
  assert.equal(new Set(study.pairs.map(p=>p.acceptance_pct)).size,1);
  assert.equal(new Set(raw.records.map(r=>r.output_hash)).size,1);
  for(const p of effect.points){
    const pair=study.byPair.get(p.id);
    assert.equal(p.x,study.byId.get(pair.on_id).prompt_tokens);
    assert.equal(p.y,pair.speedup);
  }
});

test('clock evidence needs the active board, the request interval and a conservative first-text boundary',()=>{
  const fixture={board_scope:'active_nvidia_0',wall_ms:800,ttft_ms:18.7,
    samples:[{ms:18,clock_mhz:1100},{ms:-1,clock_mhz:10},{ms:850,clock_mhz:4000},{ms:16,clock_mhz:915},
      {ms:4,clock_mhz:690},{ms:35,gpu_w:29.5},{ms:40,clock_mhz:2000}]};
  const read=clockSummary(fixture);
  assert.equal(read.low,690);assert.equal(read.high,2000);
  assert.equal(read.first.clock_mhz,690);assert.equal(read.first.ms,4);
  assert.equal(clockSummary({...fixture,board_scope:'device_0_only'}),null);
  assert.equal(clockSummary({...fixture,samples:[]}),null);
  assert.equal(clockSummary({...fixture,ttft_ms:4.9}).first,null);
  assert.equal(clockSummary({...fixture,ttft_ms:801}).first,null);
  const data=JSON.parse(readFileSync(new URL('../docs/benchmarks/rtx2080-edits.json',import.meta.url)));
  const study=select(normalize(data)),specs=[];
  String(energy({study,chart:spec=>{specs.push(spec);return '';}}));
  const early=specs.find(s=>s.title==='Early GPU clock vs. first text');
  const timed=specs.find(s=>s.title==='GPU SM clock over time');
  assert(timed.points.length>0 && timed.points.length<=800);
  assert(early.points.length>0 && early.points.length<study.records.length);
  for(const p of early.points){
    const r=study.byId.get(p.id), sample=clockSummary(r).first;
    assert.equal(p.x,sample.clock_mhz);
    assert(sample.ms+1<=r.ttft_ms);
    assert.equal(p.y,r.ttft_ms);
  }
});

test('the controlled edit series keeps zero proposals outside the acceptance chart',()=>{
  const raw=JSON.parse(readFileSync(new URL('../docs/benchmarks/rtx2080-edits.json',import.meta.url)));
  const study=normalize(raw),all=select(study);
  assert.equal(all.pairs.length,48);
  const defined=all.pairs.filter(p=>p.proposed>0);
  assert.equal(all.eligible.length,defined.length);
  assert.equal(all.none.length,all.pairs.length-defined.length);
  assert(all.none.every(p=>p.acceptance_pct==null));
  const text=String(speculation({study:all,chart:()=>null}));
  assert.match(text,/Requested edits and measured draft counts/);
  assert.match(text,/B median accepted/);
  const tasks=new Map(raw.tasks.map(t=>[t.id,t]));
  for (const p of all.pairs) {
    const row=study.byId.get(p.on_id);
    assert.equal(tasks.get(p.workload).edit_pct,row.edit_pct);
    assert.equal(row.quality.requested_rows,row.edit_pct/5);
  }
});

test('all-rejected native requests have real points at zero, not a no-proposal category',()=>{
  const raw=JSON.parse(readFileSync(new URL('../docs/benchmarks/rtx2080-rejected.json',import.meta.url)));
  const study=normalize(raw),all=select(study),points=scatter(all).points;
  assert.equal(points.length,48);
  assert.equal(all.none.length,0);
  assert.equal(all.missing,0);
  for (const p of points){
    const pair=study.byPair.get(p.id);
    assert.equal(p.x,0);
    assert(pair.proposed>0 && pair.accepted===0 && pair.rejected===pair.proposed);
    assert(Math.abs(pair.off_ms/pair.on_ms-p.y)<1e-8);
  }
  assert.match(String(speculation({study:all,chart:()=>null})),/All proposals rejected/);
});

test('published formatting experiment retains strict outcomes and separates whitespace-only differences',()=>{
  const raw=JSON.parse(readFileSync(new URL('../docs/benchmarks/rtx2080-format.json',import.meta.url)));
  const study=normalize(raw),all=select(study),checked=select(study,{checked:'tasks'});
  assert.equal(all.pairs.length,24);
  assert.equal(all.eligible.length,24);
  assert.equal(checked.pairs.length,12);
  assert.deepEqual(new Set(checked.pairs.map(p=>p.workload)),new Set(['strict_copy','strict_edit']));
  for (const pair of all.pairs) {
    const a=study.byId.get(pair.off_id),b=study.byId.get(pair.on_id);
    assert.equal(b.quality.line_ends_match,true);
    assert.equal(b.quality.exact,pair.workload.startsWith('strict_'));
    assert.equal(b.quality.passed,b.quality.exact);
    assert(Math.abs(a.wall_ms/b.wall_ms-pair.speedup)<1e-8);
  }
  const render=()=>String(speculation({study:all,chart:()=>null}));
  assert.match(render(),/B trailing whitespace only/);
  assert.match(render(),/5\.809×/);
  assert.match(render(),/4\.873×/);
  preferences('zh',false);
  try {assert.match(render(),/B 仅行尾空白不同/);} finally {preferences('en',false);}
});

test('disputed counter sources stay visible without a derived acceptance',()=>{
  const row={drafts:{status:'ambiguous',reason:'counter_disagreement'},draft_evidence:{
    task_log:{status:'measured',accepted:20,proposed:48},
    statistics_delta:{status:'measured',accepted:20,proposed:96}
  }};
  const text=String(recordDetails(row));
  assert.equal(drafts(row),null);
  assert.match(text,/20 \/ 48/);
  assert.match(text,/20 \/ 96/);
  assert.doesNotMatch(text,/41.7%|20.8%/);
  preferences('zh',false);
  try {
    assert.match(String(recordDetails(row)),/不同来源的计数不一致/);
    assert.match(label('concurrent_requests'),/并发请求/);
    assert.match(label('batch_zero'),/整批/);
    assert.match(label('prefix_384'),/384 行前文/);
    assert.match(label('strict_copy'),/纯文本复制/);
  } finally {preferences('en',false);}
});

test('a larger actual slot is labelled, and an unverified context cannot appear in charts',()=>{
  preferences('en',false);
  const raw=select(example);
  const changed={...raw.groups[0],ctx:1024,slot_context:{median:2048},verified_n:0,ctx_mismatch_n:1};
  const specs=[];
  const page=String(context({study:{...raw,groups:[changed]},chart:g=>{specs.push(g);return '';}}));
  assert.match(page,/Observed slot/);
  assert.match(page,/2,048 ≠ 1,024/);
  assert.equal(specs.length,8);
  assert(specs.every(g=>g.points.length===0));
  const row={ctx:1024,observed:{slot_context:2048},context_used:404,slot_remaining:620};
  assert.match(String(recordDetails(row)),/1,644/);
  assert.match(csv(raw),/observed_slot_context/);
});

test('ratio of medians, median of ratios and weighted/unweighted acceptance stay distinct',()=>{
  const pairs=[{off_ms:20,on_ms:10,proposed:1,accepted:1,acceptance_pct:100,speedup:2,saved_ms:10},
    {off_ms:10,on_ms:50,proposed:9,accepted:0,acceptance_pct:0,speedup:.2,saved_ms:-40}];
  const o=overview({pairs,eligible:pairs});
  assert.equal(o.ratio,.5);
  assert.equal(o.speedup,1.1);
  assert.equal(o.weighted,10);
  assert.equal(o.average,50);
  assert.equal(o.saved,-30);
});

test('normalization refuses missing, unverified or mismatched source requests',()=>{
  const pair=data.summary.pairs[0];
  const records=[example.byId.get(pair.off_id),example.byId.get(pair.on_id)];
  const check=r=>normalize({...data,records:r,summary:{pairs:[pair]}}).pairs.length;
  assert.equal(check(records),1);
  assert.equal(check(records.slice(0,1)),0);
  assert.equal(check([{...records[0],verified:false},records[1]]),0);
  assert.equal(check([{...records[0],pair:'other'},records[1]]),0);
  assert.equal(check([{...records[0],status:'error'},records[1]]),0);
  assert.throws(()=>normalize({schema_version:9}));
  assert.throws(()=>pathFor('../outside'));
});

test('step chart requires mutually consistent per-token and per-step evidence',()=>{
  const r=draft(2,4);
  Object.assign(r.drafts,{verification_steps:2,steps:[{accepted:2,generated:3},{accepted:0,generated:1}]});
  const result=traces([r]);
  assert.deepEqual(result.lengths,[[1,1],[3,1]]);
  assert.deepEqual(result.rejected,[[1,2]]);
  assert.deepEqual(result.positions.map(p=>p.pct),[50,100,0]);
  r.drafts.generated=5;
  assert.equal(traces([r]).steps,0);
});

test('timeline anchors only trusted offsets and does not sum server phases',()=>{
  assert.deepEqual(requestTimes({load_ms:20,ttft_ms:2}),[]);
  const spans=requestTimes({wall_ms:10,ttft_ms:2,prefill_ms:20,decode_ms:12,load_ms:3});
  assert.deepEqual(spans.map(({start,end})=>[start,end]),[[0,10],[0,2],[2,10]]);
  assert.equal(requestTimes({wall_ms:10,ttft_ms:11}).length,1);
  assert.equal(kvEstimate({parameters:7e9},4096),null);
  assert.equal(kvEstimate({kv_f16_bytes_per_token:1024,context_length:8192},4096,2),8);
  assert.equal(kvEstimate({kv_f16_bytes_per_token:1024,context_length:1024},4096),null);
});

test('bounded zoom, tick spacing and long plots',()=>{
  assert.deepEqual(zoom([0,100],[0,100],.5,99),[50,100]);
  assert.deepEqual(zoom([0,100],[25,75],10),[0,100]);
  assert.deepEqual(ticks([0,100],5).map(([n])=>n),[0,20,40,60,80,100]);
  const base=scatter(select(example));
  const points=Array.from({length:108},(_,i)=>({...base.points[0],x:i%101,y:1+i/100}));
  const legend=Array.from({length:18},(_,i)=>({color:'#81d8ff',label:'Workload '+i}));
  for (const width of [246,390,760,1400]) {
    const markup=String(svg({...base,points,legend},{width}));
    assert.equal((markup.match(/data-node=/g)||[]).length,108);
    assert.match(markup,/Workload 17/);
    assert.doesNotMatch(markup,/NaN|Infinity/);
  }
});

test('all views render the actual recording and explicit missing fields in both languages',()=>{
  for (const lang of ['zh','en']) {
    preferences(lang,false);
    const state={sample:true,filters:{},search:'',historyFilter:'',editor:template(caps,'m')};
    for (const view of [speculation,draftView,advisor,requests,quality,models,context,stress,energy,
      diagnostics,tuning,regression,history,live,editor]) {
      const {chart,items}=registry();
      const result=String(view({study:select(example),chart,caps,headers:[],state,telemetry:()=>({})}));
      assert.doesNotMatch(result,/NaN|Infinity|\[object Object\]/,view.name);
      for (const spec of items) {
        if (!spec.points.length) continue;
        const graphic=String(svg(spec,{width:320}));
        assert.doesNotMatch(graphic,/NaN|Infinity|undefined/);
      }
    }
    assert.match(String(recordDetails({})),/N\/A/);
  }
  preferences('en',false);
});

test('template and unsupported controls follow runtime capabilities',()=>{
  const c=template(caps,'m');
  assert.equal(requestCount(c),12);
  assert.equal(requestCount({...c,mode:'tune'}),28);
  assert.deepEqual(issues(c,caps),[]);
  assert(issues({...c,contexts:[512],max_tokens:512},caps).length);
  assert(issues({...c,kv:'q4_0'},caps).length);
  assert(issues({...c,mode:'tune',models:['m','n']},caps).length);
  assert.equal(template({...caps,features:[]},'m').mode,'compare');
  const form=cfg=>String(editor({state:{editor:cfg},headers:[],caps}));
  assert.doesNotMatch(form(c),/name="ngram_n"/);
  assert.doesNotMatch(form(c),/name="gpu_layers"/);
  assert.match(form(c),/name="keep_alive_s"/);
  assert.doesNotMatch(form({...c,mode:'tune'}),/value="energy"/);
  assert.match(form({...c,models:['n'],backend:'llama-server'}),/name="ngram_n"/);
  const foreign=String(progress({status:'running',owned:false}));
  assert.doesNotMatch(foreign,/data-act="(pause|cancel)"/);
});

test('untrusted text is inert in the web workspace, CSV, SVG and script-free report',()=>{
  const hostile='</title><img src=x onerror="alert(1)"><script>bad()</script>';
  const study=normalize({...data,name:hostile,notes:hostile,records:[{...data.records[0],id:'=FORMULA',output:hostile}]});
  const doc=report(study);
  assert.match(doc,/Content-Security-Policy/);
  assert.doesNotMatch(doc,/<script|<img/);
  assert.match(doc,/&lt;script&gt;/);
  assert.match(csv(study),/"'=FORMULA"/);
  assert.doesNotMatch(csv(study),/onerror/);
  assert.doesNotMatch(String(html`<div>${[hostile]}</div>`),/<script/);
  assert.doesNotMatch(String(svg({...scatter(select(example)),title:hostile})),/<script/);
  assert.equal(label('__proto__'),'__proto__');
});

test('multi-study history selection is explicit, bounded and rejects active or empty runs',()=>{
  const rows=Array.from({length:10},(_,i)=>({id:String(i),name:'study '+i,
    status:i===2?'running':'completed',progress:{done:i}}));
  const all=rows.map(r=>r.id);
  const ids=comparisonIds(rows,['unknown',...all,'1']);
  assert.deepEqual(ids,['1','3','4','5','6','7']);
  assert.equal((String(historyRows({combineIds:ids},rows)).match(/data-key="combine-id"/g)||[]).length,8);
  assert.match(String(combineBar({combineIds:['1']},rows)),/data-act="combine" disabled/);
  assert.doesNotMatch(String(combineBar({combineIds:ids},rows)),/data-act="combine" disabled/);
  rows[1].progress.done=4096;
  assert.match(String(combineBar({combineIds:ids},rows)),/data-act="combine" disabled/);
});

test('failed and partially imported experiments retain individual inspection without combine or baseline access',()=>{
  const row={status:'completed',data_quality:'measured',progress:{done:4,total:4},models:['m']};
  const imported={...row,status:'imported',source_status:'completed',source_data_quality:'measured'};
  const updates=[row,imported,{...imported,source_status:'failed'},{...row,status:'failed'},
    {...row,status:'stopped'},{...row,status:'cancelled'},{...row,status:'interrupted'},
    {...imported,coverage:{schedule_complete:false}},{...row,progress:{done:2,total:4}},
    {...row,data_quality:'partial',coverage:{complete:false,schedule_complete:true}}];
  const headers=updates.map((h,i)=>({...h,id:'run'+i,name:'Run '+i}));
  const html=String(historyRows({},headers));
  assert.deepEqual(comparisonIds(headers,headers.map(h=>h.id)),['run0','run1','run9']);
  assert.equal((html.match(/data-act="choose"/g)||[]).length,headers.length);
  assert.equal((html.match(/data-key="combine-id"/g)||[]).length,3);
  assert.equal((html.match(/data-act="baseline"/g)||[]).length,2);
});

test('only recognized fragments resolve and history restores local selections without serializing their IDs',()=>{
  const location=new URL('https://site.github.io/ollama-hud/?standalone=1#research');
  const stack=[{href:location.href,state:{kept:true}}];
  let i=0;
  const history={
    get state(){return stack[i].state;},
    replaceState(state,_,href){stack[i]={state,href};location.href=href;},
    pushState(state,_,href){stack.splice(++i,Infinity,{state,href});location.href=href;},
    visit(index){i=index;location.href=stack[i].href;}
  };
  const nav=studyNavigation({history,location});
  const profile={id:'private-study-id',name:'Personal notes',mode:'ab',status:'completed'};
  assert.equal(nav.resolve([],null),'~published');
  assert.equal(nav.resolve([profile],null),profile.id);
  nav.remember(profile.id,'link');
  nav.remember('~published');
  nav.remember('~inputs');
  assert.equal(location.href,'https://site.github.io/ollama-hud/?standalone=1#prefill');
  nav.remember('~format');
  assert.equal(location.href,'https://site.github.io/ollama-hud/?standalone=1#format');
  assert.equal(stack.length,4);
  assert.equal(history.state.kept,true);
  assert.doesNotMatch(JSON.stringify(stack),/private-study-id|Personal notes/);
  history.visit(1);
  assert.equal(nav.resolve([profile],null),'~published');
  history.visit(0);
  assert.equal(nav.resolve([profile],null),profile.id);
  assert.equal(nav.resolve([],null),'~published');
  history.visit(2);
  assert.equal(nav.resolve([profile],profile.id),'~inputs');
  history.visit(3);
  assert.equal(nav.resolve([profile],profile.id),'~format');
  nav.remember(profile.id);
  assert.equal(location.hash,'');
  assert.equal(nav.resolve([profile],null),profile.id);
  nav.remember(null,'close');
  assert.equal(nav.resolve([profile],null),null);
  location.hash='#format';
  assert.equal(nav.resolve([profile],profile.id),'~format');
  location.hash='#edits';
  assert.equal(nav.resolve([profile],profile.id),'~edits');
  location.hash='#planner';
  const ready={...profile,progress:{done:12,total:12}};
  assert.equal(nav.resolve([{...ready,id:'unfinished',status:'running'},ready],null),ready.id);
  assert.equal(nav.resolve([],null),'~published');
  nav.remember(ready.id,'link');
  assert.equal(location.hash,'#planner');
  assert.doesNotMatch(JSON.stringify(history.state),/private-study-id/);
  nav.remember(null,'close');
  assert.equal(location.hash,'');
  for (const hash of ['#cancel','#new','#prefill?start=1','#format?run=1','#research/../api/lab','#private-study-id']) {
    location.hash=hash;
    assert.equal(nav.resolve([profile],null),undefined);
    nav.remember('~inputs');
    assert.equal(location.hash,hash);
  }
});

test('input and formatting controls remain separate from default tasks, and long tests disclose storage limits',()=>{
  const tasks=['copy','edit','free','strict_copy','strict_edit','strict_code','plain_5','plain_10','prefix_0','prefix_48','prefix_192','prefix_384'].map(id=>({id}));
  const available={...caps,tasks};
  const c=template(available,'m');
  const markup=String(editor({state:{editor:c},headers:[],caps:available}));
  assert.match(markup,/data-act="workloads" data-id="prefix"/);
  assert.match(markup,/data-act="workloads" data-id="strict"/);
  assert.match(markup,/data-act="workloads" data-id="plain"/);
  for (const task of tasks) assert.equal((markup.match(new RegExp('value="'+task.id+'"','g'))||[]).length,1);
  assert.match(String(launchPreview({...c,mode:'stress'},available,false)),/32 MiB/);
  assert.match(String(launchPreview({...c,mode:'stress'},available,false)),/4,096/);
});

test('engine readiness stays outside the request and native load is not added twice',()=>{
  const r={...data.records[0],startup_ms:12123,load_ms:12123,params:{backend:'llama-server'}};
  const panel=String(recordDetails(r));
  assert.match(panel,/Engine startup outside request/);
  assert.match(panel,/Included in startup/);
  assert(!requestTimes(r).some(t=>t.name==='startup_ms'||t.name==='load_ms'));
  assert.doesNotMatch(String(recordDetails({...r,params:{backend:'ollama'}})),/Included in startup/);
  assert.match(csv(example),/load_id,startup_ms,load_ms,request_load_ms,cache_prepare_ms/);
});

test('record details distinguish old alignment conflicts from direct row evidence',()=>{
  const original={...data.records[0],quality:{kind:'mutate',passed:false,exact:false,
    line_ends_match:true,unexpected_edits:41,target_correct:false}};
  const prior=String(recordDetails(original));
  assert.match(prior,/Legacy edit attribution/);
  const corrected={...original,runner_samples:4,quality:{...original.quality,
    edit_attribution:'content_then_line_ends_v2',rows_aligned:true,other_rows_changed:18,
    requested_rows:1,correct_target_rows:1,unexpected_edits:38,target_correct:true}};
  const detail=String(recordDetails(corrected));
  assert.match(detail,/Correct values \/ requested rows/);
  assert.match(detail,/Other rows changed, including spaces/);
  assert.match(detail,/Exact match still fails/);
  assert.doesNotMatch(detail,/Legacy edit attribution/);
  const sheet=csv(normalize({...data,records:[corrected]}));
  assert.match(sheet,/quality_correct_target_rows/);
  assert.match(sheet,/runner_samples/);
});

test('combined exports retain source attribution but offer no execution controls',()=>{
  const result=normalize({...data,id:'comparison',source_ids:['a','b'],source_names:['One','Two'],
    records:[{...data.records[0],experiment_id:'a'}]});
  const dialog=String(exportDialog(result));
  assert.match(dialog,/One/);
  assert.match(dialog,/Two/);
  assert.doesNotMatch(dialog,/save-config|copy-command|copy-config/);
  assert.match(csv(result),/"a","comparison"/);
  const markup=String(history({state:{},headers:[],mutable:true,study:result,canRun:true}));
  assert.doesNotMatch(markup,/data-act="reuse"/);
  assert.match(report(result),/read-only/);
});

test('comparison lookup matches the complete analysis stratum, including persisted launch controls',()=>{
  const config={model:'m',digest:'a',architecture:'q',quantization:'Q4',parameters:8e9,size_bytes:4300000000,
    workload:'copy',prompt_hash:'b',template:'v1',ctx:2048,max_tokens:128,parallel:1,
    edit_pct:null,seed:42,temperature:0,params:{ctx:2048,cache:'cold',nested:{a:1,b:2}}};
  const correct={...config,speedup:{median:1.1}}, group={...config,arm:'on'};
  const wrong={...correct,seed:43,speedup:{median:5.6}};
  const lookup=pairedLookup([wrong,correct]);
  assert.equal(lookup(group),correct);
  assert.equal(lookup({...group,params:{nested:{b:2,a:1},cache:'cold',ctx:2048,speculative:true}}),correct);
  assert.equal(lookup({...group,seed:43}),wrong);
  for (const field of Object.keys(config)) {
    const { [field]:removed,...partial }=group;
    assert.equal(lookup(partial),null,'missing '+field);
  }
  assert.equal(lookup({...group,params:{...config.params,cache:'warm'}}),null);
  for (const delta of [{arm:'off'},{phase:'search'},{phase:null},{source_mode:'stress'},{source_mode:'tune'},
    {experiment_id:'foreign'},{temperature:.1},{template:'v2'}]) assert.equal(lookup({...group,...delta}),null);
  assert.equal(pairedLookup([correct,correct])(group),null);
  const actual=pairedLookup(example.comparisons);
  assert.equal(example.groups.filter(g=>actual(g)).length,example.comparisons.length);
  assert(example.groups.filter(g=>g.arm!=='on').every(g=>actual(g)===null));
  const chart=()=>null;
  const markup=String(models({chart,study:{groups:[group],comparisons:[wrong,correct],pairs:[],models:[]}}));
  assert.match(markup,/1\.1×/);
  assert.doesNotMatch(markup,/5\.6×/);
});

test('position sweeps handle zero-length steps, the largest length and partially accepted prefixes',()=>{
  const lengths=[0,1,2,17,4096,4096];
  const steps=lengths.map((generated,i)=>({generated,accepted:i%2?generated:Math.min(3,generated)}));
  const record=draft(steps.reduce((n,s)=>n+s.accepted,0),steps.reduce((n,s)=>n+s.generated,0));
  Object.assign(record.drafts,{steps,verification_steps:steps.length});
  const result=traces([record]);
  assert.equal(result.steps,steps.length);
  assert.equal(result.positions.length,4096);
  for (const k of [1,2,3,4,17,18,4095,4096]) {
    const proposed=steps.filter(s=>s.generated>=k).length;
    const accepted=steps.filter(s=>s.accepted>=k).length;
    assert.deepEqual(result.positions[k-1],{position:k,proposed,accepted,pct:100*accepted/proposed});
  }
  assert.deepEqual(result.lengths,[[0,1],[1,1],[2,1],[17,1],[4096,2]]);
  assert.deepEqual(result.rejected,[[0,5],[4093,1]]);
});

test('local raw JSON downloads stay compact and are omitted for examples and combined studies',async t=>{
  assert.match(String(exportDialog(example,true)),/data-act="save-raw"/);
  assert.doesNotMatch(String(exportDialog(example)),/data-act="save-raw"/);
  assert.doesNotMatch(String(exportDialog({raw:{source_ids:['a','b']}},true)),/data-act="save-raw"/);
  t.mock.method(globalThis,'fetch',async (path,options)=>{
    assert.equal(path,'/api/lab/experiments/a/raw');
    assert.equal(options.mode,'same-origin');
    return new Response('{"records":[]}',{headers:{'Content-Type':'application/json'}});
  });
  const response=await api(pathFor('a')+'/raw');
  assert(response instanceof Blob);
  assert.equal(await response.text(),'{"records":[]}');
});

test('large tables render one bounded page and keep history selections across pages',()=>{
  const {paginate,draw}=listPages();
  let rowsRendered=0;
  const rows=Array.from({length:4096},(_,i)=>i);
  const first=String(paginate(rows,part=>{rowsRendered+=part.length;return part.join(',');},'Test',40));
  assert.equal(rowsRendered,40);
  assert.match(first,/data-section="0"/);
  const last=String(draw(0,102));
  assert.equal(rowsRendered,56);
  assert.match(last,/4094,4095/);
  const headers=rows.slice(0,105).map(i=>({id:String(i),name:'s'+i,status:'completed',progress:{done:5}}));
  const state={combineIds:['0']};
  historyRows(state,headers,paginate);
  state.combineIds.push('104');
  const part=String(draw(1,2));
  assert.equal((part.match(/data-key="combine-id"/g)||[]).length,25);
  assert.match(part,/value="104"[^>]+checked/);
  const group=example.groups[0];
  const study={...select(example),groups:rows.slice(0,300).map(i=>({...group,first_id:'first-'+i}))};
  const req=String(requests({study,state:{},paginate}));
  assert.equal((req.match(/data-act="group-stats"/g)||[]).length,16);
  assert.doesNotMatch(req,/first-299/);
});

test('regression downloads identify the compared runs independently of the selected study',()=>{
  const result={comparable:true,baseline_id:'base',candidate_id:'test',baseline_source_id:'id-m',candidate_source_id:'id-n',
    threshold_pct:10,changes:['speculative'],metrics:[{workload:'json',metric:'wall_ms',baseline:304,candidate:725,
    baseline_arm:'on',arm:'off',baseline_model:'x',model:'x',change_pct:138,status:'regression',unit:'%',
    n_baseline:6,n_candidate:6,baseline_ci95:[280,310]}]};
  const body=String(regression({headers:[{id:'base',name:'Measured original'},{id:'test',name:'Measured repeat'}],
    state:{comparison:result},study:example}));
  assert.match(body,/Measured original/);assert.match(body,/Measured repeat/);
  assert.match(body,/ON → OFF/);
  assert.match(body,/comparison-json/);assert.match(body,/comparison-csv/);
  const exported=comparisonCsv(result);
  assert.match(exported,/baseline_source_id,candidate_source_id/);
  assert.match(exported,/"base","test","id-m","id-n"/);
  assert.match(exported,/"on","off","wall_ms",304,725/);
  assert.match(exported,/"\[280,310\]"/);
  assert(comparisonCsv({...result,baseline_id:'=bad'}).includes("'=bad"));
});

test('cancellations and incomplete regressions retain explicit evidence scopes',()=>{
  const records=[{status:'ok',wall_ms:5},{status:'error'},{status:'cancelled'}];
  const summary={succeeded:1,failed:1,cancelled:1,success_pct:50,error_pct:50,stress:{}};
  const result=String(stress({study:{summary,records},chart:()=>null}));
  assert.equal((result.match(/50%/g)||[]).length,2);
  assert.doesNotMatch(result,/66\.7%/);
  const comparison={comparable:true,reason:'incomplete',descriptive_only:true,metrics:['acceptance_pct','consistent_pct']
    .map(metric=>({metric,status:'inconclusive',baseline:20,candidate:30,n_baseline:6,n_candidate:5}))};
  const describe=()=>String(regression({headers:[],state:{comparison}}));
  assert.match(describe(),/Median request acceptance/);
  assert.match(describe(),/Disjoint-pair consistency/);
  assert.match(describe(),/Descriptive comparison only/);
  assert.match(describe(),/6 \/ 5/);
  comparison.reason='comparable';
  comparison.descriptive_only=false;
  comparison.metrics[0].status='regression';
  assert.match(describe(),/Performance declined/);
  preferences('zh',false);
  try {
    assert.match(describe(),/性能下降/);
    assert.equal(label('regression'),'回归检测');
  } finally {preferences('en',false);}
});

test('draft scope includes unpaired ON requests while the timing view consumes verified pairs only',()=>{
  const recorded=example.byId.get(example.pairs[0].on_id);
  const study=select({...example,records:[{...recorded,pair:null,arm:'on',status:'ok',verified:true,...draft(2,5)}]});
  const detail=String(draftView({study,chart:()=>null}));
  assert.match(detail,/including those without a baseline/);
  assert.match(detail,/40%/);
  assert.match(detail,/60%/);
  const paired=String(speculation({study,chart:()=>null}));
  assert.match(paired,/Verified timed A\/B pairs only/);
});

test('rate and timing labels preserve missing, true zero and near-boundary observations',()=>{
  assert.equal(rate(null),'N/A');
  assert.equal(rate(0),'0%');
  assert.equal(rate(100),'100%');
  assert.equal(rate(100*33/48),'68.75%');
  assert.equal(rate(100*15/48),'31.25%');
  assert.notEqual(rate(99.996),rate(100));
  assert.notEqual(rate(.001),rate(0));
  assert.notEqual(ratio(.99997),ratio(1));
  assert.notEqual(time(.003),time(0));
  const unknown={records:[{id:'r',status:'ok',quality:{passed:null}}],pairs:[],tasks:[]};
  const html=String(quality({study:unknown,state:{}}));
  assert.doesNotMatch(html,/0 \/ 0/);
  assert.match(html,/N\/A/);
});

test('open shortcuts select usable experiments and retain the normal last selection',()=>{
  const headers=['tune','stress','ab','ab'].map((mode,i)=>({id:'study'+i,mode,status:'completed',progress:{done:1}}));
  headers[2].coverage={valid_pairs:0};
  const legacy={...headers[3],id:'old',source_format:'perf_spec_v0.4'};
  headers.unshift(legacy);
  assert.equal(landing(legacy),'requests');
  assert.equal(landing({config:{mode:'tune'}}),'tune');
  assert.equal(initialSource(headers,'study1','speculation','sample'),'study3');
  assert.equal(initialSource(headers,'study1',undefined,'sample'),'study1');
  assert.equal(initialSource([legacy],null,'speculation','sample'),'sample');
  assert.equal(savedRun(headers,'ab').id,'study3');
  const study={...select(example),raw:{...example.raw,tuning:null}};
  assert.match(String(tuning({headers,study})),/data-act="choose" data-id="study0"/);
  assert.match(String(stress({headers,study,chart:()=>null})),/data-act="choose" data-id="study1"/);
});

test('tuning distinguishes batch budgets, held-out metrics, cache costs and unavailable recommendations',()=>{
  const config=template(caps,'m','tune');
  const t={objective:'throughput',unit:'tok/s',challenger:1,verified:false,validation_pairs:3,
    candidates:['cold','warm'].map((cache,trial)=>({trial,phase:'validation',params:{cache,threads:0,gpu_layers:-1},
      valid:true,n:3,score:30,metrics:{cache_prepare_ms:trial?15:0,ttft_ms:12,wall_ms:100,batch_tps:30}}))};
  const view=()=>String(tuning({study:{raw:{config,tuning:t}},canRun:true}));
  assert.match(String(launchPreview(config,caps,false)),/Maximum measured batches/);
  assert.match(view(),/Cache setup outside request/);
  assert.match(view(),/15 ms/);
  assert.match(view(),/Prime prompt/);
  assert.doesNotMatch(view(),/data-act="apply-tuning"/);
  preferences('zh',false);
  try {
    assert.match(String(launchPreview(config,caps,false)),/最多计时批次/);
    assert.match(view(),/请求前缓存准备/);
    assert.match(view(),/预填充相同提示/);
  } finally {preferences('en',false);}
});

test('policy timing is labeled separately from verified work and counts unconfirmed outputs',()=>{
  const study=select(example);
  study.comparisons=[{...study.comparisons[0],quality_basis:'constraints_and_consistency'}];
  study.summary={...study.summary,policies:{n:3,checked_pairs:1,uncertain_pairs:2}};
  const view=String(advisor({study,chart:()=>null}));
  assert.match(view,/Constraints and consistency/);
  assert.match(view,/Uncertain outputs/);
  assert.match(view,/including failed checks or capped answers/);
});

test('batch planning only uses one finished local A/B study and explicit, positive limits',()=>{
  assert(plannable(data));
  assert(plannable({...data,status:'imported',source_status:'completed'}));
  for (const change of [{mode:'tune'},{status:'running'},{source_ids:['a','b']},{source_format:'perf_spec_v0.4'},
    {status:'imported',source_status:'interrupted'},{coverage:{schedule_complete:false}}]) {
    assert.equal(plannable({...data,...change}),false);
  }
  const fields={requests:'100',start:'off',ttft_ms:'',wall_ms:'124.5'};
  assert.deepEqual(planOptions(fields),{requests:100,start:'off',wall_ms:124.5});
  for (const ttft_ms of ['0','-1','86400001','NaN']) assert.throws(()=>planOptions({...fields,ttft_ms}));
  assert.equal(batchPlanner({study:example,state:{},mutable:false}),'');
});

test('batch results stay scoped to the full study, escape text and preserve config indices after sorting',()=>{
  const g={decision:'on',model:'<model>',workload:'json',ctx:2048,n:6,reason:{en:'<test>',zh:'<测试>'},
    off:{passed:0,total:6,unknown:2},on:{passed:6,total:6,unknown:0},
    retest_config:{max_tokens:256,parallel:1,repeats:6,warmups:2,cache:'cold'},net_saved_ms:3};
  const state={plan:{groups:[{...g,decision:'retest'},g]}};
  for (const lang of ['en','zh']) {
    preferences(lang,false);
    const view=String(advisor({study:select(example,{workload:'absent'}),state,mutable:true}));
    assert.match(view,lang==='en'?/Batch planner/:/批次规划/);
    assert.match(view,lang==='en'?/&lt;test&gt;/:/&lt;测试&gt;/);
    assert.match(view,/0\/6 · 6\/6/);
    assert.match(view,/data-act="plan-detail" data-id="1".*data-act="plan-detail" data-id="0"/s);
    const detail=String(planDetail(g,1,false,{max_tokens:128,cache:'warm'}));
    assert.match(detail,/128 → <b class="accent">256<\/b>/);
    assert.match(detail,lang==='en'?/Prime prompt →/:/预填充相同提示 →/);
    assert.doesNotMatch(view+detail,/<model>|NaN|undefined|data-act="plan-retest"/);
    assert.match(detail,/data-act="save-retest" data-id="1"/);
    assert.match(String(planDetail(g,1,true)),/data-act="plan-retest" data-id="1"/);
  }
  preferences('en',false);
});
