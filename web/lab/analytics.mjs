import {NA,html,tr,local,num,fmt,integer,rate,ratio,time,signed,tps,bool,passed,unit,msValue,
  label,flag,warnings,rawBlock,button,panel,empty,note,kv,stats,table,select,speedClass,signClass,listPages} from './ui.mjs';
import {finite,list,unique,sum,median,overview,drafts,traces,savedRun,pairedLookup} from './data.mjs';
import {palette,green,blue,coral,gold} from './charts.mjs';
import {batchPlanner} from './planner.mjs';

const modelTask = r => [r.model,label(r.workload),r.ctx+' ctx',r.max_tokens+' max',r.parallel+'×'].join(' · ');
const counts = (n,total) => integer(n)+' / '+integer(total);
const armLegend = () => [{color:blue,label:label('off')},{color:green,label:label('on')}];
const band = (pair,study) => {
  const a=study.byId.get(pair.off_id),b=study.byId.get(pair.on_id);
  return tr('Round ','第 ')+(b?.round ?? a?.round ?? NA)+tr('',' 轮')+' · '+(b?.order ?? a?.order ?? 'A/B');
};
const goPair = (p,title) => button('pair',title,p.pair,'','link');
const goGroup = (g) => button('group',label(g.workload),JSON.stringify([g.model,g.workload,g.ctx,g.max_tokens]),'','link');
function descriptor(p,s) {
  return {title:p.model+' · '+label(p.workload)+' · '+band(p,s),
    detail:[modelTask(p),tr('Accepted / proposed ','采纳 / 提出 ')+counts(p.accepted,p.proposed)+' · '+rate(p.acceptance_pct),
      'A '+time(p.off_ms)+' → B '+time(p.on_ms)+' · '+ratio(p.speedup),
      tr('Decode ','解码 ')+tps(p.off_tps)+' → '+tps(p.on_tps),warnings(p.warning_codes)].filter(Boolean).join('\n'),
    id:p.pair,act:'pair',link:p.pair};
}

export function scatter(s) {
  const colors=unique(s.eligible.map(p=>p.workload)),shapes=unique(s.eligible.map(p=>p.model));
  const legend=colors.map((k,i)=>({color:palette[i%palette.length],label:label(k),shape:shapes.length>1?0:i}));
  if (shapes.length>1) legend.push(...shapes.map((model,i)=>({label:model,color:'#d1e2e4',shape:i})));
  return {
    title:tr('Draft acceptance vs. speedup','草稿采纳率与实际加速比'),
    subtitle:tr('Above 1× is faster. Open any point to browse overlapping pairs.','高于 1× 表示加速。点选后可切换重叠的配对。'),
    yLabel:tr('Wall speedup ×','耗时加速比 ×'),xLabel:tr('Draft acceptance (%)','草稿采纳率（%）'),
    range:[0,100],one:true,height:316,legend,
    reason:tr('A point needs a verified A/B pair and at least one proposal.','绘图需要已验证的 A/B 配对，且至少提出过一个草稿 token。'),
    points:s.eligible.map(p=>({...descriptor(p,s),x:p.acceptance_pct,y:p.speedup,
      color:palette[colors.indexOf(p.workload)%palette.length],shape:shapes.length>1?shapes.indexOf(p.model):colors.indexOf(p.workload)}))
  };
}

function pairHistory(s,metric,title,yLabel) {
  const sorted=s.pairs.map(p=>[p,s.byId.get(p.on_id)?.started_ms]).filter(([,t])=>finite(t)).sort((a,b)=>a[1]-b[1]);
  const models=unique(sorted.map(([p])=>p.model));
  const legend=models.map((model,i)=>({label:model,color:palette[i%palette.length],shape:i}));
  return {title,yLabel,xLabel:tr('Time since first B request (s)','距首个 B 请求的时间（秒）'),
    one:metric==='speedup', yRange:metric==='acceptance_pct'?[0,100]:null, legend,
    points:sorted.filter(([p])=>metric!=='acceptance_pct'||p.proposed>0).map(([p,t])=>{
      const ix=models.indexOf(p.model);
      return {...descriptor(p,s),x:(t-sorted[0][1])/1000,y:p[metric],color:palette[ix%palette.length],shape:ix};
    })};
}

export function distribution(objects) {
  return table([tr('Metric','指标'),'n',tr('Mean','均值'),tr('Median','中位数'),tr('Min','最小值'),tr('Max','最大值'),
    tr('Sample SD','样本标准差'),tr('95% median CI','中位数 95% 区间')],
    objects.map(([k,d,format])=>[k,integer(d?.n),...['mean','median','min','max','sd'].map(m=>format(d?.[m])),
      d?.ci95 ? d.ci95.map(format).join(' – ') : NA]),tr('Distribution statistics','分布统计'));
}

function groupSummary(group) {
  return html`<details class="group-row"><summary><span>${modelTask(group)}</span>
    <b class="${speedClass(group.speedup?.median)}">${ratio(group.speedup?.median)}</b>
    <span>${label(group.conclusion)}</span></summary>
    ${kv([
      [tr('Ratio of median times','两组耗时中位数之比'),ratio(group.ratio_of_medians)],
      [tr('Median of paired ratios','逐对加速比中位数'),ratio(group.speedup?.median)],
      [tr('AB median × (pairs)','先关后开中位数 ×（组）'),ratio(group.order_ab?.median)+' ('+integer(group.order_ab?.n)+')'],
      [tr('BA median × (pairs)','先开后关中位数 ×（组）'),ratio(group.order_ba?.median)+' ('+integer(group.order_ba?.n)+')'],
      [tr('Weighted acceptance','加权采纳率'),rate(group.weighted_acceptance_pct)],
      [tr('Mean acceptance','逐请求平均采纳率'),rate(group.acceptance_pct?.mean)],
      [tr('Identical output','相同输出'),group.same_text_n>0?counts(group.same_text,group.same_text_n):NA],
      [tr('Zero / missing proposals','无候选 / 未知'),counts(group.no_draft,group.missing_draft)]])}
    ${group.excluded_n>0 && note(tr('Excluded pairs in this group · ','本组已排除配对数 · ')+integer(group.excluded_n),'warning')}
    ${group.order_conflict===true && note(tr('The two run orders disagree on which arm was faster. Retest before changing a default.',
         '两种执行顺序的快慢结论相反。更改默认设置前请复测。'),'warning')}
    ${distribution([
      [tr('A wall time','A 总耗时'),group.off_ms,time],[tr('B wall time','B 总耗时'),group.on_ms,time],
      [tr('Wall speedup','端到端加速比'),group.speedup,ratio],
      [tr('Throughput ratio','解码吞吐比'),group.throughput_speedup,ratio],
      [tr('Latency reduction','延迟降幅'),group.latency_reduction_pct,rate],
      [tr('Time saved','节省时间'),group.saved_ms,time],
      [tr('TTFT change','首 token 延迟变化'),group.ttft_change_ms,time],
      [label('acceptance_pct'),group.acceptance_pct,rate]])}
    ${list(group.warning_codes).length>0 && note(warnings(group.warning_codes),'warning')}
  </details>`;
}

export function pairedRows(s,pairs,title=tr('Paired results','配对结果')) {
  return table([label('workload'),label('model'),label('round'),'A → B',tr('Accepted / proposed','采纳 / 提出'),
    label('acceptance_pct'),tr('Wall speedup','耗时加速比'),tr('Decode ratio','解码比'),tr('Saved','节省'),
    tr('Latency drop','延迟降幅'),tr('Δ TTFT','首 token 变化'),tr('Identical','逐字相同'),tr('Notes','说明')],
    pairs.map(p=>[goPair(p,label(p.workload)),p.model,band(p,s),time(p.off_ms)+' → '+time(p.on_ms),
      counts(p.accepted,p.proposed),rate(p.acceptance_pct),html`<b class="${speedClass(p.speedup)}">${ratio(p.speedup)}</b>`,
      ratio(p.throughput_speedup),signed(p.saved_ms),signed(p.latency_reduction_pct,rate),signed(p.ttft_change_ms),bool(p.same_text),warnings(p.warning_codes)||'—']),title);
}

function formulae() {
  const rows=[
    [tr('Acceptance','采纳率'),tr('Accepted ÷ proposed. Zero proposals leave both acceptance and rejection undefined.','采纳数 ÷ 提出数。若提出数为零，采纳率和拒绝率均无定义。')],
    [tr('Rejection','拒绝率'),tr('(Proposed − accepted) ÷ proposed.','（提出数 − 采纳数）÷ 提出数。')],
    [tr('Contribution','贡献率'),tr('Accepted ÷ output tokens, only if accepted tokens are confirmed in the output.','采纳数 ÷ 输出 token 数。仅当后端能确认采纳 token 进入输出时计算。')],
    [tr('Wall speedup','耗时加速比'),tr('A elapsed ÷ B elapsed. Decode speedup uses B tok/s ÷ A tok/s.','A 耗时 ÷ B 耗时。解码加速比使用 B 生成速率 ÷ A 生成速率。')],
    [tr('Time saved','节省时间'),tr('A − B. Divide by A to get latency reduction. TTFT change is B − A.','A − B。除以 A 得到延迟降幅。首 token 延迟变化按 B − A 计算。')],
    [tr('Averages','平均值'),tr('Weighted acceptance pools counts. Per-request means omit missing reports and zero proposals.','加权采纳率汇总 token 数后相除。逐请求均值排除无候选及报告缺失的请求。')],
    [tr('Evidence','证据'),tr('A point describes an association under this configuration. Check output lengths, cache state and correctness before interpreting a gain.','每个点只反映该配置下的关联。在解读收益之前，请核对输出长度、缓存状态与任务正确性。')]
  ];
  return html`<details class="explain"><summary>${tr('How to read these results','解读方法与计算公式')}</summary>${kv(rows)}</details>`;
}

function scorecard(s) {
  const o=overview(s);
  return stats([
    [tr('Wall speedup','耗时加速比'),ratio(o.speedup),tr('Median of pairs','逐对比值中位数'),speedClass(o.speedup),tr('Baseline time ÷ speculative time','基线耗时 ÷ 投机耗时')],
    [tr('Draft acceptance','草稿采纳率'),rate(o.weighted),tr('Mean ','均值 ')+rate(o.average),'positive',tr('Total accepted ÷ total proposed','总采纳数 ÷ 总提出数')],
    [tr('Proposed tokens','提出的 token'),integer(o.proposed),tr('✓ ','采纳 ')+integer(o.accepted)+tr(' · × ',' · 拒绝 ')+integer(o.rejected),'',tr('Accepted and rejected draft tokens','采纳与拒绝的草稿 token 数')],
    [tr('Time saved (signed)','节省时间（有正负）'),signed(o.saved),tr('Total A − B','合计 A − B'),signClass(o.saved),tr('Sum of A time − B time. A negative value means the speculative runs took longer.','各对 A 耗时 − B 耗时之和。负值表示开启投机解码后总耗时增加。')],
    [tr('B decode · tok/s','B 解码 · tok/s'),num(o.throughput),tr('B/A ','B/A ')+ratio(o.throughputRatio),'accent',tr('Median B decode speed and median throughput ratio','B 解码速度中位数和吞吐比中位数')],
    [tr('Verified pairs','有效配对'),integer(o.count),tr('On plot ','图中 ')+integer(s.eligible.length),'',tr('Zero or missing proposals are excluded from the scatter plot.','散点图排除无候选和计数缺失的配对。')]
  ]);
}

function workloadChart(s) {
  const groups=[...s.comparisons].sort((a,b)=>(b.speedup?.median??0)-(a.speedup?.median??0));
  const oneModel=unique(groups.map(g=>g.model)).length===1;
  const unconfirmed=g=>g.quality_basis==='unconfirmed';
  return {type:'bar',title:tr('Speedup by workload','各任务加速比'),
    subtitle:groups.some(unconfirmed) ? tr('Paired median · † Output unconfirmed','配对中位数 · † 输出未获确认') :
      tr('Median of valid pairs · sorted by ratio','有效配对中位数 · 按加速比排序'),
    one:true,format:ratio,xLabel:tr('Median speedup ×','加速比中位数 ×'),
    after:groups.length<=5 && html`<div class="workload-notes">
      <div><b>${tr('Wall time','总耗时')}</b><b>${tr('A median','A 中位数')}</b><b>${tr('B median','B 中位数')}</b></div>
      ${groups.map(g=>html`<div>${goGroup(g)}<span>${time(g.off_ms?.median)}</span><span>${time(g.on_ms?.median)}</span></div>`)}
      </div>`,
    points:groups.map(g=>({
      label:(unconfirmed(g)?'† ':'')+label(g.workload)+(oneModel?'':' · '+g.model),title:modelTask(g),
      detail:[label(g.conclusion),'n = '+integer(g.n),ratio(g.speedup?.median),warnings(g.warning_codes)].filter(Boolean).join(' · '),
      values:[g.speedup?.median],colors:[g.speedup?.median>=1?green:coral],
      act:'group',id:JSON.stringify([g.model,g.workload,g.ctx,g.max_tokens])}))};
}
function compareBars(s,mode) {
  const wall=mode==='wall';
  return {type:'bar',title:wall?tr('Request latency','请求延迟'):tr('Decode throughput','解码吞吐量'),
    xLabel:wall?tr('Wall time','端到端耗时')+' ('+unit()+')':'tok/s', legend:armLegend(),
    points:s.pairs.map(p=>({...descriptor(p,s),label:label(p.workload)+' · '+(p.round ?? s.byId.get(p.on_id)?.round ?? ''),
      values:wall?[msValue(p.off_ms),msValue(p.on_ms)]:[p.off_tps,p.on_tps]}))};
}
const exclusions = (s,paginate) => s.excluded.length ? panel(tr('Excluded pairs · full experiment','未纳入的配对 · 全部实验记录'),
  paginate(s.excluded,rows=>table([tr('Pair ID','配对 ID'),tr('Reason','原因'),tr('Requests','请求')],
    rows.map(row=>[row.pair,label(row.reason),list(row.request_ids).map(id=>button('record',id,id,'','link'))]),
    tr('Excluded pairs','排除的配对')),tr('Excluded pairs','排除的配对'))):'';
function inputEffect(s,chart,paginate) {
  const lookup=pairedLookup(s.comparisons), groups=new Map(), points=[];
  for(const p of s.pairs){
    if(!/^prefix_\d+$/.test(p.workload))continue;
    const r=s.byId.get(p.on_id),g=lookup({...p,arm:'on'});
    if(!g || !r || !finite(r.prompt_tokens))continue;
    if(!groups.has(g))groups.set(g,[]);
    groups.get(g).push(r);
    points.push({...descriptor(p,s),x:r.prompt_tokens,y:p.speedup,color:green,shape:0});
  }
  if(!points.length)return '';
  const rows=Array.from(groups.entries()).sort((a,b)=>a[1][0].prompt_tokens-b[1][0].prompt_tokens);
  const title=tr('Fixed JSON task · measured input length','固定 JSON 任务 · 实测输入长度');
  return html`${panel(title,paginate(rows,items=>table([label('model'),tr('Input tokens','实际输入'),tr('Cached','缓存命中'),
    tr('Pairs','配对数'),label('acceptance_pct'),tr('B prefill','B 预填'),tr('B first text','B 首段'),tr('Decode ratio','解码比'),
    tr('Wall speedup','耗时加速比'),tr('Time saved','省时'),label('quality')],items.map(([g,rs])=>{
      const mid=key=>median(rs.map(r=>r[key]));
      return [g.model,integer(mid('prompt_tokens')),integer(mid('cached_tokens')),integer(g.n),
        rate(g.weighted_acceptance_pct),time(mid('prefill_ms')),time(mid('ttft_ms')),
        ratio(g.throughput_speedup?.median),ratio(g.speedup?.median),signed(g.saved_ms?.median),label(g.quality_basis)];
    }),title),title),tr('Medians for each input. A larger prefill share can reduce the end-to-end benefit even at the same draft acceptance.',
      '各输入分别取中位数。预填占比升高时，即使采纳率不变，端到端相对收益也可能下降。'))}
    ${chart({title:tr('Actual input vs. wall speedup','实际输入与耗时加速比'),xLabel:tr('Input tokens','实际输入 token'),
      yLabel:tr('Wall speedup ×','耗时加速比 ×'),one:true,points,
      subtitle:tr('One measured pair per point. Select a point to inspect the response times.','每个点是一组实测配对，选择后可核对两次请求的时间。')})}`;
}

function editTransition(s) {
  const result=s.summary?.edit_transition, bounds=list(result?.edit_pct);
  if (result?.basis!=='adjacent_validated_edit_fractions' || bounds.length!==2 ||
      !bounds.every(finite) || bounds[0]>=bounds[1] || s.pairs.length!==list(s.summary.pairs).length) return null;
  const [left,right]=list(result.observations);
  if (!left || !right || ![left.speedup,right.speedup].every(finite) ||
      !(left.speedup>1 && right.speedup<1))return null;
  return {bounds,left,right,n:result.pairs_per_endpoint};
}

function crossingNote(s) {
  const band=editTransition(s);
  if(!band)return '';
  const ends=[band.left,band.right].map(q=>integer(q.edit_pct)+'% · '+fmt(q.speedup,'×',3)).join(' → ');
  return note(ends+' · '+integer(band.n)+tr(' pairs at each endpoint. Faster and slower requests occurred at neighboring edit fractions. This is specific to the measured tasks. The exact crossing and a draft acceptance threshold remain unknown.',
    ' 对 / 档。相邻的指定修改比例分别观测到加速和减速，仅适用于这组任务。实际交点和草稿采纳率阈值仍未知。'));
}

function editEffect(s,paginate) {
  if (!s.pairs.some(p=>/^plain_\d+$/.test(p.workload)) &&
      !s.pairs.every(p=>/^mutate_\d+$/.test(p.workload))) return '';
  const lookup=pairedLookup(s.comparisons),groups=new Map();
  for (const p of s.pairs) {
    const g=lookup({...p,arm:'on'}), row=s.byId.get(p.on_id);
    if (!g || !finite(row?.edit_pct)) continue;
    if (!groups.has(g)) groups.set(g,{fraction:row.edit_pct,pairs:[]});
    groups.get(g).pairs.push(p);
  }
  if (!groups.size) return '';
  const entries=[...groups.entries()].sort((a,b)=>a[1].fraction-b[1].fraction);
  const title=tr('Requested edits and measured draft counts','指定修改比例与实测草稿数');
  return panel(title,paginate(entries,items=>table([
    label('workload'),label('model'),label('ctx'),tr('Pairs','配对数'),
    tr('Exact, both arms','两组逐字通过'),tr('B accepted / proposed','B 采纳 / 提出'),
    tr('B median accepted','B 采纳数中位数'),tr('Pooled acceptance','加权采纳率'),
    tr('A time','A 耗时'),tr('B time','B 耗时'),tr('Paired speedup','配对加速比')],
    items.map(([g,{pairs}])=>{
      const checks=pairs.flatMap(p=>[s.byId.get(p.off_id)?.quality?.exact,s.byId.get(p.on_id)?.quality?.exact]);
      const complete=pairs.every(p=>finite(p.accepted)&&finite(p.proposed));
      return [goGroup(g),g.model,integer(g.ctx),integer(pairs.length),
        checks.every(v=>typeof v==='boolean')?counts(checks.filter(Boolean).length,checks.length):NA,
        complete?counts(g.accepted,g.proposed):NA,complete?num(median(pairs.map(p=>p.accepted)),1):NA,
        complete?rate(g.weighted_acceptance_pct):NA,time(g.off_ms?.median),time(g.on_ms?.median),fmt(g.speedup?.median,'×',3)];
    }),title),title),tr('The number of proposed tokens can fall as more rows change. A higher rate can accompany fewer accepted tokens. Open Draft analysis for both edit curves.',
      '修改行数增加时，草稿提出数可能下降。更高的采纳率也可能对应更少的采纳数。打开「草稿分析」查看修改比例与采纳率、加速比的关系。'));
}

function formatEffect(s,paginate) {
  if (!s.pairs.some(p=>/^strict_(copy|edit)$/.test(p.workload))) return '';
  const lookup=pairedLookup(s.comparisons), groups=new Map();
  for (const p of s.pairs) {
    if (!/^(strict_)?(copy|edit)$/.test(p.workload)) continue;
    const g=lookup({...p,arm:'on'});
    if (!g) continue;
    if (!groups.has(g)) groups.set(g,[]);
    groups.get(g).push([s.byId.get(p.off_id)?.quality,s.byId.get(p.on_id)?.quality]);
  }
  const aggregate=(pairs,test)=>pairs.every(testable=>typeof test(testable)==='boolean') ?
    counts(pairs.filter(test).length,pairs.length) : NA;
  const title=tr('Plain-text formatting controls','纯文本格式对照');
  if (!groups.size) return '';
  return panel(title,paginate([...groups],rows=>table([
    label('workload'),label('model'),label('ctx'),label('max_tokens'),
    tr('A exact','A 逐字通过'),tr('B exact','B 逐字通过'),tr('B trailing whitespace only','B 仅行尾空白不同'),
    tr('Pooled acceptance','加权采纳率'),tr('Median speedup','加速比中位数')],
    rows.map(([g,pairs])=>[goGroup(g),g.model,integer(g.ctx),integer(g.max_tokens),
      aggregate(pairs,([a])=>a?.exact),aggregate(pairs,([,b])=>b?.exact),
      aggregate(pairs,([,b])=>b?.exact===true?false:b?.exact===false?b.line_ends_match:null),
      rate(g.weighted_acceptance_pct),fmt(g.speedup?.median,'×',3)]),title),title),
    tr('The plain-text prompts add formatting instructions. Both versions use the same strict reference. Trailing spaces or tabs still fail exact match. Each speedup compares A and B within one prompt.',
      '纯文本任务增加格式要求，两版沿用同一严格参考答案。仅行尾空格或制表符不同也算逐字校验失败。加速比只在相同提示词的 A、B 两组内计算。'));
}

export function speculation({study:s,chart,canRun,headers,caps,paginate=listPages().paginate}) {
  if (s.checkedOnly && !s.pairs.length) return empty(tr('No fully checked groups','没有全部通过校验的组'),
    tr('No group here passed the task validator on both arms of every pair. Open writing has only constraint checks.',
       '当前没有每轮两组输出都通过任务校验的实验组。开放写作只做约束检查。'),
    button('clear-filters',tr('Clear filters','清除筛选'),'','reset'));
  const existing=s.pairs.length ? null : savedRun(headers,'ab',s.raw.id);
  if (!s.pairs.length) return html`
    ${panel(tr('Speculative decoding analytics','投机解码性能分析'),
      empty(tr('No verified A/B pairs','没有已验证的 A/B 配对'),
        tr('Compare the same model and prompt with speculation off and on. Single requests have no measured speedup.',
          '使用相同模型和提示词，交替关闭和开启投机解码。单次请求没有可测得的对照加速比。'),
        html`<div class="actions">${existing && button('choose',tr('Open saved A/B','打开已有 A/B 实验'),existing.id,'history')}
          ${button('page',label('requests'),'requests')}
          ${canRun && list(caps?.features).includes('speculative') && button('template',tr('New A/B test','新建 A/B 实验'),'ab','new','primary')}</div>`))}
    ${exclusions(s,paginate)}${formulae()}`;
  const omitted=s.pairs.filter(p=>!(p.proposed>0 && finite(p.acceptance_pct)));
  const changed=s.pairs.filter(p=>p.same_length===false).length;
  const invalid=s.pairs.filter(p=>p.on_quality===false || p.off_quality===false ||
    p.on_constraints===false || p.off_constraints===false || list(p.warning_codes).includes('quality_failed')).length;
  const diff=s.pairs.filter(p=>p.same_text===false).length;
  const unknown=s.pairs.filter(p=>typeof p.same_length!=='boolean').length;
  const rejected=s.eligible.filter(p=>p.proposed>0 && p.accepted===0).length;
  return html`
    ${scorecard(s)}
    <p class="subtle">${s.checkedOnly ? tr(
      'Every paired answer in each included group passed its task check. Open-ended tasks and partial passes are excluded.',
      '仅保留全部配对中两份回答都通过任务校验的组。开放式任务和未全部通过的组已排除。') :
      tr('Verified timed A/B pairs only. Draft rates pool B token counts. The scatter plot requires at least one proposal.',
      '仅统计经验证的 A/B 计时配对。草稿采纳率按配对中 B 组的合计 token 数计算。散点图仅绘制提出过候选的配对。')}</p>
    <div class="split">
      ${chart(scatter(s))}${chart(workloadChart(s))}
    </div>
    <div class="evidence-line">
      <span>${tr('No proposals','无候选')} <b>${integer(s.none.length)}</b></span>
      ${rejected>0 && html`<span>${tr('All proposals rejected','所有候选均被拒绝')} <b class="caution">${integer(rejected)}</b></span>`}
      <span>${tr('Unknown acceptance','采纳率未知')} <b>${integer(s.missing)}</b></span>
      <span>${tr('Length changed','长度不同')} <b class="${changed?'caution':''}">${integer(changed)}</b></span>
      ${unknown>0 && html`<span>${tr('Length unknown','长度未知')} <b>${integer(unknown)}</b></span>`}
      <span>${tr('Output changed','文本不同')} <b class="${diff?'caution':''}">${integer(diff)}</b></span>
      ${invalid>0 && html`<span>${tr('Failed task or constraint','任务或约束未通过')} <b class="caution">${integer(invalid)}</b></span>`}
      ${button('page',label('quality'),'quality','next','link')}
    </div>
    ${rejected>0 && rejected===s.pairs.length && note(tr(
      'Every ON request proposed draft tokens and accepted none. These are measured 0% rates. Select a point to inspect verification steps and output checks.',
      '每个开启组请求都提出了草稿，采纳数均为零。这些点的采纳率实测为 0%。点选后可核对验证轮次与任务校验。'),'warning')}
    ${formulae()}
    ${formatEffect(s,paginate)}
    ${crossingNote(s)}
    ${editEffect(s,paginate)}
    ${inputEffect(s,chart,paginate)}
    ${omitted.length>0 && html`<details class="explain"><summary>${tr('Outside the scatter plot','未进入散点图的配对')} · ${integer(omitted.length)}</summary>
      ${note(tr('Zero proposals have no acceptance rate. Missing counters cannot establish a zero.','无候选时采纳率无定义。缺少计数也无法判断是否提出过候选。'))}
      ${paginate(omitted,rows=>pairedRows(s,rows),tr('Outside the scatter plot','未进入散点图的配对'))}</details>`}
    ${panel(tr('Paired statistics','配对统计'),paginate(s.comparisons,rows=>rows.map(groupSummary),tr('Paired statistics','配对统计'),12),
      tr('Expand a group for distributions. A 95% median interval needs at least six independent pairs.',
        '展开查看各组分布。中位数的 95% 置信区间至少需要六组独立配对。'))}
    <div class="twins">
      ${chart(compareBars(s,'wall'))}${chart(compareBars(s,'tps'))}
      ${chart(pairHistory(s,'acceptance_pct',tr('Acceptance over time','采纳率历史'),tr('Acceptance (%)','采纳率（%）')))}
      ${chart(pairHistory(s,'speedup',tr('Speedup over time','加速比历史'),tr('Wall speedup ×','耗时加速比 ×')))}
    </div>
    ${panel(tr('Every pair','逐轮配对'),paginate(s.pairs,rows=>pairedRows(s,rows),tr('Every pair','逐轮配对')),tr('Select a workload to inspect both requests.','选择任务查看两次请求的详情。'))}
    ${exclusions(s,paginate)}`;
}

function pairPicker(pair,s,pairs) {
  const index=pairs.indexOf(pair);
  if(index<0 || pairs.length<2)return html`<span>${band(pair,s)}</span>`;
  // Keep even a 4,096-request study cheap. The window moves with selection.
  const first=Math.max(0,Math.min(index-48,pairs.length-96));
  const items=pairs.slice(first,first+96).map((p,i)=>[p.pair,
    (first+i+1)+' / '+pairs.length+' · '+label(p.workload)+' · '+band(p,s)+' · '+fmt(p.speedup,'×',3)]);
  return select('inspect-pair',items,pair.pair,tr('Browse filtered A/B pairs','切换筛选后的 A/B 配对'));
}

export function pairDetails(pair,s,timeline='',pairs=[]) {
  const a=s.byId.get(pair.off_id),b=s.byId.get(pair.on_id);
  return html`<div class="item-title">${modelTask(pair)}${pairPicker(pair,s,pairs)}</div>
    ${stats([
      [tr('Wall speedup','耗时加速比'),ratio(pair.speedup),'A / B',speedClass(pair.speedup)],
      [tr('Decode ratio','解码吞吐比'),ratio(pair.throughput_speedup),'B / A'],
      [tr('Time saved','节省时间'),signed(pair.saved_ms),signed(pair.latency_reduction_pct,rate),signClass(pair.saved_ms)],
      [tr('TTFT change','首 token 变化'),signed(pair.ttft_change_ms),signed(pair.ttft_change_pct,rate)]])}
    ${table([tr('Arm','组别'),label('wall_ms'),label('ttft_ms'),label('decode_tps'),tr('Cached','已缓存'),tr('Output','输出'),
      tr('Quality checks','质量检查'),tr('Energy','能耗'),tr('Implementation','实现')],
      [a,b].map(r=>[button('record',label(r.arm),r.id,'','link'),time(r.wall_ms),time(r.ttft_ms),tps(r.decode_tps),
        integer(r.cached_tokens),integer(r.decoded),passed(r.quality?.passed),fmt(r.energy_j,' J'),r.implementation]),
      tr('Both requests','两次请求'))}
    <div class="pair-facts">${kv([
      [tr('Accepted / proposed','采纳 / 提出'),counts(pair.accepted,pair.proposed)],
      [label('acceptance_pct'),rate(pair.acceptance_pct)],[tr('Rejection','拒绝率'),rate(pair.rejection_pct)],
      [tr('Contribution','贡献率'),rate(pair.contribution_pct)],
      [tr('Identical output','文本相同'),bool(pair.same_text)]
    ])}</div>
    ${list(pair.warning_codes).length>0 && note(warnings(pair.warning_codes),'warning')}
    ${timeline}
    ${kv([
      [tr('Pair ID','配对 ID'),pair.pair],
      [tr('Accepted per verification','每次验证采纳数'),num(pair.accepted_per_step,2)],
      [tr('Accepted per wall second','每秒采纳数'),num(pair.accepted_per_s)],
      [tr('Same output length','输出等长'),bool(pair.same_length)]])}
    ${formulae()}
    ${rawBlock(pair,tr('Raw comparison','原始配对'))}`;
}

function positionSummary(records) {
  const profiles=records.map(r=>[r,drafts(r)]).filter(([,d])=>
    d?.verification_steps>0 && list(d.accepted_by_position).length>0 &&
    sum(d.accepted_by_position)===d.accepted && list(d.accepted_length_histogram).length>0 &&
    sum(d.accepted_length_histogram)===d.verification_steps);
  const total=sum(profiles.map(([,d])=>d.verification_steps));
  const n=Math.max(0,...profiles.map(([,d])=>d.accepted_by_position.length));
  const col=(field,i)=>sum(profiles.map(([,d])=>d[field][i] ?? 0));
  return {profiles,total,
    positions:Array.from({length:n},(_,i)=>[i+1,100*col('accepted_by_position',i)/total]),
    histogram:Array.from({length:Math.max(0,...profiles.map(([,d])=>d.accepted_length_histogram.length))},
      (_,i)=>[i,col('accepted_length_histogram',i)])};
}

function heatmap({profiles,positions},paginate) {
  const title=tr('Accepted prefix by verification position','逐次请求的采纳前缀分布');
  const size=Math.max(1,Math.min(40,Math.floor(2048/positions.length)));
  return panel(title,paginate(profiles,rows=>table([tr('Request','请求'),...positions.map(([k])=>'#'+k)],
    rows.map(([r,d])=>[
      button('record',label(r.workload)+' · '+r.round,r.id,'','link'),
      ...positions.map(([k])=>{
        const count=d.accepted_by_position[k-1] ?? 0, mass=count/d.verification_steps;
        return html`<span class="heat" style="--a:${Math.min(.48,mass*.48)}" title="${counts(count,d.verification_steps)}">${rate(100*mass)}</span>`;
      })]),title,'heat-table'),title,size),
    tr('Fraction of verification steps that accepted at least k tokens. Only requests with complete position counts are shown.',
      '每个单元格显示至少采纳 k 个 token 的验证轮次占比。只显示具有完整位置计数的请求。'));
}
function distributionChart(title,xLabel,values,position=false) {
  const yLabel=position?tr('Steps (%)','验证轮次（%）'):tr('Count','次数');
  return {title,xLabel,yLabel,lines:position,stems:!position,zero:true,yRange:position?[0,100]:null,
    points:values.map(([x,y])=>({x,y,color:position?blue:green,title:xLabel+' · '+x,detail:yLabel+' · '+(position?rate(y):integer(y))}))};
}
function stepCharts(s,chart,paginate) {
  const rows=s.records.filter(r=>r.arm==='on' && r.verified && r.status==='ok' && drafts(r)?.verification_steps>0);
  const pos=positionSummary(rows),trace=traces(rows),step=tr('Verification step','验证轮次');
  const perStep=rows.map(r=>({x:100*r.drafts.accepted/(r.drafts.generated || NaN),y:r.drafts.accepted/r.drafts.verification_steps,
    title:r.model+' · '+label(r.workload),id:r.id,act:'record',detail:counts(r.drafts.accepted,r.drafts.verification_steps)}));
  return html`
    ${pos.profiles.length>0 && html`<div class="twins">
      ${chart(distributionChart(tr('Accepted length distribution','采纳长度分布'),tr('Accepted tokens / step','各轮采纳 token 数'),pos.histogram))}
      ${chart({...distributionChart(tr('Steps accepting at least k tokens','至少采纳 k 个词元的验证轮次'),tr('Prefix position k','前缀位置 k'),pos.positions,true),
        subtitle:tr('Denominator includes every verification step, even shorter drafts.','分母是全部验证轮次，包含长度不足 k 的草稿。')})}
    </div>${heatmap(pos,paginate)}`}
    ${trace.steps>0 && html`<div class="twins">
      ${chart(distributionChart(tr('Draft length distribution','草稿长度分布'),tr('Proposed tokens / step','各轮提出的 token 数'),trace.lengths))}
      ${chart(distributionChart(tr('Rejection distribution','拒绝数分布'),tr('Rejected tokens / step','各轮拒绝的 token 数'),trace.rejected))}
    </div>
    ${chart({title:tr('Acceptance among proposals at position k','第 k 位实际候选的采纳率'),
      subtitle:tr('Only complete traces. Each position uses its own count of proposed tokens as the denominator.',
        '仅使用完整跟踪记录。每个位置均以实际提出该位置候选的次数为分母。'),
      xLabel:tr('Position k','位置 k'),yLabel:tr('Accepted (%)','采纳率（%）'),lines:true,yRange:[0,100],
      points:trace.positions.map(p=>({x:p.position,y:p.pct,color:blue,title:'#'+p.position+' · '+rate(p.pct),
        detail:tr('Accepted / proposed ','采纳 / 提出 ')+counts(p.accepted,p.proposed)}))})}`}
    ${perStep.some(p=>finite(p.x)) && chart({title:tr('Verification efficiency','验证效率'),
      subtitle:tr('Each point uses the reported number of verification steps.','每个点均使用后端报告的真实验证轮次。'),
      xLabel:tr('Acceptance (%)','采纳率（%）'),yLabel:tr('Accepted per step','每轮采纳数'),range:[0,100],zero:true,points:perStep})}
    ${panel(tr('Trace availability','细粒度数据可用性'),kv([
      [step,integer(sum(rows.map(r=>r.drafts.verification_steps)))],
      [tr('Requests with position counts','含位置计数的请求'),integer(pos.profiles.length)],
      [tr('Requests with full step traces','含完整逐步日志的请求'),integer(trace.requests)],
      [tr('Target model steps','目标模型执行步数'),NA],
      [tr('Verification compute time','验证计算耗时'),NA]]),
      tr('Verification steps do not count all target-model calls. Accepted lengths cannot reconstruct proposed or rejected lengths. Acceptance bookkeeping does not measure verification compute.',
        '验证轮次数不能代表全部目标模型调用。采纳长度无法还原提出或拒绝长度。采纳记账耗时也无法代表验证计算耗时。'))}`;
}

export function draftView({study:s,chart,paginate=listPages().paginate}) {
  const records=s.records.filter(r=>r.arm==='on' && r.status==='ok' && r.verified===true);
  const valid=records.filter(r=>drafts(r)),accepted=sum(valid.map(r=>r.drafts.accepted)),proposed=sum(valid.map(r=>r.drafts.generated));
  const stacked={
    type:'bar',stack:true,title:tr('Draft token breakdown','逐请求草稿 token 构成'),
    xLabel:tr('Proposed tokens','提出的 token 数'),legend:[{color:green,label:tr('Accepted','采纳')},{color:coral,label:tr('Rejected','拒绝')}],
    points:valid.filter(r=>r.drafts.generated>0).map(r=>({
      label:label(r.workload)+' #'+r.round,title:modelTask(r),id:r.id,act:'record',link:r.pair,
      values:[r.drafts.accepted,r.drafts.generated-r.drafts.accepted],
      detail:tr('Accepted / proposed ','采纳 / 提出 ')+counts(r.drafts.accepted,r.drafts.generated)+' · '+rate(drafts(r).acceptancePct)}))
  };
  const mutation=s.pairs.filter(p=>finite(s.byId.get(p.on_id)?.edit_pct));
  return html`${stats([
    [tr('Verified ON requests','已验证的开启请求'),integer(records.length),tr('Paired + unpaired','含未配对请求')],
    [tr('Reported requests','有报告的请求'),integer(valid.length),tr('Missing ','缺失 ')+integer(records.length-valid.length)],
    [tr('Proposed','提出'),integer(proposed)],
    [tr('Accepted','采纳'),integer(accepted),'','positive'],
    [tr('Rejected','拒绝'),finite(proposed)?integer(proposed-accepted):NA,'','negative'],
    [tr('Weighted acceptance','加权采纳率'),proposed>0 ? rate(100*accepted/proposed) : NA,
      tr('Rejection ','拒绝率 ')+(proposed>0 ? rate(100*(proposed-accepted)/proposed) : NA)]])}
    <p class="subtle">${tr('All successful, verified speculation-on requests, including those without a baseline. Counts use reported tokens. Rates divide total accepted or rejected tokens by total proposed tokens.',
      '统计所有已验证且成功的投机开启请求，含没有基线的请求。计数取自已报告的 token，采纳率和拒绝率分别以总采纳数、总拒绝数除以总提出数。')}</p>
    ${formulae()}
    ${valid.length ? chart(stacked) : empty(tr('No attributable proposals','尚无可归属的草稿计数'),
      tr('Inspect each request for the backend status and data source.','在请求详情中查看后端状态和数据来源。'),button('page',label('requests'),'requests'))}
    ${panel(tr('Sequence and token counters','序列与 token 计数'),paginate(records,rows=>table(
      [label('workload'),label('round'),tr('Attempts','尝试'),tr('Sequences made','生成序列'),tr('Sequences accepted','采纳序列'),
        tr('Proposed','提出'),tr('Accepted','采纳'),tr('Rejected','拒绝'),label('acceptance_pct'),tr('Steps','验证轮次'),
        tr('Accepted / step','采纳 / 轮次'),tr('Accepted / s','采纳 / 秒'),tr('Draft time','草稿耗时'),tr('Bookkeeping','采纳记账')],rows.map(r=>{
        const d=drafts(r); return [button('record',label(r.workload),r.id,'','link'),integer(r.round),
          integer(d?.attempts),integer(d?.generated_sequences),integer(d?.accepted_sequences),integer(d?.generated),
          integer(d?.accepted),integer(d?.rejected),rate(d?.acceptancePct),integer(d?.verification_steps),num(d?.mean_accepted_length,2),
          d && r.wall_ms>0 ? num(1000*d.accepted/r.wall_ms) : NA,time(d?.draft_ms),time(d?.accept_ms)];
      }),tr('Draft counts','草稿计数')),tr('Draft counts','草稿计数')),
      tr('Accepted per second uses request wall time. A draft sequence may contain multiple tokens.','每秒采纳数按请求端到端耗时计算。一个草稿序列可以含有多个 token。'))}
    ${stepCharts(s,chart,paginate)}
    ${crossingNote(s)}
    ${mutation.length>0 && html`<div class="twins">${['acceptance_pct','speedup'].map(k=>chart({
      title:k==='speedup'?tr('Input edits vs. speedup','输入修改比例与加速比'):tr('Input edits vs. acceptance','输入修改比例与采纳率'),
      xLabel:tr('Requested edits (%)','指定修改比例（%）'),yLabel:k==='speedup'?tr('Speedup ×','加速比 ×'):tr('Acceptance (%)','采纳率（%）'),
      one:k==='speedup',range:[0,100],yRange:k==='speedup'?null:[0,100],
      bracket:k==='speedup'?editTransition(s)?.bounds:null,
      bracketLabel:tr('Adjacent edit fractions with opposite timing results','计时方向相反的相邻修改档位'),points:mutation.map(p=>({
        ...descriptor(p,s),x:s.byId.get(p.on_id).edit_pct,y:p[k]}))}))}</div>`}
  `;
}

export function advisor({study:s,chart,caps,state,mutable,paginate=listPages().paginate}) {
  const planner=batchPlanner({study:s,state,mutable,paginate});
  if (!s.comparisons.length) return html`${planner}${panel(tr('Speculation advisor','投机解码建议'),
    empty(caps?.enabled && Array.isArray(caps.features) && !caps.features.includes('speculative') ? label('backend_unsupported') : label('insufficient_evidence'),
      tr('Choose a saved A/B experiment with comparable pairs.','请选择含可比配对的已保存 A/B 实验。')))}`;
  const p=s.summary.policies;
  const filtered=s.comparisons.filter(g=>list(g.break_even_pct).length===2);
  const evidence=g=>html`<article class="advice">
    <header><h3>${goGroup(g)} · ${g.model}</h3>${flag(g.recommendation)}</header>
    <p>${g.architecture} · ${g.quantization} · ${g.ctx} ctx · ${g.max_tokens} max · ${label('parallel')} ${g.parallel} · n = ${g.n}</p>
    <p class="statement">${local(g.evidence)}</p>
    ${kv([[tr('Weighted acceptance','加权采纳率'),rate(g.weighted_acceptance_pct)],
      [tr('Median speedup','加速比中位数'),ratio(g.speedup?.median)],
      [tr('Bounds','区间依据'),g.bound_method==='median_ci95' ? '95% CI' : tr('Sample range','样本范围')],
      [tr('Prompt repetition','提示重复率'),rate(g.prompt_repetition_pct?.median)],
      [tr('Source similarity','原文相似度'),rate(g.source_similarity_pct?.median)],
      [tr('Identical output','相同输出'),g.same_text_n>0?counts(g.same_text,g.same_text_n):NA],
      [tr('Quality evidence','质量依据'),label(g.quality_basis)],
      [tr('Excluded pairs','排除的配对'),integer(g.excluded_n)]])}
    ${list(g.warning_codes).length>0 && note(warnings(g.warning_codes),'warning')}</article>`;
  return html`
    ${planner}
    ${panel(tr('Recommendations for this experiment','本实验的建议'),
      paginate(s.comparisons,rows=>html`<div class="advice-list">${rows.map(evidence)}</div>`,label('advisor'),12),
      tr('Applies to this hardware, task and configuration. No automatic switching.','仅适用于本次硬件、任务与配置。不会自动切换设置。'))}
    ${panel(tr('Empirical break-even interval','实测盈亏平衡区间'),
      filtered.length ? paginate(filtered,rows=>table([label('model'),label('workload'),label('ctx'),'n',tr('Observed bracket','观测区间')],
        rows.map(g=>[g.model,goGroup(g),integer(g.ctx),g.n,g.break_even_pct.map(rate).join(' – ')]),
        tr('Local break-even estimates','本地盈亏平衡估计')),tr('Local break-even estimates','本地盈亏平衡估计')) :
        note(tr('N/A · No reliable crossing of 1× within any one matched group.','N/A · 各可比组内尚未观测到可靠的 1× 跨越区间。')),
      tr('A bracket needs replicated, quality-checked observations on both sides of 1× within the same workload. It is not a universal threshold.',
        '区间要求同一任务中有多次通过质量检查且分布在 1× 两侧的观测。该区间只适用于对应条件。'))}
    ${panel(tr('Held-out policy comparison · full experiment','留出集策略比较 · 全实验'),
      p?.n>0 ? html`
        ${stats([[tr('Always off','始终关闭'),time(p.always_off_ms)],[tr('Always on','始终开启'),time(p.always_on_ms)],
          [tr('Adaptive','自适应建议'),time(p.adaptive_ms)],[tr('Reload estimate','估计重载开销'),time(p.switch_cost_ms)],
          [tr('Including switches','含切换开销'),time(p.adaptive_with_switch_ms)]])}
        ${kv([[tr('Held-out pairs','留出配对'),integer(p.n)],[tr('On choices','选择开启'),integer(p.on_choices)],
          [tr('Switches','切换次数'),integer(p.switches)],
          [tr('Comparable outputs','输出可比的配对'),integer(p.checked_pairs)],
          [tr('Uncertain outputs','输出可比性未确认'),integer(p.uncertain_pairs)]])}
        ${note(tr('Totals use all held-out timings, including failed checks or capped answers. They cannot establish completed useful work or semantic correctness. Switch costs use measured preload times when available. This is a replay.',
          '总耗时包含所有留出配对，即使校验失败或输出达到上限也会计时。不能据此判断有效工作量或语义正确性。回放中的切换开销依据实测预加载时间估计。'))}
        ${list(p.choices).length>0 && rawBlock(p.choices,tr('Held-out decisions','逐对选择'))}` :
        note(tr('N/A · Repeat the same serial workload and reserve later pairs for evaluation.','N/A · 请多次串行运行同一任务，保留后续配对用于评估。')),
      tr('First three matched serial pairs per workload inform the policy. Later pairs evaluate it. Filters above do not affect this section.',
        '每组用最早三次串行配对确定策略，再用后续配对评估。上方筛选不影响此部分。'))}
    ${s.eligible.length>0 && chart({...scatter(s),bracket:s.comparisons.length===1 ? filtered[0]?.break_even_pct : null})}
  `;
}
