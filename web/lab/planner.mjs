// The backend recomputes every decision from the source journal. A plan is
// separate from chart filters and never becomes a launch request by itself.
import {html,tr,local,label,integer,time,signed,signClass,button,field,options,panel,note,kv,table,NA} from './ui.mjs';
import {comparable,list} from './data.mjs';

export const plannable = raw => raw?.mode==='ab' && raw.source_format!=='perf_spec_v0.4' && comparable(raw);

export function planOptions(fields) {
  const result={requests:Number(fields.requests),start:fields.start};
  for (const key of ['ttft_ms','wall_ms']) {
    if (!fields[key]) continue;
    const ms=Number(fields[key]);
    if (!(ms>0 && ms<=86400000)) throw Error(tr('Enter a positive time up to 86,400,000 ms.','请输入大于 0 且不超过 86,400,000 毫秒的时长。'));
    result[key]=ms;
  }
  return result;
}

const decision = key => key==='on' ? tr('Enable','建议开启') : key==='off' ? tr('Keep off','建议关闭') : tr('Retest','需要复测');
const passed = arm => arm?.total>0 ? integer(arm.passed)+'/'+integer(arm.total) : NA;
const title = () => tr('Batch planner','批次规划');

function results(plan,paginate) {
  const groups=list(plan.groups);
  if (!groups.length) return note(tr('No comparable workloads in this study.','此实验没有可比较的任务。'));
  // Keep the original indices so paging and sorting never change which
  // configuration the detail dialog reviews.
  const buckets=['on','off','retest'].map(key=>({key,indices:groups.flatMap((g,i)=>g.decision===key?[i]:[])}));
  const ordered=buckets.flatMap(b=>b.indices);
  const summary=buckets.map(b=>decision(b.key)+' '+integer(b.indices.length)).join(' · ');
  const metrics=[tr('Net saved','预计净节省'),tr('Min. · median / worst','回本条数 · 中位 / 保守'),tr('Pass · OFF / ON','达标 · 关 / 开')];
  const cell=(i,value)=>html`<small class="plan-metric" aria-hidden="true">${metrics[i]}</small>${value}`;
  return html`
    <div class="toolbar-row"><h3 role="status">${summary}</h3>
      ${button('save-plan',tr('Save plan','下载规划'),'','download')}</div>
    ${paginate(ordered,indices=>table([
      label('workload'),tr('Decision & reason','建议与依据'),...metrics,tr('Next step','下一步')
    ],indices.map(i=>{
      const g=groups[i];
      return [html`<strong>${label(g.workload)}</strong><small>${g.model} · ${integer(g.ctx)} ctx</small>`,
        html`<b class="${g.decision==='on'?'positive':g.decision==='retest'?'caution':'accent'}">${decision(g.decision)}</b>
          <p>${local(g.reason)}</p>`,
        cell(0,html`<span class="${signClass(g.net_saved_ms)}">${signed(g.net_saved_ms)}</span>`),
        cell(1,html`${integer(g.break_even_requests)} / ${integer(g.conservative_requests)}`),
        cell(2,html`${passed(g.off)} · ${passed(g.on)}`),
        button('plan-detail',g.retest_config?tr('Review & retest','详情与复测'):tr('Details','查看详情'),i)];
    }),title(),'plan-table'),title(),8)}
    ${note(tr('Net saved compares the whole batch with drafting OFF. Negative means slower. Enabling requires a positive saving even under the conservative estimate.',
      '净节省为开启草稿相对关闭预计省下的整批时间，负值表示变慢。只有按保守估计仍有收益才会建议开启。'))}
  `;
}

export function batchPlanner({study,state,mutable,paginate}) {
  if (!mutable) {
    if (!state?.sample || !state.plan || !list(study?.raw?.demo_plans).includes(state.plan)) return '';
    return panel(title(),html`
      <div class="toolbar-row">
        <strong>${tr('Requests per task','每种任务的请求数')}</strong>
        <div class="actions">${study.raw.demo_plans.map(({options:{requests:n}})=>html`
          <button type="button" data-act="demo-volume" data-id="${n}" aria-pressed="${state.plan.options.requests===n}"
            class="${state.plan.options.requests===n?'primary':''}">${integer(n)}</button>`)}</div>
      </div>
      ${results(state.plan,paginate)}`,
      tr('Three saved plans from 24 Apple M2 pairs. OFF starts warm. Switch counts to replay the estimates. No inference runs here.',
         '以下三个规划由 Apple M2 的 24 对实测记录生成。关闭组已预热。切换条数查看估算，回放不启动模型。'));
  }
  if (!plannable(study.raw)) return '';
  const draft=state.planDraft ?? {requests:100,start:'off'};
  const limit=(key,title)=>field(title,html`<input name="${key}" type="number" min="0" max="86400000" step="any"
    placeholder="${tr('Optional','可选')}" value="${draft[key]}">`);
  return panel(title(),html`
    <form id="batch-planner" autocomplete="off">
      ${field(tr('Requests per task','每种任务的请求数'),html`<input name="requests" type="number" required min="1" max="1000000" value="${draft.requests}">`)}
      ${field(tr('Starting state','初始状态'),html`<select name="start">${options([
        ['off',tr('OFF warm','关闭组已预热')],
        ['cold',tr('Both cold','两组均冷启动')]
      ],draft.start)}</select>`)}
      ${limit('ttft_ms',tr('First text limit (ms)','首字上限（毫秒）'))}
      ${limit('wall_ms',tr('Wall time limit (ms)','总耗时上限（毫秒）'))}
      <button class="primary" type="submit">${tr('Calculate','计算规划')}</button>
    </form>
    <p class="plan-tip">${tr('Each warm request must pass output checks and all specified limits. Each cold start pays for engine startup and all warmups. Calculating runs no inference.',
      '预热后的每条请求都要通过输出校验并满足所填时限。冷启动计入引擎启动和全部预热耗时。计算不会启动推理。')}</p>
    <div data-plan-result>${state.plan && results(state.plan,paginate)}</div>`,
    tr('Estimates each workload independently using the full experiment. Chart filters do not apply.',
       '按整个实验逐项估算同类任务连续运行的收益，不受上方筛选影响。'));
}

function retestSettings(c,original) {
  const fields=[['repeats',tr('Repetitions','重复轮数')],['warmups'],['parallel'],['cache'],['max_tokens']];
  return kv(fields.map(([key,title])=>{
    const format=key==='cache'?label:integer;
    const next=format(c[key]);
    return [title ?? label(key),original[key]!=null && original[key]!==c[key] ?
      html`${format(original[key])} → <b class="accent">${next}</b>` : next];
  }));
}

export function planDetail(g,index,canConfigure,original={}) {
  return html`<h3>${label(g.workload)} · ${g.model} · ${integer(g.ctx)} ctx</h3>
    <p>${decision(g.decision)} · ${local(g.reason)}</p>
    ${kv([
      [tr('Matched pairs','有效配对'),integer(g.n)],[tr('Net saved vs. OFF','相对关闭预计净节省'),signed(g.net_saved_ms)],
      [tr('Median saved per request','单条节省中位数'),signed(g.saving_per_request_ms)],[tr('Extra setup for ON','开启额外准备耗时'),signed(g.extra_load_ms)],
      [tr('OFF setup · median','关闭组准备耗时中位数'),time(g.off?.ready_ms)],[tr('ON setup · median','开启组准备耗时中位数'),time(g.on?.ready_ms)],
      [tr('OFF preload · included','关闭组预加载（已计入）'),time(g.off?.load_ms)],[tr('ON preload · included','开启组预加载（已计入）'),time(g.on?.load_ms)],
      [tr('Minimum requests · median','回本条数 · 中位估计'),integer(g.break_even_requests)],[tr('Conservative estimate','保守估计条数'),integer(g.conservative_requests)],
      [tr('Cached prompt tokens','复用提示词元'),g.cached_tokens_min==null?NA:integer(g.cached_tokens_min)+'–'+integer(g.cached_tokens_max)],
      ...['off','on'].map(key=>[label(key),tr('Passed ','达标 ')+passed(g[key])+tr(' · Unknown ',' · 未知 ')+integer(g[key]?.unknown)])
    ])}
    ${note(tr('The minimum is the first batch size with net savings. The conservative estimate uses the smallest observed saving and highest extra setup cost. Setup covers startup and all warmups, including preload once. Shutdown, queues and other overhead are excluded.',
      '回本条数取净节省首次为正的请求数。保守估计按最小单条节省和最大额外准备耗时计算。准备耗时包括启动和全部预热，预加载只计一次。不含停机、排队等其他开销。'))}
    ${g.retest_config && html`<h3>${tr('A/B retest','A/B 复测')}</h3>
      ${retestSettings(g.retest_config,original)}
      <p>${canConfigure ? tr('Review the configuration before starting a new experiment. No live settings will change.',
        '可先核对配置再启动新实验。现有推理服务设置保持不变。') :
        tr('A matching model and backend are needed to open this configuration locally. You can still download it.',
          '本机需有匹配的模型和后端才能带入新建实验。你仍可下载配置。')}</p>
      <div class="actions">${canConfigure && button('plan-retest',tr('Open in editor','带入新建实验'),index,'','primary')}
        ${button('save-retest',tr('Download configuration','下载复测配置'),index,'download')}</div>`}`;
}
