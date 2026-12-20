// Views for non-paired experiments use the Rust group statistics. Filters
// select complete groups; no browser-side averaging of P50s or unlike sensors.
import {NA,html,tr,local,num,fmt,integer,rate,ratio,time,signed,tps,bool,memory,unit,msValue,
  label,flag,rawBlock,button,panel,empty,note,kv,stats,table,listPages} from './ui.mjs';
import {finite,list,unique,sum,median,pairedLookup,savedRun,clockSummary} from './data.mjs';
import {palette,green,blue,coral,gold} from './charts.mjs';
import {distribution} from './analytics.mjs';

export const contexts=[512,1024,2048,4096,8192,16384,32768];
const count = (a,b)=>integer(a)+' / '+integer(b);
const groupTitle = g=>[g.model,label(g.workload),g.ctx+' ctx',label(g.arm),
  finite(g.seed) && label('seed')+' '+g.seed,finite(g.temperature) && label('temperature')+' '+num(g.temperature,3),
  g.source_mode && label(g.source_mode),g.phase && label(g.phase)].filter(Boolean).join(' · ');
const groupLink = (g,title)=>button('group-stats',title,g.first_id,'','link');
const fraction = (n,d)=>finite(n) && finite(d) && d>0 ? n/d : null;
const billion = g=>fraction(g.parameters,1e9);
const onOff = g=>g.arm==='on'?tr('On','开启'):tr('Off','关闭');
const medianField = key=>g=>g[key]?.median;
function groupDescriptor(g) {
  return {title:groupTitle(g),detail:[g.quantization,integer(g.total)+' '+tr('runs','次'),
    tps(g.decode_tps?.median),time(g.wall_ms?.median),memory(g.peak_memory_mib),
    g.pareto===true?tr('Pareto frontier','Pareto 前沿'):''].filter(Boolean).join(' · '),
    id:g.first_id,act:'group-stats',link:g.first_id};
}

export function groupDetails(g) {
  return html`<div class="item-title">${groupTitle(g)}</div>
    ${kv([[label('quantization'),g.quantization],[label('architecture'),g.architecture],
      [label('digest'),g.digest],[label('max_tokens'),integer(g.max_tokens)],
      [tr('Template','提示模板'),g.template],[tr('Backend','推理后端'),g.params?.backend],
      [tr('Prompt hash','提示词摘要'),g.prompt_hash],[tr('Source study','源实验'),g.experiment_id],
      [tr('Succeeded / all','成功 / 总数'),count(g.succeeded,g.total)],[tr('Verified','通过后端验证'),integer(g.verified_n)],
      [tr('Output consistency','输出一致性'),rate(g.consistent_pct)],[tr('Checks passed','校验通过'),g.quality_checked?count(g.quality_passed,g.quality_checked):NA]])}
    ${distribution([
      [label('wall_ms'),g.wall_ms,time],[label('ttft_ms'),g.ttft_ms,time],[tr('Preload','预加载'),g.load_ms,time],
      [label('decode_tps'),g.decode_tps,tps],[tr('Prefill','提示处理'),g.prefill_tps,tps],
      [tr('Batch throughput','整批吞吐量'),g.batch_tps,tps],[tr('Batch latency','整批耗时'),g.batch_wall_ms,time],
      [tr('Validated tasks/s','通过校验的任务/秒'),g.completed_per_s,num],
      [tr('Cache setup outside request','请求前缓存准备'),g.cache_prepare_ms,time],
      [tr('Characters/s','字符/秒'),g.chars_per_s,num],[tr('Bytes/s','字节/秒'),g.bytes_per_s,num],
      [label('acceptance_pct'),g.acceptance_pct,rate],[tr('Energy','能耗'),g.energy_j,n=>fmt(n,' J',2)]])}
    ${rawBlock(g)}${button('record',tr('Inspect first request','查看首条请求'),g.first_id,'next')}`;
}
function dots(groups,title,xLabel,yLabel,x,y,flags={}) {
  const models=unique(groups.map(g=>g.model));
  const arms=unique(groups.map(g=>g.arm));
  const legend=models.map((m,i)=>({label:m,color:palette[i%palette.length],shape:0}));
  if (flags.frontier) legend.push({label:tr('Frontier','前沿'),color:green,shape:1},{label:tr('Dominated','被支配'),color:coral,shape:2});
  else if (arms.length>1) legend.push({label:label('off'),color:'#d1e2e4'},{label:label('on'),color:'#d1e2e4',shape:1});
  return {title,xLabel,yLabel,legend:flags.frontier?legend.slice(models.length):legend,
    subtitle:flags.subtitle ?? tr('One point per task and configuration','每个点对应一个任务和配置'),
    points:groups.map(g=>({...groupDescriptor(g),x:x(g),y:y(g),
      shape:flags.frontier?g.pareto?1:2:g.arm==='on'&&arms.length>1?1:0,
      color:flags.frontier?g.pareto?green:coral:palette[models.indexOf(g.model)%palette.length]}))};
}
const armLegend=()=>[{label:label('off'),color:blue},{label:label('on'),color:green}];
function barGroups(groups,title,xLabel,get) {
  return {type:'bar',title,xLabel,legend:armLegend(),
    subtitle:tr('Per-group medians · open a row for distributions','组内中位数 · 选择一行查看分布'),
    points:groups.map(g=>({...groupDescriptor(g),values:[get(g)],colors:[g.arm==='on'?green:blue],
      label:g.model+' · '+g.quantization+' · '+label(g.workload)}))};
}
const byCapacity=(a,b)=>(a.ctx??Infinity)-(b.ctx??Infinity);
const bySize=(a,b)=>(a.parameters??Infinity)-(b.parameters??Infinity)
  || (a.size_bytes??Infinity)-(b.size_bytes??Infinity);
const byTask=(a,b)=>String(a.workload).localeCompare(String(b.workload),'en',{numeric:true})
  || String(a.arm).localeCompare(String(b.arm));
export function models({study:s,chart,paginate=listPages().paginate}) {
  const title=tr('Model comparison','模型对比'),params=tr('Parameters (B)','参数量（十亿）');
  const perf=tr('Decode (tok/s)','解码（tok/s）'),mem=tr('Runner peak (MiB)','进程峰值（MiB）');
  const groups=[...s.groups].sort((a,b)=>bySize(a,b)||byCapacity(a,b)||byTask(a,b));
  const frontier=groups.filter(g=>typeof g.pareto==='boolean');
  const singleSensor=unique(groups.map(g=>g.energy_source)).length===1;
  const modelNames=unique(groups.map(g=>g.model));
  const lookup=pairedLookup(s.comparisons);
  return html`
    ${panel(title,paginate(groups,rows=>table([label('model'),label('workload'),tr('Arm','组别'),label('quantization'),tr('Params (B)','参数量 (B)'),
      tr('Size (GiB)','文件 (GiB)'),label('ctx'),tr('Preload','预加载'),label('ttft_ms'),tr('Prefill','提示处理'),label('decode_tps'),
      tr('Characters/s','字符/秒'),tr('Bytes/s','字节/秒'),label('wall_ms'),tr('Output','输出'),label('peak_memory_mib'),
      tr('Allocated KV','已分配 KV'),tr('GPU layers','GPU 层数'),tr('Pooled acceptance','加权采纳率'),tr('Paired speedup','配对加速比'),
      tr('Energy (J)','能耗 (J)'),'tok/J',label('consistent_pct'),tr('Checks','校验通过'),tr('Validated tasks/s','通过校验的任务/秒'),
      tr('Verified / successful','配置已核验 / 成功请求'),tr('Capped','达到输出上限'),tr('Frontier','前沿')],
      rows.map(g=>{
        const paired=lookup(g);
        return [groupLink(g,g.model),label(g.workload),onOff(g),g.quantization,num(billion(g),3),num(fraction(g.size_bytes,2**30),2),
          integer(g.ctx),time(g.load_ms?.median),time(g.ttft_ms?.median),tps(g.prefill_tps?.median),tps(g.decode_tps?.median),
          num(g.chars_per_s?.median),num(g.bytes_per_s?.median),time(g.wall_ms?.median),integer(g.decoded?.median),
          memory(g.peak_memory_mib),memory(g.kv_mib?.median),count(g.offloaded_layers?.median,g.total_layers?.median),
          rate(g.weighted_acceptance_pct),ratio(paired?.speedup?.median),num(g.energy_j?.median,2),num(g.tokens_per_joule?.median,3),
          rate(g.consistent_pct),g.quality_checked?count(g.quality_passed,g.quality_checked):NA,num(g.completed_per_s?.median,3),
          g.succeeded?count(g.verified_n,g.succeeded):NA,integer(g.capped),bool(g.pareto)];
      }),title),title),tr('Group medians except peaks, pooled acceptance and counts. Speedup requires an exact match to an A/B group. Select a model for its seed, template and settings.',
        '峰值、加权采纳率及计数之外均为组内中位数。仅在配置与 A/B 组完全匹配时展示配对加速比。点击模型查看种子、提示模板及配置。'))}
    ${note(tr('Tokenizers differ. Compare wall time and character or byte rates. Validated tasks/s counts tasks divided by batch time only for complete batches passing every task check. Consistency measures identical output pairs within a group.',
      '不同分词器的 token 不等价，请同时比较耗时和字符或字节速率。仅在整批完整且所有任务校验通过时，按任务数除以批次耗时计算有效任务速率。一致率衡量组内逐字相同的输出配对比例。'))}
    <div class="twins">
      ${chart(dots(groups,tr('Model scale vs. decode','模型规模与解码速度'),params,perf,billion,medianField('decode_tps')))}
      ${chart(dots(groups,tr('Model scale vs. memory','模型规模与内存'),params,mem,billion,g=>g.peak_memory_mib))}
      ${chart(barGroups(groups,tr('Time to first token','首 token 延迟'),'TTFT ('+unit()+')',g=>msValue(g.ttft_ms?.median)))}
      ${chart(barGroups(groups,tr('Decode by quantization','按量化对比解码速率'),perf,medianField('decode_tps')))}
      ${chart(dots(groups,tr('Memory vs. throughput','内存占用与吞吐量'),mem,perf,g=>g.peak_memory_mib,medianField('decode_tps')))}
      ${chart(dots(singleSensor?groups:[],tr('Energy vs. throughput','能耗与吞吐量'),tr('Energy (J)','能耗（J）'),perf,medianField('energy_j'),medianField('decode_tps'),
        {subtitle:tr('Requires matching energy sensors.','需要相同的能耗通道。')}))}
      ${chart({title:tr('Model scale vs. speedup','模型规模与加速比'),xLabel:params,yLabel:tr('Wall speedup ×','耗时加速比 ×'),one:true,
        legend:modelNames.map((m,i)=>({color:palette[i%palette.length],label:m,shape:i})),
        points:s.pairs.map(p=>({x:billion(p),y:p.speedup,title:p.model+' · '+label(p.workload),detail:ratio(p.speedup),
          id:p.pair,act:'pair',link:p.pair,shape:modelNames.indexOf(p.model),color:palette[modelNames.indexOf(p.model)%palette.length]}))})}
      ${chart(dots(frontier,tr('Pareto frontier','Pareto 前沿'),mem,tr('Characters/s','字符/秒'),g=>g.peak_memory_mib,medianField('chars_per_s'),{
        frontier:true,subtitle:tr('Minimize peak memory and median latency, maximize median characters/s. Quality is assessed separately.',
          '在可比组内最小化内存峰值和延迟中位数，最大化每秒字符数中位数。质量单独校验。')}))}
    </div>
    ${panel(tr('Model identity','模型身份'),s.models.map(m=>rawBlock(m,m.name+' · '+(m.quantization ?? NA))))}
  `;
}

export function kvEstimate(model,ctx,parallel=1) {
  const b=model?.kv_f16_bytes_per_token;
  // No fallback based on total parameter count or the size on disk.
  if (!finite(b) || !(b>0) || !(ctx>0) || !(parallel>0) || ctx>model.context_length) return null;
  return b*ctx*parallel/1048576;
}
export function context({study:s,chart,paginate=listPages().paginate}) {
  const ordered=[...s.groups].sort((a,b)=>byCapacity(a,b)||bySize(a,b)||byTask(a,b));
  const groups=ordered.filter(g=>g.succeeded>0 && g.verified_n===g.succeeded && !g.ctx_mismatch_n);
  const ctx=tr('Verified slot capacity (tokens)','已核验槽位容量（token）');
  const title=tr('Context capacity and allocation','上下文容量与分配');
  const perf=tr('Decode (tok/s)','解码（tok/s）');
  const models=s.models.filter(m=>s.groups.some(g=>g.model===m.name));
  return html`
    ${groups.length<s.groups.length && note(tr(
      'Unverified settings remain in the table. Charts exclude these groups. Check requested and observed slot sizes.',
      '未核验的配置保留在表格中，图中已排除这些组。请核对请求上限和实测槽位容量。'),'warning')}
    ${panel(title,paginate(ordered,rows=>table([label('model'),label('workload'),tr('Arm','组别'),tr('Requested','请求上限'),
      tr('Observed slot','实测槽位容量'),tr('Verified / OK','已核验 / 成功'),
      tr('Prompt','实际输入'),tr('Cached','缓存命中'),tr('Occupied tokens','占用 token'),tr('Slot free (est.)','槽位余量估算'),tr('Budget left (est.)','请求余量估算'),
      tr('Output cap','输出上限'),tr('Allocated KV','已分配 KV'),tr('Weights','权重'),tr('Compute','计算缓冲'),label('peak_memory_mib')],
      rows.map(g=>[groupLink(g,g.model),label(g.workload),onOff(g),integer(g.ctx),
        g.ctx_mismatch_n ? html`<span class="flag warning">${integer(g.slot_context?.median)}${finite(g.slot_context?.median) && g.slot_context.median!==g.ctx?
          ' ≠ '+integer(g.ctx):''} · ${g.ctx_mismatch_n} ${tr('mismatched','条不符')}</span>` : integer(g.slot_context?.median),
        g.succeeded>0?count(g.verified_n,g.succeeded):NA,integer(g.prompt_tokens?.median),
        integer(g.cached_tokens?.median),integer(g.context_used?.median),integer(g.slot_headroom?.median),integer(g.remaining_tokens?.median),integer(g.max_tokens),memory(g.kv_mib?.median),
        memory(g.weights_mib?.median),memory(g.compute_mib?.median),memory(g.peak_memory_mib)]),title),title),
      tr('Medians except runner peak and counts. Budget left subtracts prompt and output from the requested limit when no shift was observed. Slot free uses observed capacity minus occupied tokens. Allocated KV bytes do not measure live bytes in use.',
        '除进程峰值与计数外为组内中位数。未发现上下文位移时，请求余量按请求上限减去输入和输出估算。槽位余量按实测容量减去占用量估算。KV 分配量无法表示正在使用的字节数。'))}
    <div class="twins">
    ${chart(dots(groups,tr('Context vs. peak memory','上下文与内存峰值'),ctx,tr('Runner (MiB)','进程内存（MiB）'),g=>g.ctx,g=>g.peak_memory_mib))}
    ${chart(dots(groups,tr('Context vs. TTFT','上下文与首 token 延迟'),ctx,'TTFT ('+unit()+')',g=>g.ctx,g=>msValue(g.ttft_ms?.median)))}
    ${chart(dots(groups,tr('Context vs. decode','上下文与解码速度'),ctx,perf,g=>g.ctx,medianField('decode_tps')))}
    ${chart(dots(groups,tr('Context vs. prefill','上下文与提示处理'),ctx,tr('Prefill (tok/s)','提示处理（tok/s）'),g=>g.ctx,medianField('prefill_tps')))}
    ${chart(dots(groups,tr('Actual input vs. TTFT','实际输入与首 token 延迟'),tr('Input (tokens)','实际输入（token）'),'TTFT ('+unit()+')',
      medianField('prompt_tokens'),g=>msValue(g.ttft_ms?.median)))}
    ${chart(dots(groups,tr('Slot occupancy vs. decode','槽位占用与解码速度'),tr('Occupied tokens','已占用 token'),perf,
      medianField('context_used'),medianField('decode_tps')))}
    ${chart(dots(groups,tr('Allocated KV vs. decode','KV 分配与解码速度'),tr('Allocated KV (MiB)','已分配 KV（MiB）'),perf,medianField('kv_mib'),medianField('decode_tps')))}
    ${chart(dots(groups.filter(g=>g.arm==='on'),tr('Context vs. draft acceptance','上下文与草稿采纳率'),ctx,tr('Acceptance (%)','采纳率（%）'),g=>g.ctx,g=>g.weighted_acceptance_pct))}
    </div>
    ${panel(tr('Theoretical KV capacity · f16','理论 KV 容量 · f16'),table([label('model'),tr('Bytes/token','字节/token'),...contexts.map(integer)],
      models.map(m=>[m.name,integer(m.kv_f16_bytes_per_token),...contexts.map(k=>memory(kvEstimate(m,k)))]),
      tr('Single-sequence f16 KV capacity','单序列 f16 KV 容量')),
      tr('For supported dense architectures only. Layers × KV heads × (key width + value width) × 2 bytes × configured tokens for one sequence. Excludes alignment, reuse, weights and compute buffers.',
        '仅适用于结构信息完整的受支持稠密模型。单序列按层数 × KV 头数 ×（键维度 + 值维度）× 2 字节 × 配置 token 数估算。不含对齐、复用、权重与计算缓冲。'))}
  `;
}

// Limit display density without inventing interpolated readings or changing
// the underlying statistics. Every retained point links to its source request.
function decimate(points,n=800) {
  if (points.length<=n) return points;
  return Array.from({length:n},(_,i)=>points[Math.round(i*(points.length-1)/(n-1))]);
}
function timedSeries(records,title,yLabel,channels,{samples=false}={}) {
  const timed=records.filter(r=>finite(r.started_ms)).sort((a,b)=>a.started_ms-b.started_ms);
  const first=timed[0]?.started_ms;
  let skipped=false;
  const points=channels.flatMap(([key,name,color,convert],index)=>{
    const all=[];
    for (const r of timed) {
      const rows=samples ? list(r.samples) : [r];
      for (const row of rows) {
        const v=row[key],offset=samples?row.ms:0;
        if (!finite(v) || !finite(offset)) continue;
        all.push({r,offset,v});
      }
    }
    const subset=decimate(all);
    if (all.length>subset.length) skipped=true;
    return subset.map(({r,offset,v})=>{
      const x=(r.started_ms-first+offset)/1000,y=convert?convert(v):v;
      return {x,y,color,series:key,shape:index,link:r.id,id:r.id,act:'record',
        title:r.model+' · '+label(r.workload),detail:name+' · '+num(y,3)+' · '+num(x,3)+' s'};
    });
  });
  return {title,yLabel,xLabel:tr('Elapsed (s)','经过时间（秒）'),points,
    subtitle:skipped?tr('Display sampled to 800 points per channel.','图表每个通道最多显示 800 个采样点。'):'',
    legend:channels.filter(([key])=>points.some(p=>p.series===key)).map(([,name,color],i)=>({label:name,color,shape:i}))};
}
function clockView(records,chart) {
  const timed=[],points=[];
  for(const r of records){
    const c=clockSummary(r);
    if(!c) continue;
    timed.push({id:r.id,started_ms:r.started_ms,workload:r.workload,model:r.model,samples:c.samples});
    if(c.first) points.push({x:c.first.clock_mhz,y:msValue(r.ttft_ms),color:blue,
      title:r.model+' · '+label(r.workload),link:r.id,id:r.id,act:'record',
      detail:integer(c.first.clock_mhz)+' MHz · '+tr('sample at ','采样于 ')+time(c.first.ms)+' · TTFT '+time(r.ttft_ms)});
  }
  if(!timed.length) return note(tr('GPU clock · N/A. An active board and in-request clock samples must both be verified.',
    'GPU 频率 · N/A。需要确认实际运行的显卡并有请求时间窗内的频率采样。'));
  return html`<div class="twins">
    ${chart(timedSeries(timed,tr('GPU SM clock over time','GPU SM 频率随时间变化'),'MHz',[['clock_mhz','GPU 0 · MHz',green]],{samples:true}))}
    ${chart({title:tr('Early GPU clock vs. first text','早期 GPU 频率与首段延迟'),points,xLabel:'GPU 0 · MHz',yLabel:'TTFT ('+unit()+')',
      subtitle:tr('First recorded clock before first text','首段文字前的首次频率读数')+' · '+count(points.length,records.length),
      reason:tr('No clock sample could be placed before the first text.','没有可确认早于首段文字的频率采样。')})}
    </div>
    ${note(tr('The SM clock is a board-wide reading from nvidia-smi. Early samples are less likely for fast responses. Other jobs, idle time and power policy can affect these readings. A low clock alone cannot establish thermal throttling.',
      'SM 频率来自 nvidia-smi，反映整张显卡。快速返回的请求更容易缺少早期采样。其他任务、空闲时间与功耗策略都会影响频率。仅凭低频不能确认热降频。'))}`;
}

export function energy({study:s,chart,paginate=listPages().paginate}) {
  const records=s.records.filter(r=>r.status==='ok');
  const measured=records.filter(r=>r.parallel===1 && r.energy_source && r.energy_j>0);
  const sensors=unique(measured.map(r=>r.energy_source));
  const same=sensors.length===1;
  const complete=same && records.length>0 && measured.length===records.length;
  const joules=complete ? sum(records.map(r=>r.energy_j)): null;
  const tokens=complete && records.every(r=>finite(r.decoded)) ? sum(records.map(r=>r.decoded)) : null;
  const energyTitle=tr('Energy per successful request','每个成功请求的能耗');
  const groups=s.groups;
  const sensorHelp=tr('GPU power is device-wide via nvidia-smi. CPU power, when available, uses Linux powercap package readings. Joules integrate sampled power over request wall time. Idle power is included and other processes can contribute. No whole-system estimate is made.',
    'GPU 功耗来自 nvidia-smi，涵盖整块显卡。CPU 功耗可用时读取 Linux powercap 封装通道。焦耳数按请求期间的采样功率积分估计，包含空闲功耗及其他进程影响。没有估算整机耗电。');
  return html`
    ${stats([[tr('Covered requests','能耗可用请求'),count(measured.length,records.length)],
      [tr('Integrated energy','积分能耗'),fmt(joules,' J',2)],
      [tr('Energy / token','每 token 能耗'),fmt(fraction(joules,tokens),' J',4)],
      [tr('Efficiency','能效'),fmt(fraction(tokens,joules),' tok/J',3)],
      [tr('Per 1k tokens','每千 token'),fmt(fraction(joules,tokens)==null?null:1000*joules/tokens,' J')]])}
    ${panel(tr('Measurement coverage','测量覆盖情况'),
      kv([[tr('Energy source','能耗来源'),sensors.join(' · ')||NA],
        [tr('Median GPU reading','GPU 读数中位数'),fmt(median(records.map(r=>r.gpu_w)),' W')],
        [tr('Median CPU reading','CPU 读数中位数'),fmt(median(records.map(r=>r.cpu_w)),' W')],
        [tr('Integrated mean power · median','积分平均功率的中位数'),same?fmt(median(measured.map(r=>r.power_w)),' W'):NA]]),
      sensorHelp)}
    ${!complete && note(tr('Totals require one consistent sensor set for every successful serial request. Very short requests, gaps in sampling and overlapping requests can leave energy unavailable.',
      '汇总要求每个成功请求均串行且具有一致的功耗通道。请求过短、采样缺口或重叠执行都可能导致能耗不可用。'),'warning')}
    ${panel(energyTitle,paginate(groups,rows=>table([label('model'),label('workload'),tr('Arm','组别'),label('source'),tr('Coverage','覆盖'),
      'W','J','J/token','J/1k','tok/J',tr('Wall tok/s/W','端到端 tok/s/W')],
      rows.map(g=>[groupLink(g,g.model),label(g.workload),onOff(g),g.energy_source,count(g.energy_j?.n,g.succeeded),
        num(g.power_w?.median),num(g.energy_j?.median,2),num(g.joules_per_token?.median,4),
        num(g.joules_per_1k?.median),num(g.tokens_per_joule?.median,3),num(g.tokens_per_joule?.median,3)]),energyTitle),energyTitle),
      tr('Per-group medians. Wall tokens/s divided by average watts equals tokens/J over the same interval.',
        '组内中位数。同一时间窗口内，端到端每秒 token 数除以平均瓦数等于每焦耳 token 数。'))}
    ${chart(timedSeries(records,tr('Power over time','功率随时间变化'),tr('Power (W)','功率（W）'),[['gpu_w','GPU',green],['cpu_w','CPU',blue]],{samples:true}))}
    ${clockView(records,chart)}
    ${sensors.length>1 && note(tr('Sensor sets differ. Filter to one set before comparing energy charts.','功耗通道不一致。请选择传感器通道一致的测量再对比能耗图。'),'warning')}
    ${same && measured.length>0 && html`<div class="twins">
      ${chart(dots(groups,tr('Power vs. decode','功率与解码速度'),tr('Average power (W)','平均功率（W）'),tr('Decode (tok/s)','解码（tok/s）'),medianField('power_w'),medianField('decode_tps')))}
      ${chart(dots(groups,tr('Model scale vs. energy','模型规模与能耗'),tr('Parameters (B)','参数量（十亿）'),tr('Energy (J)','能耗（J）'),billion,medianField('energy_j')))}
      ${chart(dots(groups,tr('Context vs. energy','上下文与能耗'),tr('Configured context','配置的上下文'),tr('Energy (J)','能耗（J）'),g=>g.ctx,medianField('energy_j')))}
      ${chart({title:tr('Speedup vs. energy savings','加速比与节能率'),subtitle:tr('Same sensor set in both arms','两组使用相同的传感器通道'),
        xLabel:tr('Wall speedup ×','耗时加速比 ×'),yLabel:tr('Energy saved (%)','节能率（%）'),
        points:s.pairs.map(p=>({x:p.speedup,y:p.energy_saving_pct,title:p.model+' · '+label(p.workload),detail:ratio(p.speedup)+' · '+rate(p.energy_saving_pct),
          id:p.pair,act:'pair',link:p.pair,color:p.energy_saving_pct>=0?green:coral}))})}
    </div>`}
  `;
}

export function stress({study:s,chart,canRun,headers,paginate=listPages().paginate}) {
  const st=s.summary.stress,records=s.records,ok=records.filter(r=>r.status==='ok' && finite(r.wall_ms) && r.wall_ms>0);
  const existing=st ? null : savedRun(headers,'stress',s.raw.id);
  const incomplete=records.filter(r=>r.status!=='ok' || !finite(r.wall_ms) || r.wall_ms<=0);
  const values=key=>ok.map(r=>r[key]).filter(finite);
  const temp=values('gpu_temp_c'),pressure=ok.filter(r=>typeof r.thermal_pressure==='boolean');
  const summary=tr('Latency percentiles','延迟百分位数');
  return html`
    ${stats([[tr('Succeeded / failed','成功 / 失败'),count(s.summary.succeeded,s.summary.failed)],
      [tr('Cancelled','已取消'),integer(s.summary.cancelled)],
      [tr('Success rate','成功率'),rate(s.summary.success_pct)],
      [label('error_pct'),rate(s.summary.error_pct)],
      [tr('Decode decay','解码衰减'),rate(st?.decay_pct)],
      [tr('Peak GPU temperature','GPU 温度峰值'),temp.length?fmt(Math.max(...temp),' °C'):NA]])}
    ${st ? panel(summary,table([tr('Metric','指标'),'n','P50','P90','P95','P99'],
      ['wall_ms','ttft_ms'].map(k=>[label(k),integer(st[k]?.n),...['median','p90','p95','p99'].map(m=>time(st[k]?.[m]))]),summary),
      tr('Latency percentiles use successful requests. Success and error rates divide by successful plus failed requests. Cancellations are counted separately.',
        '延迟百分位数仅统计成功请求。成功率和错误率以成功与失败请求总数为分母，取消请求单独计数。')) :
      panel(tr('Sustained runs','持续测试'),empty(tr('This experiment is not a sustained test.','当前实验未使用持续测试模式。'),
        tr('The charts below show the available request readings only.','下方曲线仅呈现各次请求可用的读数。'),
        html`${existing && button('choose',tr('Open saved sustained test','打开已有持续测试'),existing.id,'history')}
        ${canRun && button('template',tr('New sustained test','新建持续测试'),'stress','new')}`))}
    ${st && panel(tr('First and last windows','起始与结束窗口'),
      kv([[tr('Window size','每个窗口请求量'),integer(st.window_n)],
        [tr('Segments','测量分段'),integer(st.segments)],[tr('Load sessions','模型载入次数'),integer(st.load_sessions)],
        [tr('Initial decode','起始解码速度'),tps(st.first_tps)],[tr('Final decode','结束解码速度'),tps(st.last_tps)],
        [tr('Memory growth','内存增长'),signed(st.memory_growth_mib,memory)],[tr('Swap growth','交换增长'),signed(st.swap_growth_mib,memory)],
        [tr('Thermal pressure detected','检测到热压力'),pressure.length ? bool(pressure.some(r=>r.thermal_pressure)):NA],
        [tr('Possible memory leak','可能出现内存泄漏'),bool(st.possible_leak)]]),
      tr('Decay compares early and late throughput. Growth alone cannot diagnose a leak or thermal throttling.',
        '衰减按初始和末期吞吐量计算。仅凭增长趋势无法确认内存泄漏或热降频。'))}
    ${st?.continuous===false && note(tr('The workload paused or reloaded. Cross-session decay, growth and leak indicators are unavailable.',
      '本测试曾暂停或重新加载。跨会话衰减、增长和泄漏指标均不可用。'),'warning')}
    <div class="twins">
      ${chart(timedSeries(ok,tr('Decode over time','解码速率变化'),'tok/s',[['decode_tps',label('decode_tps'),green]]))}
      ${chart(timedSeries(ok,tr('Time to first token','首 token 延迟'),unit(),[['ttft_ms',label('ttft_ms'),blue,msValue]]))}
      ${chart(timedSeries(ok,tr('Memory peaks','内存峰值'),'MiB',[['peak_memory_mib',tr('Runner','推理进程'),green],['peak_gpu_mib',tr('GPU device','整块显卡'),blue]]))}
      ${chart(timedSeries(ok,tr('Swap usage','交换空间占用'),'MiB',[['swap_mib',tr('Swap','交换空间'),gold]]))}
      ${chart(timedSeries(ok,tr('Thermal readings','温度读数'),'°C',[['gpu_temp_c','GPU',coral]]))}
      ${chart(timedSeries(unique(ok.map(r=>r.energy_source)).length===1?ok:[],tr('Energy per request','每请求能耗'),'J',[['energy_j',tr('Measured channels','已测通道'),blue]]))}
    </div>
    ${incomplete.length>0 && panel(tr('Failed and cancelled requests','失败和已取消的请求'),
      paginate(incomplete,rows=>table([tr('ID','请求 ID'),label('status'),tr('Reason','原因')],
        rows.map(r=>[button('record',r.id,r.id,'','link'),flag(r.status==='ok'?'error':r.status),
          r.status==='ok'?label('invalid_timing'):r.error]),tr('Request outcomes','请求结果')),tr('Request outcomes','请求结果')))}
  `;
}

export function diagnostics({study:s}) {
  const rows=list(s.summary.diagnostics);
  const order=['observed','inferred','clear','unavailable'];
  if (!rows.length) return empty(NA,tr('No diagnostic indicators are available.','当前记录没有诊断数据。'));
  return html`
    ${stats(order.map(status=>[label(status),integer(rows.filter(r=>r.status===status).length)]))}
    ${note(tr('Diagnostics use the complete selected experiment. A utilization reading cannot, by itself, prove that the device limits throughput.',
      '诊断使用所选实验的完整数据。单凭利用率读数无法确定设备限制了吞吐。'))}
    ${order.map(status=>{
      const items=rows.filter(r=>r.status===status);
      return items.length>0 && panel(label(status),items.map(d=>html`<details class="diagnostic" ${status==='observed' || status==='inferred'?'open':''}>
        <summary><b>${local(d.title)}</b><span>${fmt(d.observed,d.unit?' '+d.unit:'',2)}</span>
          <small>${tr('Confidence','可信度')} · ${label(d.confidence)}</small></summary>
        ${kv([[tr('Rule or measurement limit','判定规则或测量限制'),local(d.rationale)],[tr('Scope','影响范围'),local(d.scope)],
          [tr('Adjustment','建议调整'),local(d.action)],[tr('Validation','验证方法'),local(d.validation)]])}
      </details>`));
    })}
  `;
}
