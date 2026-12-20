// Tiny, dependency-free rendering primitives. Every dynamic value, including
// model names, output, filenames and imported notes, is escaped by default.
export const NA = 'N/A';
class Markup {
  constructor(s) { this.text = s; }
  toString() { return this.text; }
}
const entities = {'&':'&amp;','<':'&lt;','>':'&gt;','"':'&quot;',"'":'&#39;'};
function escape(value) {
  if (value == null || value === false) return '';
  if (value instanceof Markup) return value.text;
  if (Array.isArray(value)) return value.map(escape).join('');
  return String(value).replace(/[<>&"']/g, c=>entities[c]);
}
export function html(strings,...values) {
  return new Markup(strings.reduce((s,part,i) => s+part+escape(values[i]),''));
}
let language = 'en';
let seconds = false;
export function preferences(lang, showSeconds) {
  language = lang === 'zh' ? 'zh' : 'en';
  seconds = !!showSeconds;
}
export const tr = (en,zh) => language === 'zh' ? zh : en;
export const local = text => typeof text === 'string' ? text : (text?.[language] ?? text?.en ?? NA);
export const unit = () => seconds ? 's' : 'ms';
export const msValue = n => Number.isFinite(n) ? n/(seconds?1000:1) : null;
const formats = new Map();
export function num(n,digits=1) {
  if (!Number.isFinite(n)) return NA;
  const key = language+digits;
  if (!formats.has(key)) formats.set(key,new Intl.NumberFormat(tr('en-US','zh-CN'),{maximumFractionDigits:digits}));
  return formats.get(key).format(n);
}
export const fmt = (n, suffix='',digits=1) => Number.isFinite(n) ? num(n,digits)+suffix : NA;
export const integer = n => num(n,0);
// Preserve meaningful boundaries. A small measured duration must not appear
// to be zero and near-perfect acceptance must remain distinct from 100%.
function precise(value,suffix,digits,boundaries) {
  if (!Number.isFinite(value)) return NA;
  const gap=Math.min(...boundaries.map(limit=>Math.abs(limit-value)));
  if (gap>0 && gap<10**(-digits)) digits=Math.min(9,Math.ceil(-Math.log10(gap)));
  return fmt(value,suffix,digits);
}
export const rate = n => precise(n,'%',2,[0,100]);
export const ratio = n => precise(n,'×',2,[0,1]);
export const time = n => precise(msValue(n),' '+unit(),seconds ? 3 : 1,[0]);
export const signed = (n,format=time) => (n>0 ? '+' : '')+format(n);
export const memory = n => fmt(n,' MiB');
export const tps = n => fmt(n,' tok/s');
export const bool = n => typeof n === 'boolean' ? (n ? tr('Yes','是') : tr('No','否')) : NA;
export const passed = n => typeof n === 'boolean' ? (n ? tr('Pass','通过') : tr('Fail','未通过')) : NA;
export const date = (n,short=false) => {
  if (n == null || !Number.isFinite(new Date(n).getTime())) return NA;
  const d = new Date(n);
  return short ? d.toLocaleTimeString(tr('en-GB','zh-CN'),{hour12:false})
    : d.toLocaleString(tr('en-GB','zh-CN'), {dateStyle:'medium',timeStyle:'medium',hour12:false});
};
export const spanTime = n => {
  if (!Number.isFinite(n) || n < 0) return NA;
  const s = Math.ceil(n);
  return [Math.floor(s/3600),Math.floor(s/60)%60,s%60].map(x=>String(x).padStart(2,'0')).join(':');
};
export const speedClass = n => !Number.isFinite(n) || n===1 ? '' : n>1 ? 'positive' : 'negative';
export const signClass = n => !Number.isFinite(n) || n===0 ? '' : n>0 ? 'positive' : 'negative';

const text = {
  speculation:['Speculation','投机解码'], new:['New experiment','新建实验'], history:['Experiments','实验管理'],
  quality:['Output quality','输出质量'], requests:['Requests & timeline','请求与时间线'], models:['Models','模型对比'],
  context:['Context & KV','上下文与 KV'], energy:['Energy','能耗与能效'], stress:['Stability','持续性能'],
  diagnostics:['Diagnostics','性能诊断'], tune:['Auto-tuning','自动调优'], regression:['Regression','回归检测'],
  live:['HUD telemetry','座舱遥测'], advisor:['Advisor','投机建议'], drafts:['Draft analysis','草稿分析'],
  ab:['Speculative A/B','投机解码 A/B'],compare:['Model comparison','模型对比'],off:['A · Baseline','A · 基线'],on:['B · Speculative','B · 投机'],
  copy:['Exact copy','原文复制'],edit:['Minor edit','单值修改'],correction:['Text correction','文字纠错'],code:['Code refactor','代码重构'],
  json:['JSON edit','JSON 修改'],markdown:['Markdown edit','Markdown 修改'],summary:['Summary','摘要'],
  translation:['Translation','翻译'],science:['Scientific writing','科学写作'],free:['Free generation','自由生成'],
  queued:['Queued','排队中'],running:['Running','运行中'],paused:['Paused','已暂停'],cancelled:['Cancelled','已取消'],
  completed:['Completed','已完成'],failed:['Failed','失败'],interrupted:['Interrupted','已中断'],stopped:['Stopped','已停止'],
  imported:['Imported','已导入'],ok:['Complete','完成'],error:['Error','出错'],length:['Output limit','输出达上限'],
  checking:['Checking resources','检测资源'],measuring:['Measuring','测量中'],sustained:['Sustained test','持续测试中'],
  partial:['Partial','不完整'],searching:['Searching','搜索中'],validating:['Validating','复测中'],
  baseline:['Baseline','基准'],unverified_import:['Imported measurements','导入的测量记录'],
  stop:['Finished','已结束'],pending:['Pending','等待中'],measured:['Measured','实测'],unavailable:['Unavailable','不可用'],
  ambiguous:['Ambiguous attribution','归属不明'],invalid:['Invalid counters','计数无效'],truncated:['Truncated','已截断'],
  observed:['Observed','直接观测'], inferred:['Inferred','推断'],clear:['No signal','未见异常'],
  high:['High','高'],medium:['Medium','中'],low:['Low','低'],none:['None','无'],
  throughput:['Maximum throughput','最大化吞吐量'],latency:['Minimum latency','最小化延迟'],ttft:['Fastest first token','最快首 token'],
  memory:['Minimum memory','最低内存'],balanced:['Balanced performance','平衡性能'],
  search:['Search','搜索'],validation:['Validation','独立复测'],default:['Default','默认'],warmup:['Warming up','预热中'],
  warm:['Prime prompt','预填充相同提示'],cold:['No priming','不主动预填充'],loading:['Loading model','加载模型'],
  primed:['Prompt primed','已预填充提示'],cache_prompt_false:['Prompt caching disabled','已禁用提示缓存'],
  task_checks:['Task checks passed','任务校验通过'],constraints_and_consistency:['Constraints and consistency','约束与一致性'],
  unconfirmed:['Unconfirmed','未确认'],legacy:['Legacy timing · unverified','旧版计时 · 未验证'],
  pause:['Pause','暂停'],resume:['Resume','继续'],cancel:['Cancel','取消'],retry:['Retry','重试'],
  beneficial:['Faster with speculation','启用后更快'],slower:['Slower with speculation','启用后更慢'],
  no_improvement:['No measurable gain','未测得收益'],no_candidates:['No proposals','无候选'],
  insufficient:['Too few samples','样本不足'],inconclusive:['Inconclusive','尚无定论'],
  recommended:['Recommended','建议开启'],not_recommended:['Not recommended','不建议开启'],
  insufficient_evidence:['Insufficient evidence','证据不足'],backend_unsupported:['Backend unsupported','后端不支持'],
  too_few_pairs:['Too few pairs','配对不足'],length_changed:['Output lengths differ','输出长度不同'],
  output_changed:['Text differs','文本不同'],quality_failed:['Constraint failed','未满足约束'],
  output_capped:['Output limit reached','已达输出上限'],
  direct:['Direct counter','直接计数'],exclusive:['Exclusive interval','独占区间'],correlated:['Matched task','匹配任务'],
  task_log:['Task log','任务日志'],response:['Backend response','后端响应'],metrics_delta:['Metrics delta','指标差值'],
  strict_copy:['Plain-text copy','纯文本复制'],strict_edit:['Plain-text edit','纯文本修改'],
  strict_code:['Refactor · require signature','代码重构 · 明确函数签名'],
  batch_zero:['Verified zero across the whole batch','整批已核验为零'],
  counter_disagreement:['Sources report different counts','不同来源的计数不一致'],
  concurrent_requests:['Cannot assign concurrent requests to slots','并发请求与槽位无法对应'],
  accepted_exceeds_generated:['Accepted count exceeds proposed count','采纳数超过提出数'],
  cancelled_task:['Task cancelled','任务已取消'],unscoped_cancellation:['Unidentified cancellation','无法定位取消的任务'],
  incomplete_batch:['Batch did not finish','批次未完成'],incomplete_log:['Incomplete log','日志不完整'],
  interval_too_large:['Log window over limit','日志区间超限'],line_too_large:['Log line over limit','日志行超限'],
  invalid_cancel_id:['Invalid cancellation ID','取消编号无效'],invalid_counter_delta:['Invalid counter delta','计数器差分无效'],
  invalid_response_counters:['Invalid counters in response','响应中的计数无效'],invalid_sequence_counters:['Invalid sequence counts','序列计数无效'],
  invalid_task_report:['Invalid task report','任务报告无效'],invalid_saved_counters:['Invalid archived counters','归档计数无效'],
  keep_alive:['Model residency','模型驻留'],load_mode:['Weight loading mode','权重加载方式'],
  malformed_metrics:['Malformed metrics','指标格式异常'],metrics_too_large:['Metrics over limit','指标数据超限'],
  missing_slot_identity:['Missing slot identity','缺少槽位标识'],multiple_evaluations:['Several evaluations','多次评估'],
  multiple_releases:['Slot released repeatedly','槽位重复释放'],multiple_statistics_reports:['Multiple statistics reports','出现多份统计报告'],
  multiple_task_reports:['Multiple reports for one task','同一任务多份报告'],multiple_tasks:['Overlapping tasks','任务重叠'],
  no_completed_generation:['No completed generation','没有已完成的生成'],no_metrics_counters:['No metrics counters','缺少指标计数器'],
  no_statistics:['No runner statistics','缺少运行器统计'],nonexclusive_or_reset:['Overlap or counter reset','区间重叠或计数器重置'],
  output_count_mismatch:['Output count mismatch','输出计数不一致'],reused_slot:['Slot already reused','槽位已复用'],
  reused_task_id:['Task ID reused','任务编号被复用'],rotated_or_partial_log:['Log rotation or partial record','日志轮转或记录不完整'],
  runner_restart:['Runner restarted','运行器重启'],runner_state:['Runner state changed','运行器状态变化'],
  sampling:['Sampling settings','采样设置'],slot_identity:['Slot assignment','槽位归属'],slot_reuse:['Slot reuse','槽位复用'],
  statistics_too_large:['Statistics over limit','统计数据超限'],task_id_mismatch:['Task ID mismatch','任务编号不一致'],
  unknown_runner:['Unknown runner','运行器未知'],unscoped_task:['Task has no owner','任务归属未知'],
  eos:['End of sequence','序列结束'],limit:['Output cap','输出上限'],no_task_history:['No recorded tasks','缺少任务历史'],
  statistics_delta:['Statistics delta','统计差值'],no_task_report:['No task report','缺少任务报告'],
  no_response_counters:['Response omitted counters','响应无计数'],counter_reset:['Counter reset','计数器重置'],
  incomplete_lifecycle:['Incomplete task lifecycle','任务生命周期不完整'],rotated_log:['Log rotated','日志已轮转'],
  runner_busy:['Runner busy','运行器忙碌'],log_unreadable:['Log unreadable','日志不可读'],
  reuse_measured:['Observed reuse','实测复用'],erase:['Erase','清除'],erased:['Cleared','已清除'],warm_repeat:['Warm repeat','预热后重复'],
  incomplete_response:['Incomplete response','响应不完整'],cancelled_request:['Cancelled request','已取消请求'],
  no_matching_log:['No matching log','未找到匹配日志'],multiple_runners:['Multiple runners','多个运行器'],
  runner_changed:['Runner changed','运行器变化'],slot_mismatch:['Slot mismatch','槽位不匹配'],
  overlapping_requests:['Overlapping requests','并发请求重叠'],inconsistent_steps:['Inconsistent step counts','验证步数不一致'],
  missing_draft:['Missing draft counters','草稿计数缺失'],cache_changed:['Cache state differs','缓存状态不同'],
  zero_candidates:['No proposals','无候选'],unverified:['Backend unverified','后端未验证'],
  missing_length:['Unknown output length','输出长度未知'],unknown_cache:['Unknown cache state','缓存状态未知'],
  duplicate_arm:['Duplicate arm','重复实验组'],unpaired:['Unpaired','未配对'],config_mismatch:['Settings differ','配置不一致'],
  invalid_timing:['Invalid timing','计时无效'],missing_identity:['Incomplete identity','识别信息不足'],
  comparable:['Comparable','条件可比'],no_samples:['No samples','无样本'],hardware_mismatch:['Different hardware','硬件不一致'],
  incomplete:['Incomplete experiment','实验未完成或测量不完整'],incomplete_study:['Incomplete experiment','实验未完成或测量不完整'],
  workload_mismatch:['Different workloads','工作负载不同'],multiple_changes:['Multiple changes','多项配置发生变化'],
  improvement:['Improvement','改善'],stable:['Stable','稳定'],regressed:['Performance declined','性能下降'],
  decode_tps:['Decode','解码'],ttft_ms:['TTFT','首 token 延迟'],wall_ms:['Wall time','端到端耗时'],
  peak_memory_mib:['Peak runner memory','进程内存峰值'],energy_j:['Energy','能耗'],acceptance_pct:['Acceptance','采纳率'],
  consistent_pct:['Consistency','一致性'],error_pct:['Error rate','错误率'],stream:['Streaming','响应流'],
  model:['Model','模型'],workload:['Workload','任务'],ctx:['Context','上下文'],max_tokens:['Output cap','输出上限'],
  warmups:['Warmups','预热次数'],parallel:['Concurrency','并发数'],batch:['Batch size','批大小'],threads:['CPU threads','CPU 线程'],gpu_layers:['GPU layers','GPU 层数'],
  flash:['Flash Attention','Flash Attention'],kv:['KV precision','KV 精度'],cache:['Prompt cache','提示缓存'],
  keep_alive_s:['Keep alive (s)','驻留时长（秒）'],ngram_n:['N-gram match length','N-gram 匹配长度'],
  ngram_m:['Max draft length','草稿长度上限'],ngram_hits:['Minimum matches','最低匹配次数'],
  speculative:['Speculative decoding','投机解码'],seed:['Seed','随机种子'],temperature:['Temperature','温度'],
  quantization:['Quantization','量化'],architecture:['Architecture','架构'],verified:['Verified','已验证'],
  hud_version:['HUD version','HUD 版本'],ollama_version:['Ollama version','Ollama 版本'],backend_version:['Backend version','后端版本'],
  digest:['Model digest','模型摘要'],source:['Source','来源'],status:['Status','状态'],round:['Round','轮次'],
  test:['Test flight','试飞'],runner:['Runner observation','运行器观测'],task:['Runner task','运行器任务'],
};
export function label(id) {
  if (!id) return NA;
  if (typeof id==='string' && id.includes('+') && id.split('+').every(k=>Object.hasOwn(text,k))) return id.split('+').map(label).join(' + ');
  if (/^mutate_\d+$/.test(id)) return tr('Edit ','修改 ')+String(id).slice(7)+'%';
  if (/^plain_\d+$/.test(id)) return tr('Plain text · edit ','纯文本 · 修改 ')+String(id).slice(6)+'%';
  if (/^prefix_\d+$/.test(id)) return tr('JSON · ','JSON · ')+String(id).slice(7)+tr(' prior rows',' 行前文');
  return Object.hasOwn(text,id) ? tr(...text[id]) : String(id);
}
export const flag = value => html`<span class="flag ${['completed','ok','verified','beneficial','recommended','improvement','measured'].includes(value) ? 'positive' :
  ['failed','error','stopped','slower','not_recommended','regression','invalid'].includes(value) ? 'negative' : ''}">${label(value==='regression'?'regressed':value)}</span>`;
export const warnings = values => Array.isArray(values) && values.length ? values.map(label).join(' · ') : '';
export const code = value => html`<code>${JSON.stringify(value,null,2)}</code>`;
export function rawBlock(value,title=tr('Raw record','原始记录')) {
  return html`<details class="raw"><summary>${title}</summary><pre>${code(value)}</pre></details>`;
}

const paths = {
  hud:'M4 12h5m6 0h5M12 4v5m0 6v5M5 12a7 7 0 1 0 14 0a7 7 0 1 0-14 0',
  speculation:'M3 3v18h18 M6 16l5-7 4 3 6-8 M17 4h4v4',
  drafts:'M4 3v18m4-2V9m4 10V4m4 15v-7m4 7v-4',
  requests:'M3 4v16M7 6h8m-5 6h11m-8 6h5',
  models:'M4 6l8-4 8 4-8 4-8-4zm0 6 8 4 8-4m-16 6 8 4 8-4',
  context:'M5 5h14v14H5V5zm4 4h6v6H9V9zM9 2v3m6-3v3M9 19v3m6-3v3M2 9h3m-3 6h3M19 9h3m-3 6h3',
  energy:'M13 2 4 14h7l-1 8 10-12h-8z', stress:'M2 12h5l3-9 4 17 3-8h5',
  diagnostics:'M12 2 3 6v6q1 7 9 10 8-3 9-10V6zM8 12h8m-4-4v8',
  quality:'M3 5h13M3 11h9M3 17h6m3 0 3 3 7-9',
  advisor:'M4 12a8 8 0 1 0 16 0 8 8 0 1 0-16 0m4 4 3-6 5-2-2 5z',
  history:'M3 10a9 9 0 1 1 3 9M3 4v6h6m3-4v6l4 2',
  regression:'M3 6h9m-4-4 4 4-4 4m13 8h-9m4-4-4 4 4 4m-12-3v6m16-18v6',
  tune:'M3 6h4m4 0h10M3 18h10m4 0h4M7 3h4v6H7zM13 15h4v6h-4z',
  live:'M2 4h20v13H2zM7 21h10m-5-4v4M5 11h3l2-4 3 7 2-3h4',
  new:'M12 4v16M4 12h16', close:'M5 5l14 14M5 19 19 5',back:'M12 5l-7 7 7 7m-7-7h15',
  download:'M12 2v13m-5-5 5 5 5-5M4 15v6h16v-6', info:'M12 11v6m0-10v.2M3 12a9 9 0 1 0 18 0 9 9 0 1 0-18 0',
  expand:'M3 9V3h6m6 0h6v6m0 6v6h-6m-6 0H3v-6', reset:'M3 11a9 9 0 1 1 3 8M3 5v6h6',
  minus:'M4 12h16',star:'M12 2l3 6 7 1-5 5 1 7-6-3-6 3 1-7-5-5 7-1z',
  run:'M6 3v18l14-9z',next:'M8 5l7 7-7 7'
};
export const icon = name => html`<svg aria-hidden="true" class="icon" viewBox="0 0 24 24"><path d="${paths[name]}"/></svg>`;
export const button = (act,title,id='',glyph='',cls='') => html`<button class="${cls}" type="button" data-act="${act}" data-id="${id}">${glyph && icon(glyph)}${title}</button>`;
export const tool = (act,title,glyph,id='') => html`<button type="button" class="tool" data-act="${act}" data-id="${id}" aria-label="${title}" title="${title}">${icon(glyph)}</button>`;
export const field = (title,control,tip) => html`<label class="field"><span>${title}</span>${control}${tip && html`<small>${tip}</small>`}</label>`;
export const options = (items,selected) => items.map(([value,title]) =>
  html`<option value="${value}" ${String(value)===String(selected) ? 'selected' : ''}>${title}</option>`);
export const select = (key,items,selected,name) => html`<select data-key="${key}" aria-label="${name ?? label(key)}">${options(items,selected)}</select>`;
export const panel = (title,body,sub='',actions='',cls='') => html`<section class="panel ${cls}">
  <header class="panel-head"><div><h2>${title}</h2>${sub && html`<p>${sub}</p>`}</div>${actions && html`<div class="tools">${actions}</div>`}</header>${body}</section>`;
export const empty = (title,message,action) => html`<div class="empty"><strong>${title}</strong><p>${message}</p>${action}</div>`;
export const note = (text,kind='') => html`<p class="note ${kind}">${text}</p>`;
export const kv = entries => html`<dl class="kv">${entries.map(([k,v]) => html`<div><dt>${k}</dt><dd>${v ?? NA}</dd></div>`)}</dl>`;
export const stats = entries => html`<dl class="stats">${entries.map(([k,v,sub,cls,tip]) =>
  html`<div class="stat" title="${tip ?? ''}"><dt>${k}</dt><dd class="${cls ?? ''}">${v}</dd>
    ${sub != null && html`<small>${sub}</small>`}</div>`)}</dl>`;
export function table(headers,rows,caption,cls='') {
  if (!rows.length) return empty(NA,tr('No matching records.','没有匹配的记录。'));
  return html`<div class="scroll ${cls}" tabindex="0" role="region" aria-label="${caption}">
    <table aria-label="${caption}"><thead><tr>${headers.map(h=>html`<th scope="col">${h}</th>`)}</tr></thead>
    <tbody>${rows.map(row=>html`<tr>${row.map((v,i)=>i ? html`<td>${v ?? NA}</td>` : html`<th scope="row">${v ?? NA}</th>`)}</tr>`)}</tbody>
  </table></div>`;
}

// Bound expensive row templates as well as the mounted DOM. Each list owns
// an independent page. Paging never rebuilds the surrounding analytical plots.
export function listPages() {
  const sections=[];
  function draw(id,index) {
    const {rows,render,caption,size}=sections[id];
    const n=Math.ceil(rows.length/size);
    const page=Number.isInteger(index) ? Math.min(n-1,Math.max(0,index)) : 0;
    const start=page*size,end=Math.min(start+size,rows.length);
    return html`<div class="page-controls">
      <span aria-live="polite">${integer(start+1)}–${integer(end)} / ${integer(rows.length)}</span>
      <button data-act="list-page" type="button" data-id="${page-1}" ${page>0?'':'disabled'}>${tr('Previous','上一页')}</button>
      <label>${tr('Page','页码')} <input type="number" data-key="list-page" min="1" max="${n}" value="${page+1}"
        aria-label="${caption} · ${tr('Page','页码')}"> / ${n}</label>
      <button data-act="list-page" type="button" data-id="${page+1}" ${page+1<n?'':'disabled'}>${tr('Next','下一页')}</button>
    </div>${render(rows.slice(start,end))}`;
  }
  function paginate(rows,render,caption,size=40) {
    if (rows.length<=size) return render(rows);
    const id=sections.push({rows,render,caption,size})-1;
    return html`<div data-section="${id}">${draw(id,0)}</div>`;
  }
  return {paginate,draw};
}
