// Self-contained, offline exports. No DOM from the inspected application is
// copied; the report renders typed measurements through the same HTML escaper.
import {NA,html,local,tr,integer,num,date,fmt,rate,ratio,time,tps,memory,label,warnings,
  button,panel,note,table,kv,rawBlock} from './ui.mjs';
import {list,select,overview,combined} from './data.mjs';
import {scatter} from './analytics.mjs';
import {svg} from './charts.mjs';

const fields=['id','model','digest','architecture','quantization','parameters','size_bytes','workload','edit_pct',
  'ctx','parallel','max_tokens','seed','temperature','pair','round','arm','order','verified','implementation',
  'runner_port','started_at','started_ms','status','error','wall_ms','ttft_ms','load_id','startup_ms','load_ms','request_load_ms','cache_prepare_ms',
  'prefill_ms','decode_ms','server_ms','prompt_tokens','cached_tokens','decoded','decode_tps','prefill_tps',
  'chars_per_s','bytes_per_s','output_hash','prompt_hash','peak_memory_mib','runner_samples','peak_gpu_mib','min_available_mib',
  'swap_mib','cpu_pct','gpu_pct','gpu_temp_c','thermal_pressure','power_w','gpu_w','cpu_w','energy_j','energy_source',
  'kv_mib','weights_mib','compute_mib','offloaded_layers','total_layers','context_used','remaining_tokens','queue_ms','trial','phase'];
const draftFields=['status','source','confidence','reason','task_id','slot_id','generated','accepted','rejected','acceptance',
  'rejection','contribution','verification_steps','attempts','generated_sequences','accepted_sequences','mean_accepted_length','draft_ms','accept_ms'];
const pairedFields=['speedup','throughput_speedup','saved_ms','latency_reduction_pct','ttft_change_ms','same_text','same_length'];
const qualityFields=['passed','exact','line_ends_match','chars','bytes','repetition_pct','edit_distance','cer_pct','similarity_pct','constraints_met',
  'validator','edit_attribution','target_correct','unchanged','unexpected_edits','requested_rows','correct_target_rows','rows_aligned','other_rows_changed',
  'tests_run','tests_passed','syntax_valid','behavior_preserved','missing_definition'];
function csvCell(value) {
  if (value==null || (typeof value==='number' && !Number.isFinite(value))) return '';
  if (typeof value==='number' || typeof value==='boolean') return String(value);
  const s=String(value).replace(/^[\s\uFEFF]*[+=@\-=＋＝＠－]/u,m=>"'"+m);
  return '"'+s.replaceAll('"','""')+'"';
}
export function csv(study) {
  const lines=[['experiment_id','view_id',...fields,'observed_slot_context',...draftFields.map(k=>'draft_'+k),...pairedFields,
    ...qualityFields.map(k=>'quality_'+k),'params_json'].join(',')];
  for (const r of study.records) {
    const pair=r.arm==='on'?study.byPair.get(String(r.pair)):null;
    lines.push([r.experiment_id ?? study.raw.id,study.raw.id,...fields.map(k=>r[k]),r.observed?.slot_context,...draftFields.map(k=>r.drafts?.[k]),
      ...pairedFields.map(k=>pair?.[k]),...qualityFields.map(k=>r.quality?.[k]),JSON.stringify(r.params)]
      .map(csvCell).join(','));
  }
  return '\uFEFF'+lines.join('\r\n')+'\r\n';
}

// Keep source order and units explicit, including for an inconclusive result.
export function comparisonCsv(report) {
  const header=['baseline_id','candidate_id','baseline_source_id','candidate_source_id',
    'threshold_pct','descriptive_only','changes'];
  const columns=['baseline_model','model','workload','baseline_ctx','ctx','baseline_arm','arm',
    'metric','baseline','candidate','unit','change_pct','n_baseline','n_candidate','status',
    'baseline_ci95','candidate_ci95','change_bounds','workload_matched'];
  const cell=v=>csvCell(Array.isArray(v)?JSON.stringify(v):v);
  const rows=[header.concat(columns).join(',')];
  for(const m of list(report.metrics)){
    rows.push([...header.map(k=>report[k]),...columns.map(k=>m[k])].map(cell).join(','));
  }
  return '\uFEFF'+rows.join('\r\n')+'\r\n';
}

const printStyles=`
:root{color-scheme:light}*{box-sizing:border-box}body{font:14px/1.5 system-ui,Microsoft YaHei,sans-serif;color:#142828;margin:auto;max-width:1180px;padding:24px}
header{border-bottom:3px solid #10776c;padding:10px 0}h1{margin:0;line-height:1.2;font-size:26px}
h2{font-size:18px;margin:22px 0 5px}dl{display:grid;grid-template-columns:repeat(auto-fit,minmax(190px,1fr));gap:12px}
dt,p,small{color:#43575b}dd{margin:2px 0;font-weight:600}dd,h1,p,pre{overflow-wrap:anywhere}
svg{height:auto;width:100%;display:block;border-radius:5px}figure{margin:16px 0;break-inside:avoid}
table{width:100%;font:12px/1.5 ui-monospace,Consolas,monospace;font-variant-numeric:tabular-nums;border-collapse:collapse}
th,td{text-align:right;padding:6px;border-bottom:1px solid #dce7e5;vertical-align:top}th:first-child{text-align:left}
thead th{color:#165649;background:#edf5f3}tr{break-inside:avoid}th[scope=row]{font-weight:600}
.scroll{max-width:100%;overflow:auto}details{margin:14px 0}summary{cursor:pointer}pre{white-space:pre-wrap}
@media print{body{padding:0}table{font-size:8px}td,th{padding:3px}thead{display:table-header-group}.scroll{overflow:visible}}
`;
export function report(full) {
  const s=select(full),e=s.raw,o=overview(s),env=e.hardware ?? {};
  const title=tr('Inference performance report','推理性能报告');
  const paired=tr('Matched A/B results','配对实验结果');
  const measures=tr('Group measurements','分组实测');
  const diagnostic=tr('Diagnostic signals','诊断信号');
  const rows=s.groups.map(g=>[label(g.workload),g.model,label(g.arm),g.ctx,integer(g.succeeded)+' / '+integer(g.total),
    time(g.wall_ms?.median),time(g.ttft_ms?.median),tps(g.decode_tps?.median),memory(g.peak_memory_mib),fmt(g.energy_j?.median,' J',2)]);
  const findings=list(s.summary.diagnostics).filter(d=>['observed','inferred'].includes(d.status));
  const pairs=s.comparisons.map(g=>[label(g.workload),g.model,integer(g.ctx),integer(g.n),
    rate(g.weighted_acceptance_pct),ratio(g.speedup?.median),ratio(g.throughput_speedup?.median),time(g.saved_ms?.median),
    label(g.conclusion),warnings(g.warning_codes)||'—']);
  const body=html`<!doctype html><html lang="${tr('en','zh-CN')}"><head><meta charset="utf-8">
    <meta http-equiv="Content-Security-Policy" content="default-src 'none'; style-src 'unsafe-inline'; base-uri 'none'; form-action 'none'">
    <meta name="viewport" content="width=device-width,initial-scale=1"><title>${title} · ${e.name}</title>
    <style>${printStyles}</style></head><body><header>
    <small>Ollama HUD · ${title} · ${e.id}</small><h1>${e.name}</h1>
    <p>${label(e.status)} · ${date(e.created_at)} · ${e.description}</p></header>
    ${kv([['CPU',env.cpu],['GPU',env.gpu],['RAM',memory(env.ram_mib)],[tr('System','系统'),env.os],
      ['Ollama',e.ollama_version],['HUD',e.hud_version],[tr('Backend','后端'),e.backend_version],[tr('Hardware ID','硬件标识'),env.fingerprint]])}
    ${kv([[tr('Succeeded / total','成功 / 总数'),integer(s.summary.succeeded)+' / '+integer(s.summary.total)],
      [tr('Verified pairs','已验证配对'),integer(o.count)],[tr('Acceptance','加权采纳率'),rate(o.weighted)],
      [tr('Median speedup','加速比中位数'),ratio(o.speedup)]])}
    ${s.eligible.length>0 && html`<figure>${svg(scatter(s),{width:980,heading:true,large:true})}</figure>`}
    ${pairs.length>0 && html`<h2>${paired}</h2>${table([label('workload'),label('model'),label('ctx'),'n',label('acceptance_pct'),
      tr('Speedup','加速比'),tr('Decode ratio','解码比'),tr('Saved','节省'),tr('Finding','判断'),tr('Limits','限制')],pairs,paired)}
      <p>${tr('Wall speedup = A time ÷ B time. Values are medians of per-pair ratios. Acceptance pools accepted and proposed token counts. The plot excludes zero and missing proposals.',
        '耗时加速比 = A 耗时 ÷ B 耗时，表中使用逐对比值的中位数。采纳率按总采纳与总提出 token 数计算。图中排除无候选和数据缺失的记录。')}</p>`}
    <h2>${measures}</h2>${table([label('workload'),label('model'),tr('Arm','组别'),label('ctx'),tr('Success','成功'),
      label('wall_ms'),label('ttft_ms'),label('decode_tps'),tr('Peak memory','内存峰值'),tr('Energy','能耗')],rows,measures)}
    <p>${tr('Per-group medians except counts and peaks. N/A indicates missing or inapplicable data. Device energy includes idle power and other processes. Text consistency cannot establish correctness.',
      '除计数与峰值外为组内中位数。N/A 表示数据缺失或不适用。设备能耗含空闲功耗和其他进程。文本一致性无法证明任务正确性。')}</p>
    ${findings.length>0 && html`<h2>${diagnostic}</h2>${findings.map(d=>html`<p><b>${local(d.title)} · ${label(d.status)}</b>
      ${fmt(d.observed,' '+(d.unit ?? ''))} · ${local(d.rationale)} ${local(d.action)}</p>`)}`}
    ${e.tuning && html`<h2>${label('tune')}</h2><p>${local(e.tuning.reason)}</p>${rawBlock(e.tuning,tr('Tuning report','调优报告'))}`}
    ${e.regression && rawBlock(e.regression,tr('Regression report','回归报告'))}
    ${combined(e)?html`<h2>${tr('Temporary comparison · read-only','临时对比 · 只读')}</h2>
      ${kv(e.source_ids.map((id,i)=>[e.source_names?.[i] ?? tr('Source','源实验'),id]))}
      <p>${tr('Use the original experiment exports to reproduce these results.','复现时请使用各原始实验的导出文件。')}</p>`:
      rawBlock(e.config,tr('Reproducible configuration','可复现配置'))}
    ${rawBlock(e.model_info,tr('Model identities','模型标识'))}
    ${rawBlock(s.excluded,tr('Excluded pairs','排除的配对'))}
    ${e.notes && html`<h2>${tr('Notes','笔记')}</h2><pre>${e.notes}</pre>`}
  </body></html>`;
  return String(body);
}

export function download(content,name,mime) {
  const blob=content instanceof Blob?content:new Blob([content],{type:mime});
  const url=URL.createObjectURL(blob),a=document.createElement('a');
  a.href=url;
  a.download=name.replace(/[^a-zA-Z0-9._-]+/g,'_');
  a.click();
  setTimeout(()=>URL.revokeObjectURL(url),2000);
}
export const saveJson=(object,name)=>download(JSON.stringify(object,null,2),name+'.json','application/json;charset=utf-8');
export async function saveChart(markup,type) {
  const blob=new Blob([String(markup)],{type:'image/svg+xml;charset=utf-8'});
  if (type==='svg') return download(blob,'ollama-hud-chart.svg');
  const source=URL.createObjectURL(blob);
  try {
    const image=new Image();
    image.src=source;
    await image.decode();
    const canvas=document.createElement('canvas');
    canvas.width=image.width*2;
    canvas.height=image.height*2;
    canvas.getContext('2d').drawImage(image,0,0,canvas.width,canvas.height);
    const png=await new Promise(resolve=>canvas.toBlob(resolve,'image/png'));
    if (!png) throw Error('PNG');
    download(png,'ollama-hud-chart.png');
  } finally {URL.revokeObjectURL(source);}
}

export function exportDialog(s,rawAvailable=false) {
  if (combined(s.raw)) return html`<h3>${tr('Temporary comparison · read-only','临时对比 · 只读')}</h3>
    ${note(tr('This comparison cannot be imported or rerun as a single study. Export original experiments individually to reproduce them. JSON can include saved output.',
      '临时对比不能作为单次实验导入或重跑。复现时请分别导出原始实验。JSON 可能包含已保存的输出。'))}
    ${kv(s.raw.source_ids.map((id,i)=>[s.raw.source_names?.[i] ?? tr('Source','源实验'),id]))}
    <div class="actions">${button('save-json',tr('Comparison JSON','对比 JSON'))}${button('save-csv',tr('Request CSV','逐请求 CSV'))}
      ${button('save-html',tr('Standalone HTML','独立 HTML 报告'))}</div>`;
  return html`<h3>${s.raw.name}</h3>
    ${note(tr('Exports include the entire selected experiment, regardless of view filters. JSON may contain model answers if output storage was enabled. Review notes before sharing.',
      '导出包含完整实验，不受视图筛选影响。若启用保存输出，JSON 可能含模型回答。分享前请检查笔记。'))}
    <div class="actions">${button('save-json',tr('Full JSON','完整 JSON'))}
      ${rawAvailable && button('save-raw',tr('Raw JSON','原始 JSON'))}
      ${button('save-csv',tr('Request CSV','逐请求 CSV'))}
      ${button('save-html',tr('Standalone HTML','独立 HTML 报告'))}${button('save-config',tr('Configuration','实验配置'))}</div>
    ${rawAvailable && note(tr('Raw JSON contains measurements and configuration without derived summaries. Use it for reimport if the full file exceeds 48 MiB.',
      '原始 JSON 保留测量记录和配置，省略分析汇总。完整文件超过 48 MiB 时，可用原始 JSON 重新导入。'))}
    <h3>${tr('Reproduce with the same local models','使用相同的本地模型复现')}</h3>
    <pre>ollama-hud lab --config experiment.json</pre>
    <div class="actions">${button('copy-command',tr('Copy command','复制命令'))}${button('copy-config',tr('Copy config','复制配置'))}</div>
    ${rawBlock(s.raw.config,tr('Configuration','实验配置'))}`;
}
