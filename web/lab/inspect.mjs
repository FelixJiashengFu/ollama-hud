import {NA,html,tr,num,fmt,integer,rate,ratio,time,tps,bool,passed,date,memory,
  label,flag,rawBlock,button,panel,empty,note,kv,stats,table,select,listPages} from './ui.mjs';
import {finite,list,unique,median,drafts,requestTimes,liveRows,clockSummary} from './data.mjs';
import {distribution} from './analytics.mjs';

const recButton=(r,text)=>button('record',text,r.id,'','link');
const keyPair = (n,d) => integer(n)+' / '+integer(d);
const evaluated = (n,d) => d>0 ? keyPair(n,d) : NA;
const badge = r => r?.arm ? label(r.arm) : label(r?.src);
const identity = (r,i) => [i==null?'':'#'+(i+1),date(r.started_ms,true),r.model,label(r.workload),badge(r)].filter(Boolean).join(' · ');
const durationNames = () => [
  [tr('Client queue','本地排队'),'queue_ms'],
  [tr('Engine startup outside request','请求前引擎启动'),'startup_ms'],
  [tr('Preload outside request','请求前预加载'),'load_ms'],
  [tr('Cache preparation outside request','请求前缓存准备'),'cache_prepare_ms'],
  [tr('Load within request','请求内加载'),'request_load_ms'],
  [tr('Prefill','提示处理'),'prefill_ms'],
  [label('ttft_ms'),'ttft_ms'],
  [tr('Decode','解码'),'decode_ms'],
  [tr('Server total','服务端总计'),'server_ms'],
  [label('wall_ms'),'wall_ms'],
  [tr('Draft work','草稿生成'),'draft_ms'],
  [tr('Acceptance bookkeeping','采纳记账'),'accept_ms'],
  [tr('Verification time','验证计算耗时'),'verification_ms']
];
function measuredCounter(r,key) {
  if (r.src && key==='load_ms') return NA;
  if (r.src && key==='request_load_ms') return time(r.load_ms);
  if (key==='load_ms' && r.params?.backend==='llama-server' && finite(r.startup_ms) && r.load_ms===r.startup_ms) {
    return tr('Included in startup','已计入启动');
  }
  return time(r[key] ?? drafts(r)?.[key]);
}

export function timeline(records,zoom=1) {
  const max=Math.max(0,...records.map(r=>r?.wall_ms).filter(finite));
  const controls=max>0 ? html`<label class="slider">${tr('Zoom','缩放')}
    <input data-key="time-zoom" type="range" min="1" max="10" value="${zoom}">
    <output>${zoom}×</output></label>` : '';
  const bodies=records.map((r,i)=>{
    const spans=requestTimes(r);
    return html`<article class="lanes">
      <h3>${records.length>1?'#'+(i+1)+' · ':''}${identity(r)}</h3>
      ${!spans.length && note(tr('N/A · No client wall clock for this request.','N/A · 没有该请求的客户端计时。'))}
      ${spans.map(span=>{
        const title=label(span.name)+' · '+time(span.start)+' → '+time(span.end)+' · '+time(span.end-span.start);
        return html`<div class="lane"><div><span>${label(span.name)}</span><b>${time(span.end-span.start)}</b></div>
          <div class="track"><span tabindex="0" class="bar ${span.name}" role="img" aria-label="${title}" title="${title}"
            style="left:${100*span.start/max}%;width:${100*(span.end-span.start)/max}%"><span>${time(span.start)} → ${time(span.end)}</span></span></div></div>`;
      })}
    </article>`;
  });
  const body=html`
    ${max>0 && html`<div class="waterfall" tabindex="0" role="region" aria-label="${tr('Request timeline','请求时间线')}">
      <div class="zoom-area" style="width:${zoom*100}%">
      <div class="axis">${[0,.25,.5,.75,1].map(x=>html`<span>${time(x*max)}</span>`)}</div>${bodies}</div></div>`}
    ${table([tr('Duration','耗时'),...records.map((r,i)=>'#'+(i+1)+' · '+badge(r))],
      durationNames().map(([k,field])=>[k,...records.map(r=>measuredCounter(r,field))]),tr('Latency breakdown','耗时分解'),'phase-table')}
    ${note(tr('The timeline starts at client dispatch. Startup and preloading can be shared by a block of requests. Server phases may overlap. Durations without aligned timestamps stay in the table. Do not add them to the waterfall.',
      '时间线从客户端发出请求算起。同一批任务可共用引擎启动和预加载。服务端阶段可能重叠，缺少对齐时间戳时仅列耗时，不要与时间线相加。'))}`;
  return panel(tr('Inference timeline','推理时间线'),body,tr('Client timing and separate server counters','客户端计时与独立服务端计数'),controls);
}

// Legacy character alignment could mislabel a correctly changed value
// when the only difference from the reference was trailing whitespace.
function oldAlignment(q) {
  return q?.kind==='mutate' && !q.edit_attribution && q.line_ends_match===true &&
    q.exact===false && q.target_correct===false;
}

function validation(q) {
  if (!q || typeof q!=='object') return note(tr('N/A · No validation was recorded.','N/A · 未记录质量检查。'));
  const checks=[
    [tr('Validator result','校验结果'),passed(q.passed)],
    [tr('Exact reference','与参考完全一致'),bool(q.exact)],
    [tr('Characters / bytes','字符 / 字节'),keyPair(q.chars,q.bytes)],
    [tr('Repetition','重复率'),rate(q.repetition_pct)],
    [tr('Edit distance','编辑距离'),integer(q.edit_distance)],
    [tr('Character error rate','字符错误率'),rate(q.cer_pct)],
    [tr('Reference similarity','参考相似度'),rate(q.similarity_pct)],
    [tr('Source similarity','原文相似度'),rate(q.source_similarity_pct)]
  ];
  const checksByKey=[
    ['line_ends_match',tr('Match ignoring trailing spaces and tabs','忽略行尾空格和制表符后一致')],
    ['constraints_met',tr('Explicit constraints','显式约束')],['length_ok',tr('Length constraint','长度约束')],
    ['target_correct',tr('Required edit correct','目标修改正确')],['unchanged',tr('Other content preserved','保留非目标内容')],
    ['json_valid',tr('Valid JSON','JSON 有效')],['unique_keys',tr('Unique keys','键无重复')],
    ['schema_valid',tr('Example schema','示例结构符合要求')],['syntax_valid',tr('Subset syntax','受限语法')],
    ['static_safe',tr('Allowed operations','允许的运算')],['behavior_preserved',tr('Tested behavior preserved','测试行为保持')],
    ['uses_multiplication',tr('Uses multiplication','使用乘法')]];
  for (const [key,title] of checksByKey) if (key in q) checks.push([title,bool(key==='target_correct' && oldAlignment(q)?null:q[key])]);
  if ('requested_rows' in q) checks.push(
    [tr('Row IDs aligned','行编号已对齐'),bool(q.rows_aligned)],
    [tr('Correct values / requested rows','正确值 / 指定行数'),keyPair(q.correct_target_rows,q.requested_rows)],
    [tr('Other rows changed, including spaces','其他行改动数，含空格'),integer(q.other_rows_changed)]);
  if ('required_phrases' in q) checks.push([tr('Phrases present','命中短语'),keyPair(q.found_phrases,q.required_phrases)]);
  if (q.target_words!=null) checks.push([tr('Words / target','词数 / 目标'),keyPair(q.words,q.target_words)],
    [tr('Word count met','字数符合要求'),bool(q.word_count_ok)]);
  if (oldAlignment(q)) checks.push([tr('Legacy edit attribution','旧版修改归属'),
    tr('Character alignment conflicts with the line check. Inspect the original JSON.','字符对齐与行尾检查冲突。原始读数保留在 JSON 中。')]);
  else if ('unexpected_edits' in q) checks.push([tr('Unexpected edits','意外修改数'),integer(q.unexpected_edits)]);
  if ('tests_run' in q) checks.push([tr('Fixed tests passed','通过的预设用例'),evaluated(q.tests_passed,q.tests_run)]);
  if (q.missing_definition) checks.push([tr('Format check','输出格式'),tr('Return statement without the required function','只返回了函数体，缺少所需函数定义')]);
  if (q.line_ends_match && q.exact===false) checks.push([tr('Strict check','严格判定'),
    tr('Only trailing whitespace differs. Exact match still fails.','仅行尾空白有差异。逐字校验仍未通过。')]);
  return html`${kv(checks)}${q.validator && note(q.validator)}`;
}

function counterTable(r) {
  const names=[['response',tr('Response','请求响应')],['task_log',tr('Task log','任务日志')],
    ['slot_log',tr('Slot log','槽位日志')],['metrics_delta',tr('Metrics delta','指标差分')],
    ['statistics_delta',tr('Runner statistics delta','运行器统计差分')],
    ['batch_zero',tr('Zero across idle boundaries','空闲边界之间整批为零')]];
  const sources=names.filter(([key])=>r.draft_evidence?.[key]);
  if (!sources.length) return '';
  const ambiguous=r.drafts?.status==='ambiguous';
  return html`<details class="explain" ${ambiguous?'open':''}>
    <summary>${tr('Evidence by source','各来源独立读数')}</summary>
    ${ambiguous && note(tr('Attribution is unresolved. These separate readings do not enter acceptance statistics.',
       '归属或口径存在分歧。以下各来源读数不进入采纳率统计。'),'warning')}
    ${table([label('source'),label('status'),tr('Accepted / proposed','采纳 / 提出'),tr('Verification steps','验证轮次'),
      tr('Sequences generated','提出序列数')],sources.map(([key,name])=>{
        const v=r.draft_evidence[key];
        return [name,label(v.status),v.status==='measured'?keyPair(v.accepted,v.proposed):NA,
          integer(v.verification_steps),integer(v.generated_sequences)];
      }),tr('Independent counter evidence','独立计数证据'))}
  </details>`;
}

export function recordDetails(r,source=r) {
  const d=drafts(r), evidence=r.drafts;
  const clock=clockSummary(r);
  const active=!!(r.implementation && r.implementation!=='none');
  return html`
    <div class="item-title">${r.model ?? NA} · ${r.workload?label(r.workload):label(r.src)} ${flag(r.status)}</div>
    ${r.error && note(r.error,'warning')}
    ${stats([[label('wall_ms'),time(r.wall_ms)],[label('ttft_ms'),time(r.ttft_ms)],
      [label('decode_tps'),tps(r.decode_tps)],[label('acceptance_pct'),rate(d?.acceptancePct)]])}
    <h3>${tr('Identity & attribution','请求标识与归属')}</h3>
    ${kv([
      [tr('Request ID','请求 ID'),r.id],[tr('Started','开始时间'),date(r.started_ms)],
      [tr('Source experiment','源实验'),r.experiment_id],
      [tr('First observed','首次观测'),date(r.observedAt)],[tr('Completion observed','观测到完成'),date(r.finishedObservedAt)],
      [tr('PID / port','进程 / 端口'),(r.pid ?? NA)+' / '+(r.runner_port ?? evidence?.port ?? NA)],
      [tr('Task / slot','任务 / 槽位'),(evidence?.task_id ?? r.task_id ?? NA)+' / '+(evidence?.slot_id ?? r.slot_id ?? NA)],
      [label('quantization'),r.quantization],[label('ctx'),integer(r.ctx)],
      [tr('Speculation implementation','投机实现'),active?r.implementation:label(r.implementation)],
      [tr('Verified engine','后端已验证'),bool(r.verified)],
      [tr('Unverified controls','未核验参数'),list(r.unverified_fields).length?list(r.unverified_fields).map(label).join(' · '):r.verified?label('none'):NA],
      [tr('Draft status','草稿状态'),label(evidence?.status)],
      [label('source'),label(evidence?.source)],
      [tr('Attribution','归属依据'),label(evidence?.confidence)],
      [tr('Reason','原因'),label(evidence?.reason)]
    ])}
    ${counterTable(r)}
    <h3>${tr('Token accounting','Token 统计')}</h3>
    ${kv([
      [tr('Prompt / cached','输入 / 缓存'),keyPair(r.prompt_tokens,r.cached_tokens)],
      [tr('Processed prompt tokens','实际处理输入'),integer(r.processed_tokens)],
      [tr('Cache action','缓存处理'),label(r.cache_action)],
      [tr('Context demand','上下文需求'),integer(r.context_demand)],
      [tr('Requested budget left (est.)','请求余量估算'),integer(r.remaining_tokens)],
      [tr('Observed slot capacity','实测槽位容量'),integer(r.observed?.slot_context)],
      [tr('Observed occupied tokens','观测占用 token'),integer(r.context_used)],
      [tr('Slot headroom from observed occupancy','由观测占用推算的槽位余量'),integer(
        finite(r.observed?.slot_context) && finite(r.context_used) && r.context_used<=r.observed.slot_context
          ? r.observed.slot_context-r.context_used : null)],
      [tr('Generated output','最终输出'),integer(r.decoded)],
      [tr('Proposed','提出'),integer(d?.generated)],[tr('Accepted','采纳'),integer(d?.accepted)],
      [tr('Rejected','拒绝'),integer(d?.rejected)],
      [tr('Rejection rate','拒绝率'),rate(d?.rejectionPct)],
      [tr('Contribution','贡献率'),rate(d?.contributionPct)],
      [tr('Draft attempts','草稿尝试次数'),integer(d?.attempts)],
      [tr('Sequences proposed / accepted','提出 / 采纳序列'),keyPair(d?.generated_sequences,d?.accepted_sequences)],
      [tr('Verification steps','验证轮次'),integer(d?.verification_steps)],
      [tr('Accepted per verification','每次验证采纳数'),num(d?.mean_accepted_length,2)],
      [tr('Accepted per second','每秒采纳数'),d && r.wall_ms>0 ? num(1000*d.accepted/r.wall_ms) : NA]
    ])}
    ${note(d?.generated===0 ? tr('Zero proposals. The acceptance rate is undefined.','没有提出草稿，采纳率无定义。') :
      tr('Acceptance and rejection use the number proposed. Contribution needs proof that accepted tokens reached the output.',
        '采纳率和拒绝率均以提出数为分母。贡献率仅在能确认采纳 token 进入最终输出时计算。'))}
    ${r.src==='test' && note(tr('HUD flight energy extrapolates recent sensor readings to each boundary. It may include concurrent work.','试飞能耗按近期传感器读数外推至请求起止边界，可能包含并发工作。'))}
    ${timeline([r])}
    ${!r.src && html`<h3>${label('quality')}</h3>${validation(r.quality)}
      ${typeof r.output==='string' && html`<details class="raw"><summary>${tr('Saved output','保存的输出')}</summary><pre>${r.output}</pre></details>`}
      <h3>${tr('Memory & energy','内存与能耗')}</h3>
      ${kv([[label('peak_memory_mib'),memory(r.peak_memory_mib)],[tr('Runner samples','进程内存采样次数'),integer(r.runner_samples)],[tr('Device memory peak','设备内存峰值'),memory(r.peak_gpu_mib)],
        [tr('GPU SM clock · retained range','GPU SM 频率 · 留存读数范围'),clock?integer(clock.low)+'–'+integer(clock.high)+' MHz':NA],
        [tr('First sample before text','首段文字前的首次采样'),clock?.first?integer(clock.first.clock_mhz)+' MHz · +'+time(clock.first.ms):NA],
        [tr('Allocated KV','已分配 KV'),memory(r.kv_mib)],[tr('Total energy','可用通道能耗'),fmt(r.energy_j,' J')],
        [tr('Sensor','传感器'),r.energy_source],[tr('CPU / GPU usage','CPU / GPU 使用率'),rate(r.cpu_pct)+' / '+rate(r.gpu_pct)]])}`}
    ${rawBlock(source)}`;
}

function paged(records,state,columns,render,title) {
  const size=50;
  const pages=Math.max(1,Math.ceil(records.length/size)),page=Math.max(0,Math.min(state.recordPage??0,pages-1));
  return panel(title,table(columns,records.slice(page*size,(page+1)*size).map(render),title),
    tr('Select a request to inspect its original measurements.','选择请求查看其原始测量值。'),
    pages>1?html`<button data-act="record-page" data-id="${page-1}" ${page?'':'disabled'}>${tr('Previous','上一页')}</button>
      ${page+1} / ${pages}<button data-act="record-page" data-id="${page+1}" ${page<pages-1?'':'disabled'}>${tr('Next','下一页')}</button>`:'');
}
export function requests({study:s,state,paginate=listPages().paginate}) {
  const options=s.records.map((r,i)=>[r.id,identity(r,i)]);
  const a=s.records.find(r=>r.id===state.timeA) ?? s.records[0];
  if (!a) return empty(NA,tr('No requests match these filters.','没有匹配筛选条件的请求。'));
  const pair=s.byPair.get(String(a.pair));
  const b=state.timeB===''?null:s.records.find(r=>r.id===state.timeB && r!==a) ??
    (pair && s.byId.get(a.arm==='on'?pair.off_id:pair.on_id)) ?? s.records.find(r=>r!==a);
  const timelineControls=html`<div class="timeline-picker">
    <label>1 ${select('timeA',options,a.id,tr('First request','请求一'))}</label>
    <label>2 ${select('timeB',[['',tr('Single request','仅单条请求')],...options.filter(([id])=>id!==a.id)],b?.id ?? '',tr('Second request','请求二'))}</label></div>`;
  return html`${timelineControls}
    ${timeline(b?[a,b]:[a],state.timeZoom)}
    ${paged(s.records,state,[tr('Request','请求'),label('workload'),label('model'),label('ctx'),label('round'),
      tr('Arm','组别'),label('status'),label('verified'),tr('Input / output','输入 / 输出'),label('ttft_ms'),label('decode_tps'),
      label('wall_ms'),tr('Accepted / proposed','采纳 / 提出'),label('acceptance_pct'),tr('Paired speedup','配对加速比'),label('source')],
      r=>[recButton(r,date(r.started_ms,true)),label(r.workload),r.model,integer(r.ctx),r.round,badge(r),flag(r.status),bool(r.verified),
        keyPair(r.prompt_tokens,r.decoded),time(r.ttft_ms),tps(r.decode_tps),time(r.wall_ms),keyPair(drafts(r)?.accepted,drafts(r)?.generated),
        rate(drafts(r)?.acceptancePct),r.arm==='on' && s.byPair.has(String(r.pair)) ? button('pair',ratio(s.byPair.get(String(r.pair)).speedup),r.pair,'','link') : NA,
        label(r.drafts?.source)],tr('Recorded requests','请求记录'))}
    ${panel(tr('Group distributions','分组统计'),paginate(s.groups,rows=>rows.map(g=>html`<details class="group-row">
      <summary>${g.model} · ${label(g.workload)} · ${g.ctx} ctx · ${label(g.arm)} · n = ${integer(g.total)}</summary>
      ${distribution([[label('wall_ms'),g.wall_ms,time],[label('ttft_ms'),g.ttft_ms,time],
        [label('decode_tps'),g.decode_tps,tps],[tr('Prefill','提示处理'),g.prefill_tps,tps]])}
      ${button('group-stats',tr('Inspect group','查看分组详情'),g.first_id,'next','link')}</details>`),tr('Group distributions','分组统计'),16))}
  `;
}

export function quality({study:s,state}) {
  const records=s.records.filter(r=>r.status==='ok'),checked=records.filter(r=>typeof r.quality?.passed==='boolean');
  const paired=s.pairs.filter(p=>typeof p.same_text==='boolean'),constraints=records.filter(r=>typeof r.quality?.constraints_met==='boolean');
  return html`
    ${stats([[tr('Completed','已完成'),integer(records.length)],
      [tr('Validator passes','通过校验'),evaluated(checked.filter(r=>r.quality.passed).length,checked.length)],
      [tr('Constraints met','满足显式约束'),evaluated(constraints.filter(r=>r.quality.constraints_met).length,constraints.length)],
      [tr('Identical pairs','文本相同的配对'),evaluated(paired.filter(p=>p.same_text).length,paired.length)]])}
    ${note(tr('Identical text measures repeatability. Different answers may both be correct. Unchecked semantic quality stays N/A. Open a request for its validator and raw counters.',
      '逐字相同只能反映一致性。不同答案可能都正确。无法验证的语义质量显示 N/A。打开请求可查看校验方法与原始计数。'))}
    ${paged(records,state,[tr('Request','请求'),label('model'),tr('Arm','组别'),tr('Validator','校验结果'),tr('Constraints','约束'),
      tr('Exact','完全一致'),tr('Chars','字符数'),tr('Bytes','字节数'),tr('Edit distance','编辑距离'),'CER',
      tr('Unexpected edits','意外修改数'),tr('Repetition','重复率'),tr('Similarity','参考相似度')],
      r=>[recButton(r,label(r.workload)+' · '+r.round),r.model,badge(r),passed(r.quality?.passed),passed(r.quality?.constraints_met),
        bool(r.quality?.exact),integer(r.quality?.chars),integer(r.quality?.bytes),integer(r.quality?.edit_distance),rate(r.quality?.cer_pct),
        integer(oldAlignment(r.quality)?null:r.quality?.unexpected_edits),rate(r.quality?.repetition_pct),rate(r.quality?.similarity_pct)],tr('Validation by task','逐任务校验'))}
    ${panel(tr('What the checks establish','校验范围与限制'),kv([
      [tr('Copy and edit','复制与改写'),tr('Unicode edit distance against the reference. CER divides by reference length. Other edits are checked against the intended changes.',
        '以 Unicode 字符为单位计算到参考文本的编辑距离。CER 为编辑距离除以参考长度。额外修改按预期改动核对。')],
      ['JSON',tr('Parsing, distinct keys, the bundled example schema, target value and preserved fields.','检查可解析性、重复键、内置示例结构、目标值和非目标字段。')],
      [tr('Code','代码'),tr('Only the supported integer expression subset is parsed and evaluated on fixed vectors. No generated program runs on the host.',
        '仅解析支持的整数表达式子集，在固定输入上验证行为。不会在本机运行生成的程序。')],
      [tr('Writing and translation','写作与翻译'),tr('Length, specified phrases and repeated four-character windows. Text similarity cannot verify meaning or factual accuracy.',
        '核对长度、指定短语和重复的四字符片段。文本相似度无法验证语义与事实准确性。')]]))}
    ${panel(tr('Reference material','参考材料'),s.tasks.filter(t=>s.records.some(r=>r.workload===t.id)).map(t=>
      html`<details class="raw"><summary>${label(t.id)}</summary><pre>${t.prompt}</pre>
        ${t.expected != null && rawBlock(t.expected,tr('Expected result','预期输出'))}${t.reference != null && rawBlock(t.reference,tr('Reference','参考答案'))}</details>`))}
  `;
}

export function live({telemetry,state}) {
  const current=telemetry(),{requests,tasks}=liveRows(current);
  state.liveRows=[...requests,...tasks];
  const title=tr('Requests from the HUD','座舱请求记录');
  const runnerLabel=tr('Recent runner tasks','近期运行器任务');
  const link=(r,i,text)=>button('live-detail',text,i,'','link');
  return html`
    ${note(current.lost?tr('Connection interrupted. Readings may be stale.','连接中断，读数可能已过期。'):
      tr('The HUD and raw runner logs are shown separately. One request may appear in both tables. Unpaired requests have no speedup.',
        '此处分别展示座舱记录与原始运行器任务。同一请求可能出现两次。未配对请求无法测量加速比。'),current.lost?'warning':'')}
    ${panel(title,requests.length?table([tr('Time','时间'),label('source'),label('model'),tr('Runner port','端口'),
      tr('Task / slot','任务 / 槽位'),tr('Output','输出'),label('ttft_ms'),label('decode_tps'),
      tr('Accepted / proposed','采纳 / 提出'),label('acceptance_pct'),tr('Attribution','归属')],
      requests.map((r,i)=>[link(r,i,date(r.start,true)),label(r.src),r.model,r.port,
        keyPair(r.drafts?.task_id ?? r.taskId,r.drafts?.slot_id),integer(r.decoded),finite(r.ttft)?time(r.ttft*1000):NA,tps(r.tgRate),
        keyPair(drafts(r)?.accepted,drafts(r)?.generated),rate(drafts(r)?.acceptancePct),label(r.drafts?.status)]),title):
      empty(NA,tr('Run Test Flight or open a recording containing requests.','运行试飞，或打开包含请求记录的录制。')),current.snap?.t?date(current.snap.t):'',
      button('refresh-live',tr('Refresh','刷新'),'','reset'))}
    ${panel(runnerLabel,tasks.length?table([tr('Port · task','端口 · 任务'),'PID',tr('Slot','槽位'),tr('Output','输出'),
      tr('Decode time','解码耗时'),tr('Accepted / proposed','采纳 / 提出'),label('acceptance_pct'),label('status'),label('source')],
      tasks.map((r,i)=>[link(r,i+requests.length,r.port+' · '+r.taskId),r.pid,r.slotId,integer(r.tgTokens),time(r.tgMs),
        keyPair(drafts(r)?.accepted,drafts(r)?.generated),rate(drafts(r)?.acceptancePct),label(r.drafts?.status),label(r.drafts?.source)]),runnerLabel):
      empty(NA,tr('No recent task records on the current runner. Older recordings may omit this data.','当前运行器没有近期任务数据。旧版录制可能没有这些记录。')),
      tr('Port, task and slot come from attributed runner logs. Select the identifier to inspect the underlying record.',
        '端口、任务和槽位来自已归属的运行器日志。选择标识可查看原始记录。'),
      state.localBackend && html`<span class="actions">
        ${button('task-export',tr('Task history · JSON','任务历史 · JSON'),'json','download','quiet')}
        ${button('task-export',tr('Task history · CSV','任务历史 · CSV'),'csv','download','quiet')}
      </span>`)}
  `;
}
