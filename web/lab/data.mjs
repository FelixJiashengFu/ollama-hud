// All data in this layer comes from the selected experiment or the HUD snapshot.
// In particular the browser never pairs requests by order, time, or model name.
export const finite = Number.isFinite;
export const list = value => Array.isArray(value) ? value : [];
export const unique = array => [...new Set(array.filter(value => value != null))];
export const sum = values => {
  const valid = values.filter(finite);
  return valid.length ? valid.reduce((a,b) => a+b,0) : null;
};
export function median(values) {
  const sorted = values.filter(finite).sort((a,b) => a-b);
  const mid = sorted.length >> 1;
  return !sorted.length ? null : sorted.length % 2 ? sorted[mid] : (sorted[mid-1]+sorted[mid])/2;
}

export const active = item => ['running','queued','paused','interrupted'].includes(item?.status);
export const changing = item => ['running','queued'].includes(item?.status);
export const combined = item => list(item?.source_ids).length>1;
// Each dataset has a natural entry point. Legacy timing imports lack verified
// draft evidence, so open the request table instead of an empty scatter plot.
export function landing(experiment) {
  if (experiment?.source_format==='perf_spec_v0.4') return 'requests';
  const mode=experiment?.mode ?? experiment?.config?.mode;
  return ({compare:'models',context:'context',tune:'tune',stress:'stress'})[mode] ?? 'speculation';
}
export function savedRun(headers,mode,skip) {
  return list(headers).find(h=>h.id!==skip && h.mode===mode && ['completed','imported'].includes(h.status)
    && h.source_format!=='perf_spec_v0.4' && h.progress?.done!==0 && (mode!=='ab'||h.coverage?.valid_pairs!==0));
}
export function initialSource(headers,previous,page,sample) {
  if (page!=='speculation') return previous ?? headers[0]?.id ?? sample;
  if (previous===sample) return sample;
  const current=headers.find(h=>h.id===previous);
  if (current?.mode==='ab' && current.source_format!=='perf_spec_v0.4' &&
    (active(current) || current.coverage?.valid_pairs!==0)) return current.id;
  return savedRun(headers,'ab')?.id ?? sample;
}
export const comparable = item => (item?.status==='completed' ||
  (item?.status==='imported' && item.source_status==='completed')) &&
  item.coverage?.schedule_complete!==false && item.progress?.done>0 &&
  (item.progress.total===undefined || item.progress.done===item.progress.total) && !combined(item);
export const baselineEligible = item => item?.baseline===true || (comparable(item) &&
  item.coverage?.complete!==false &&
  (item.status==='completed'?item.data_quality:item.source_data_quality)==='measured');
export function comparisonIds(headers,ids) {
  const allowed=new Set(headers.filter(comparable).map(h=>h.id));
  return unique(list(ids)).filter(id=>allowed.has(id)).slice(0,6);
}
export const pathFor = id => {
  if (typeof id !== 'string' || !/^[a-zA-Z0-9][a-zA-Z0-9_-]{0,127}$/.test(id)) throw Error('Invalid ID');
  return '/experiments/' + id;
};

// Artifacts may contain user-entered notes and model output. Never follow a
// redirect to another host or construct an endpoint from imported paths.
export async function api(path, data, signal) {
  const options = {cache:'no-store',redirect:'error',mode:'same-origin',
    signal: signal ?? AbortSignal.timeout(30000)};
  if (data !== undefined) Object.assign(options, {
    method:'POST', headers:{'Content-Type':'application/json'}, body:JSON.stringify(data)
  });
  const response = await fetch('/api/lab'+path, options);
  if (!response.ok) {
    const message = (await response.text()).slice(0,1500);
    let detail = message;
    try { detail = JSON.parse(message).error || message; } catch { /* Plain HTTP error. */ }
    throw Error('HTTP '+response.status+' · '+detail);
  }
  if (path.endsWith('/csv') || path.endsWith('/raw')) return response.blob();
  return response.json();
}

export function normalize(value) {
  if (value?.schema_version !== 1 || !Array.isArray(value.records) || typeof value.config !== 'object' || !value.config) {
    throw Error('Invalid experiment schema');
  }
  const summary = value.summary ?? {};
  const records = value.records.filter(record => record && typeof record.id === 'string');
  const byId = new Map(records.map(r => [r.id,r]));
  const pairs = list(summary.pairs).filter(pair => {
    const a = byId.get(pair?.off_id), b = byId.get(pair?.on_id);
    // Only Rust-validated pairs may be visualized. Never infer a speedup
    // from a draft rate or from a hand-picked predecessor in the timeline.
    return a && b && a.arm === 'off' && b.arm === 'on' && a.status === 'ok' && b.status === 'ok'
      && a.verified === true && b.verified === true && a.pair != null && a.pair === b.pair
      && pair.pair === a.pair && finite(pair.speedup) && pair.speedup > 0;
  });
  const byPair = new Map(pairs.map(pair => [String(pair.pair),pair]));
  return {raw:value,summary,records,byId,pairs,byPair,groups:list(summary.groups),
    comparisons:list(summary.comparisons), models:list(value.model_info).filter(m=>typeof m?.name==='string'),
    tasks:list(value.tasks).filter(t=>typeof t?.id==='string'), excluded:list(summary.excluded_pairs)};
}

export function select(study, filters = {}) {
  const matches = r => !r ? false : ['model','workload','ctx','max_tokens'].every(k =>
    !filters[k] || String(r[k]) === String(filters[k]));
  // Filter at the granularity of a complete Rust comparison. Dropping only
  // failed pairs within a group would change the denominator and its interval.
  const checkedOnly = filters.checked === 'tasks';
  const comparisons = study.comparisons.filter(g=>matches(g) && (!checkedOnly || g.quality_basis==='task_checks'));
  const keys = checkedOnly && new Set(comparisons.map(stratumKey));
  const pairs = study.pairs.filter(p=>matches(p) && (!keys || keys.has(stratumKey(p))));
  const included = checkedOnly && new Set(pairs.flatMap(p=>[p.off_id,p.on_id]));
  const records = study.records.filter(r=>matches(r) && (!included || included.has(r.id)));
  const eligible = pairs.filter(p => p.proposed > 0 && finite(p.acceptance_pct) && p.acceptance_pct >= 0 && p.acceptance_pct <= 100);
  const none = pairs.filter(p => p.proposed === 0);
  const missing = pairs.length-eligible.length-none.length;
  return {...study, records, pairs, eligible, none, missing,checkedOnly,comparisons,
    groups:study.groups.filter(g=>matches(g) && (!keys || keys.has(stratumKey(g))))};
}

export function overview({pairs,eligible}) {
  const counted = [...eligible,...pairs.filter(p=>p.proposed===0)];
  const proposed = sum(counted.map(p => p.proposed)), accepted = sum(counted.map(p => p.accepted));
  const identical = pairs.filter(p => typeof p.same_text === 'boolean');
  const off = median(pairs.map(p => p.off_ms)), on = median(pairs.map(p => p.on_ms));
  return {
    proposed, accepted, rejected:sum(counted.map(p => p.rejected)),
    weighted:proposed > 0 && finite(accepted) ? 100*accepted/proposed : null,
    average:eligible.length ? sum(eligible.map(p => p.acceptance_pct))/eligible.length : null,
    saved:sum(pairs.map(p => p.saved_ms)),
    speedup:median(pairs.map(p => p.speedup)), ratio:on > 0 && off > 0 ? off/on : null,
    throughput:median(pairs.map(p => p.on_tps)),
    throughputRatio:median(pairs.map(p => p.throughput_speedup)),
    ttftChange:median(pairs.map(p => p.ttft_change_ms)),
    identical:identical.filter(p => p.same_text).length, checked:identical.length,
    count:pairs.length
  };
}

export function drafts(r) {
  const d = r?.drafts;
  if (d?.status !== 'measured' || !Number.isSafeInteger(d.accepted) || !Number.isSafeInteger(d.generated)
      || d.accepted < 0 || d.accepted > d.generated) return null;
  const pct = num => d.generated ? 100*num/d.generated : null;
  return {...d, rejected:d.generated-d.accepted, acceptancePct:pct(d.accepted),
    rejectionPct:pct(d.generated-d.accepted),
    contributionPct:finite(d.contribution) && d.contribution >= 0 && d.contribution <= 1 ? 100*d.contribution : null};
}

// Use per-step histograms only when every logged step accounts for the
// reported totals. A token counter by itself cannot reveal draft positions.
export function traces(records) {
  const generatedEnds=[], acceptedEnds=[], rejectedEnds=[];
  let requests=0, count=0, longest=0;
  for (const record of records) {
    const d=drafts(record), steps=list(d?.steps);
    if (!steps.length || steps.length!==d.verification_steps) continue;
    let a=0,g=0;
    const valid=steps.every(step=>{
      if (!Number.isSafeInteger(step?.accepted) || step.accepted<0 ||
        !Number.isSafeInteger(step.generated) || step.generated<step.accepted || step.generated>4096) return false;
      a+=step.accepted;
      g+=step.generated;
      return true;
    });
    if (!valid || a!==d.accepted || g!==d.generated) continue;
    requests++;
    count+=steps.length;
    for (const {accepted,generated} of steps) {
      const rejected=generated-accepted;
      generatedEnds[generated]=(generatedEnds[generated]??0)+1;
      acceptedEnds[accepted]=(acceptedEnds[accepted]??0)+1;
      rejectedEnds[rejected]=(rejectedEnds[rejected]??0)+1;
      longest=Math.max(longest,generated);
    }
  }
  // A proposal of length L covers positions 1 through L. Count endpoints
  // once, then sweep backwards to recover the two suffix sums in O(S + L).
  const positions=new Array(longest);
  let proposed=0,accepted=0;
  for (let k=longest;k>=1;k--) {
    proposed+=generatedEnds[k]??0;
    accepted+=acceptedEnds[k]??0;
    positions[k-1]={position:k,proposed,accepted,pct:100*accepted/proposed};
  }
  const histogram=ends=>ends.flatMap((n,k)=>n?[[k,n]]:[]);
  return {requests,steps:count,lengths:histogram(generatedEnds),rejected:histogram(rejectedEnds),positions};
}

// Mirrors src/lab/analysis.rs::header. Distinguish absent fields from explicit
// nulls, and canonicalize nested parameters so JSON member order is immaterial.
const stratumFields=['model','digest','quantization','architecture','parameters','size_bytes',
  'workload','prompt_hash','template','edit_pct','ctx','parallel','max_tokens','seed','temperature',
  'phase','source_mode','experiment_id','params'];
function stratumKey(row) {
  const header={};
  for (const key of stratumFields) if (Object.hasOwn(row,key)) header[key]=row[key];
  if (header.params && typeof header.params==='object' && !Array.isArray(header.params)) {
    header.params={...header.params};
    delete header.params.speculative;
  }
  return JSON.stringify(header,(_,value)=>value && typeof value==='object' && !Array.isArray(value)
    ? Object.fromEntries(Object.keys(value).sort().map(key=>[key,value[key]])) : value);
}
export function pairedLookup(comparisons) {
  const byStratum=new Map();
  for (const row of comparisons) {
    const key=stratumKey(row);
    // Fail closed on duplicate summaries instead of picking one arbitrarily.
    byStratum.set(key,byStratum.has(key)?null:row);
  }
  return group=>group.arm==='on' && !['stress','tune'].includes(group.source_mode) ?
    byStratum.get(stratumKey(group)) ?? null : null;
}

export function liveRows({snap,flights}) {
  // Preserve display provenance rather than de-duplicating by proximity. One
  // runner task need not correspond to a visible HTTP request.
  const tasks = list(snap?.runners).flatMap(runner =>
    list(runner.recentTasks).map(task => ({...task,src:'task',pid:runner.pid,
      port:runner.port,taskId:task.id,decoded:task.tgTokens,prefillMs:task.ppMs,decodeMs:task.tgMs,
      tgRate:finite(task.tgTokens) && task.tgMs > 0 ? task.tgTokens*1000/task.tgMs : null})));
  return {tasks,requests:[...list(flights).map(r => ({...r,src:'test'})),
    ...list(snap?.sorties).map(r => ({...r,src:'runner'}))].sort((a,b) => b.start-a.start)};
}

export function asRecord(r) {
  const ms = s => finite(s) ? s*1000 : null;
  return {
    ...r,id:r.requestId ?? (r.src !== 'task' ? r.id : null),started_ms:r.start,ctx:r.ctx ?? r.nCtx,
    task_id:r.taskId,runner_port:r.port,slot_id:r.slotId,implementation:r.speculative ?? r.drafts?.implementation,
    prompt_tokens:r.promptTokens,cached_tokens:r.cached,ttft_ms:ms(r.ttft),load_ms:ms(r.load),
    wall_ms:r.wallMs,server_ms:ms(r.total) ?? r.totalMs,decode_tps:r.tgRate,prefill_tps:r.ppRate,
    prefill_ms:r.prefillMs,decode_ms:r.decodeMs,energy_j:r.energyJ,
    status:r.cancelled ? 'cancelled' : r.truncated ? 'truncated' : r.doneReason ?? (r.final || r.finishedObservedAt ? 'ok' : null)
  };
}

// A board-level sample needs evidence that this was the active board.
// The sensor offset is floored to milliseconds by the native recorder.
// A sample in the first-text millisecond is not certainly pre-TTFT.
export function clockSummary(r) {
  if (r.board_scope!=='active_nvidia_0' || !(r.wall_ms>0 && finite(r.wall_ms))) return null;
  let low=Infinity,high=-Infinity,first=null;
  const samples=[];
  for (const row of list(r.samples)) {
    if (!finite(row?.ms) || row.ms<0 || row.ms>r.wall_ms ||
        !finite(row.clock_mhz) || row.clock_mhz<0) continue;
    samples.push(row);
    low=Math.min(low,row.clock_mhz);
    high=Math.max(high,row.clock_mhz);
    if (finite(r.ttft_ms) && r.ttft_ms<=r.wall_ms && row.ms+1<=r.ttft_ms &&
        (!first || row.ms<first.ms)) first=row;
  }
  return samples.length?{low,high,first,samples}:null;
}

export function requestTimes(r) {
  // A duration does not determine a start time. Only client-observed
  // timestamps belong on the waterfall. Server counters stay separate.
  const wall = r.wall_ms, first = r.ttft_ms;
  if (!finite(wall) || wall < 0) return [];
  const spans = [{name:'wall_ms',start:0,end:wall}];
  if (finite(first) && first >= 0 && first <= wall) {
    spans.push({name:'ttft_ms',start:0,end:first},{name:'stream',start:first,end:wall});
  }
  return spans;
}
