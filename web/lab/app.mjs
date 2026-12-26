// Research Lab runs in the existing WebContents. The native dialog handles
// focus containment and Escape; styles and keyboard shortcuts live in its shadow.
import {html,tr,label,preferences,button,tool,icon,select,empty,note,kv,rawBlock,unit,date,listPages} from './ui.mjs';
import {api,pathFor,normalize,select as filtered,active,changing,unique,asRecord,list,combined,comparisonIds,landing,initialSource} from './data.mjs';
import {registry,Charts,frame} from './charts.mjs';
import {speculation,advisor,draftView,pairDetails} from './analytics.mjs';
import {plannable,planOptions,planDetail} from './planner.mjs';
import {requests,quality,live,recordDetails,timeline} from './inspect.mjs';
import {models,context,energy,stress,diagnostics,groupDetails} from './views.mjs';
import {template,ready,progress,history,historyRows,combineBar,sources,editForm,editor,readConfig,launchPreview,issues,tuning,regression} from './studio.mjs';
import {download,saveJson,saveChart,csv,comparisonCsv,report,exportDialog} from './export.mjs';

const SAMPLE='~published';
const M2='~planner';
const INPUTS='~inputs';
const FORMAT='~format';
const EDITS='~edits';
const REJECTED='~rejected';
const published=new Map([[SAMPLE,'ab'],[M2,'m2'],[INPUTS,'input'],[FORMAT,'format'],[EDITS,'edits'],[REJECTED,'rejected']]);
const fragments=new Map([[SAMPLE,'#research'],[M2,'#planner'],[INPUTS,'#prefill'],[FORMAT,'#format'],
  [EDITS,'#edits'],[REJECTED,'#rejected']]);
// Only these public fragments are links. A browser entry stores an opaque
// page-local token, never an experiment ID, prompt, setting, or path to fetch.
// Back can restore a local selection only if it still exists in this profile.
export function studyNavigation(browser) {
  const entries=new Map(), {history,location}=browser;
  const prefix=String(performance.timeOrigin)+'-';
  let seq=0;
  function current() {
    const entry=entries.get(history.state?.hudView);
    return entry?.hash===location.hash ? entry.id : undefined;
  }
  function resolve(headers,previous) {
    const saved=current();
    if (saved && (published.has(saved) || headers.some(h=>h.id===saved))) return saved;
    if (location.hash==='#planner') {
      const matches=h=>plannable(h) && h.coverage?.valid_pairs!==0;
      return headers.find(h=>h.id===previous && matches(h))?.id ?? headers.find(matches)?.id ?? M2;
    }
    if (location.hash==='#research') return initialSource(headers,previous,'speculation',SAMPLE);
    for (const [id,hash] of fragments) if (location.hash===hash) return id;
    return location.hash===''?null:undefined;
  }
  function remember(id,how='select') {
    if (location.hash && ![...fragments.values()].includes(location.hash)) return;
    const before=current();
    const hash=how==='auxiliary'?'':id && how==='link' && location.hash==='#planner'?'#planner':fragments.get(id) ??
      (id && how==='link' && location.hash==='#research'?'#research':'');
    if (before===id && hash===location.hash) return;
    const push=how==='select' && (published.has(id) || published.has(before));
    const state={...history.state};
    if (id) {
      const key=prefix+(++seq);
      entries.set(key,{id,hash});
      if (entries.size>128) entries.delete(entries.keys().next().value);
      state.hudView=key;
    } else delete state.hudView;
    try {
      const url=new URL(location.href);
      url.hash=hash;
      history[push?'pushState':'replaceState'](state,'',url.href);
    } catch { /* Sandboxed hosts can still switch datasets without URL state. */ }
  }
  return {resolve,remember};
}
const COMBINED='~comparison';
const views={speculation,drafts:draftView,advisor,requests,quality,models,context,energy,stress,
  diagnostics,tune:tuning,regression,history,new:editor,live};
const navGroups=()=>[
  [tr('Analysis','分析'),['speculation','drafts','advisor','requests','quality']],
  [tr('Performance','性能'),['models','context','energy','stress','diagnostics']],
  [tr('Workspace','工作区'),['tune','regression','history','live']]
];
const filterable=['speculation','drafts','advisor','requests','quality','models','context','energy'];
const containers=new WeakMap();
function title(page) {
  return page==='speculation'?tr('Speculative decoding analytics','投机解码性能分析'):
    page==='new'?tr('New experiment','新建实验'):label(page);
}

export async function open(options) {
  let app=containers.get(options.host);
  if (!app) {
    app=new Workspace(options.host);
    containers.set(options.host,app);
  }
  await app.show(options);
}

export function followLink(host) {
  const app=containers.get(host);
  if (app?.options.dialog.open) app.run(()=>app.followLink());
}

class Workspace {
  constructor(host) {
    this.root=host.attachShadow({mode:'open'});
    this.navigation=studyNavigation(window);
    this.find=sel=>this.root.querySelector(sel);
    this.state={page:'speculation',filters:{},seconds:false,advanced:false,search:'',historyFilter:'',recordPage:0,timeZoom:1};
    this.headers=[];
    this.generation=0;
    this.serial=0;
    this.root.innerHTML=html`
      <div class="layout">
        <header class="top"></header>
        <nav class="rail"></nav>
        <main class="viewport" tabindex="-1">
          <div class="content">
            <div class="run-state"></div><div class="page-head"></div>
            <div class="notice" role="alert" hidden></div>
            <div class="body"></div>
          </div>
        </main>
      </div>
      <div class="toast" role="status" aria-live="polite" hidden></div>
      <dialog class="detail" aria-labelledby="detail-title"></dialog>
      <input type="file" id="import" accept=".json,application/json" hidden>`;
    const style=document.createElement('link');
    style.rel='stylesheet';
    style.href=new URL('./lab.css',import.meta.url).href;
    this.sheet=new Promise((resolve,reject)=>{
      style.onload=resolve;
      style.onerror=()=>reject(Error('lab.css'));
    });
    this.root.prepend(style);
    this.chart=new Charts(this.root,(act,id)=>this.run(()=>this.action(act,id)),
      (_,markup,type)=>this.run(()=>saveChart(markup,type)),(spec,range)=>this.enlarge(spec,range));
    const detail=this.find('.detail');
    detail.addEventListener('close',()=>{
      if (detail.open) return;
      this.chart.unmount(detail);
      detail.replaceChildren();
      this.restoreFocus?.focus({preventScroll:true});
    });
    this.root.addEventListener('click',e=>{
      const b=e.target.closest('[data-act]');
      if (b && !b.disabled) this.run(()=>this.action(b.dataset.act,b.dataset.id,b));
    });
    this.root.addEventListener('change',e=>this.run(()=>this.change(e.target)));
    this.root.addEventListener('input',e=>this.input(e.target));
    this.root.addEventListener('submit',e=>{
      e.preventDefault();
      if (!e.target.hasAttribute('data-range')) this.run(()=>this.submit(e.target));
    });
    this.root.addEventListener('keydown',e=>{
      if (e.altKey && e.code==='KeyL' && !detail.open) {e.preventDefault();this.options.dialog.close();}
    });
    this.root.addEventListener('scroll',()=>this.chart.hide(),true);
  }
  get mutable() { return this.options.mode==='live'; }
  get combined() { return combined(this.study?.raw); }
  get canRun() { return this.mutable && !this.combined && ready(this.caps); }
  get source() { return this.state.sample?this.state.publishedId:this.combined?null:this.study?.raw.id; }
  get current() { return this.state.sample || this.combined ? null : this.headers.find(h=>h.id===(this.study?.raw.id ?? this.state.selectedId)); }
  async show(options) {
    await this.sheet;
    this.options=options;
    this.state.localBackend=this.mutable;
    this.state.lang=options.language;
    preferences(this.state.lang,this.state.seconds);
    const generation=++this.generation;
    this.cancel=new AbortController();
    this.find('.notice').hidden=true;
    this.find('.toast').hidden=true;
    this.find('.body').innerHTML=html`<div class="loading" role="status">${tr('Reading local measurements…','正在读取本地测量数据…')}</div>`;
    this.find('.page-head').replaceChildren();
    this.find('.run-state').replaceChildren();
    this.shell();
    options.dialog.addEventListener('close',()=>{
      this.generation++;
      this.serial++;
      this.cancel.abort();
      this.chart.reset();
      clearTimeout(this.timer);
      clearTimeout(this.messageTimer);
      this.find('.detail').close();
      // Keep small preferences, never retain a large journal, rendering
      // tree, selected prompt, or step traces behind the live cockpit.
      this.find('.body').replaceChildren();
      this.pages=null;
      this.study=this.example=this.pendingImport=this.pendingRun=null;
      this.restoreFocus=null;
      this.state.liveRows=[];
      this.state.comparison=null;
      this.state.plan=this.state.planDraft=null;
      this.navigation.remember(null,'close');
      this.following=null;
      this.loading=false;
    },{once:true});
    options.dialog.showModal();
    this.find('[data-act=back]').focus({preventScroll:true});
    if (this.mutable) {
      const capabilities=api('/capabilities',undefined,this.signal());
      // Reading history can proceed while model discovery is still running.
      capabilities.then(caps=>{
        if (generation!==this.generation) return;
        this.caps=caps;
        this.shell();
        if (this.state.page==='new' && !this.loading) this.render();
      }).catch(error=>{
        if (generation!==this.generation) return;
        this.caps={enabled:false,reason:error.message};
        if (!this.loading && this.state.page==='new') this.render();
      });
      try {
        const headers=await api('/experiments',undefined,this.signal());
        if (generation!==this.generation) return;
        this.headers=list(headers);
      } catch (error) {
        if (generation!==this.generation) return;
        this.warn(error);
      }
    } else this.headers=[];
    const previous=this.state.sample?this.state.publishedId:this.current?.id;
    const selected=options.fromLink?this.navigation.resolve(this.headers,previous):
      initialSource(this.headers,previous,options.page,SAMPLE);
    if (!selected) { options.dialog.close();return; }
    const page=options.page ?? (previous?this.state.page:undefined);
    if (options.page==='new') this.state.editor=null;
    const origin=options.fromLink?'link':page==='live'||page==='new'?'auxiliary':'open';
    try { await this.choose(selected,page,origin); }
    catch (error) {
      if (generation!==this.generation) return;
      this.study=null;
      this.state.page=page ?? (this.mutable?'history':'live');
      this.render();
      this.warn(error);
    }
    if (generation===this.generation) {
      if (options.record) this.detail(tr('Request details','请求详情'),recordDetails(asRecord(options.record),options.record));
      this.schedule();
    }
  }
  signal() { return AbortSignal.any([this.cancel.signal,AbortSignal.timeout(30000)]); }
  async run(task) {
    try { await task(); } catch(error) {
      if (this.options.dialog.open && error.name!=='AbortError') this.warn(error);
    }
  }
  warn(error) {
    const text=tr('Action failed','操作失败')+' · '+(error?.message ?? String(error));
    const el=this.find('.detail').open ? this.find('.detail-error'):this.find('.notice');
    if (!el) return;
    el.hidden=false;
    el.innerHTML=html`<span>${text}</span>${tool('dismiss',tr('Dismiss','关闭'),'close')}`;
    el.scrollIntoView({block:'nearest'});
  }
  toast(message) {
    const detail=this.find('.detail');
    const el=detail.open?detail.querySelector('.detail-status'):this.find('.toast');
    if (!el) return;
    el.hidden=false;
    el.textContent=message;
    clearTimeout(this.messageTimer);
    this.messageTimer=setTimeout(()=>{el.hidden=true;},4800);
  }
  async followLink() {
    const id=this.navigation.resolve(this.headers,this.source);
    if (id===undefined || (this.loading && this.following===id)) return;
    // Never turn navigation into a write, confirm a pending import or
    // discard edits to experiment metadata on a browser history change.
    if (this.writing || this.find('.detail[open] #metadata')) {
      this.navigation.remember(this.source,'restore');
      this.toast(tr('Finish the current action before switching experiments.','请先完成当前操作，再切换实验。'));
      return;
    }
    if (!id) { this.options.dialog.close(); return; }
    const page=location.hash==='#planner'?'advisor':'speculation';
    if (!this.loading && this.source===id) {
      if (location.hash && this.state.page!==page) this.page(page);
      this.navigation.remember(id,'link');
      return;
    }
    this.following=id;
    try { await this.choose(id,page==='advisor'||published.has(id)?page:undefined,'link'); }
    finally { if (this.following===id) this.following=null; }
  }
  async choose(id,requested,how='select') {
    if (id===COMBINED && this.combined) return;
    const startedAt=location.href;
    const serial=++this.serial;
    this.loading=true;
    try {
      let result;
      if (published.has(id)) {
        if (this.example?.key!==id) {
          const filename=id===M2?'m2-planner':'rtx2080-'+published.get(id);
          const response=await fetch(new URL('../../docs/benchmarks/'+filename+'.json',import.meta.url),
            {signal:this.signal(),mode:'same-origin',redirect:'error'});
          if (!response.ok) throw Error(tr('Published example unavailable','已发布实例不可用')+' · HTTP '+response.status);
          const data=normalize(await response.json());
          if (serial!==this.serial) return;
          this.example={key:id,data};
        }
        result=this.example.data;
      } else result=normalize(await api(pathFor(id),undefined,this.signal()));
      if (serial!==this.serial) return;
      const changed=this.study?.raw.id!==result.raw.id || this.state.sample!==published.has(id);
      this.study=result;
      this.state.selectedId=result.raw.id;
      this.state.sample=published.has(id);
      this.state.publishedId=this.state.sample?id:null;
      if (changed) {
        Object.assign(this.state,{filters:{},recordPage:0,timeA:null,timeB:null,comparison:null,plan:null,planDraft:null});
      }
      // Only this fixed public fixture contains recorded CLI plans.
      // Never apply a cached plan from a local journal or an import.
      if (id===M2 && !this.mutable && !this.state.plan)
        this.state.plan=list(result.raw.demo_plans).find(p=>p.options.requests===100);
      this.page(requested ?? (id===M2?'advisor':landing(result.raw)));
      if (location.href===startedAt) this.navigation.remember(id,how);
    } catch (error) {
      if (serial!==this.serial) return;
      if (how==='link' && this.source) this.navigation.remember(this.source,'restore');
      throw error;
    } finally { if (serial===this.serial) this.loading=false; }
  }
  page(name) {
    if (!Object.hasOwn(views,name)) return;
    this.find('.detail').close();
    this.find('.notice').hidden=true;
    this.state.page=name;
    if (name!=='speculation') delete this.state.filters.checked;
    this.render();
    const viewport=this.find('.viewport');
    viewport.scrollTop=0;
    this.find('h1')?.focus({preventScroll:true});
  }
  shell() {
    const s=this.state;
    const items=this.headers.map(h=>[h.id,(h.favorite?'★ ':'')+h.name+' · '+label(h.status)]);
    items.push([SAMPLE,tr('Published example · RTX 2080','已发布实例 · RTX 2080')]);
    items.push([M2,tr('Batch planner · Apple M2','批次规划 · Apple M2')]);
    items.push([INPUTS,tr('Published · Input length vs. speedup','已发布实例 · 输入长度与加速比')]);
    items.push([FORMAT,tr('Plain text · 24 pairs','纯文本对照 · 24 对')]);
    items.push([EDITS,tr('Edit sweep · 48 pairs','八档修改比例 · 48 对')]);
    items.push([REJECTED,tr('All drafts rejected · native','草稿全拒绝 · 原生直连')]);
    if (this.combined) items.unshift([COMBINED,tr('Temporary comparison','临时对比')+' · '+this.study.raw.source_ids.length]);
    this.find('.top').innerHTML=html`
      <button class="brand" data-act="back" type="button" title="${tr('Back to HUD · Esc','返回座舱 · Esc')}">
        ${icon('back')}${icon('hud')} <span>Ollama HUD</span></button>
      <div class="lab-name">${tr('Research Lab','研究实验室')}</div>
      <label class="picker"><span>${tr('Experiment','实验')}</span>${select('experiment',items,this.combined?COMBINED:s.sample?s.publishedId:this.study?.raw.id,tr('Experiment','实验'))}</label>
      <div class="top-actions">
        ${select('lang',[['en','English'],['zh','简体中文']],s.lang,tr('Language','语言'))}
        ${this.combined?button('exit-compare',tr('Exit comparison','退出对比'),'','close'):
          this.mutable?button('page',label('new'),'new','new','primary'):html`<span class="flag">${tr('Read-only replay','只读回放')}</span>`}
      </div>`;
    const rail=this.find('.rail');
    rail.setAttribute('aria-label',tr('Lab navigation','实验室导航'));
    rail.innerHTML=html`${navGroups().map(([group,pages])=>html`<div class="nav-group"><h2>${group}</h2>
      ${pages.map(k=>html`<button type="button" data-act="page" data-id="${k}" ${s.page===k?html`aria-current="page"`:''}>${icon(k)}${k==='requests'?tr('Timeline','请求时间线'):label(k)}</button>`)}</div>`)}
      <div class="nav-tail">${tool('help',tr('Shortcuts and formulas','快捷键与公式'),'info')}<span>${tr('Local data','本地数据')}</span></div>`;
    const current=rail.querySelector('[aria-current]');
    if (current && rail.clientWidth<rail.scrollWidth) rail.scrollLeft=Math.max(0,current.offsetLeft-20);
  }
  head() {
    const s=this.state,study=this.study;
    const filteredPage=filterable.includes(s.page);
    const filters=filteredPage && study ? ['model','workload','ctx','max_tokens'].map(k=>{
      const values=unique(study.records.map(r=>r[k]));
      if (values.length<2) return '';
      const all=({model:tr('All models','全部模型'),workload:tr('All workloads','全部任务'),ctx:tr('All contexts','全部上下文'),max_tokens:tr('All output caps','全部输出上限')})[k];
      return select('filter-'+k,[['',all],...values.map(v=>[v,k==='workload'?label(v):k==='ctx'?v+' ctx':k==='max_tokens'?v+' max':v])],s.filters[k],label(k));
    }):[];
    if (s.page==='speculation' && study?.comparisons.some(g=>g.quality_basis)) {
      filters.push(select('filter-checked',[
        ['',tr('All timed pairs','全部计时配对')],
        ['tasks',tr('Groups passing task checks','仅任务校验全通过的组')]
      ],s.filters.checked,tr('Output checks','输出校验')));
    }
    const manual=s.page==='regression' && !!s.comparison;
    const showSource=study && !manual && !['live','history','new'].includes(s.page);
    this.find('.page-head').innerHTML=html`
      <div class="title-group">
        <div><h1 tabindex="-1">${title(s.page)}</h1>
        ${showSource && html`<p class="source-line">
          ${s.sample && html`<span class="example">${tr('Published data','已发布数据')}</span>`}
          ${this.combined && html`<span class="example">${tr('Temporary · read-only','临时对比 · 只读')}</span>`}
          ${(study.raw.data_quality==='partial' || study.raw.source_data_quality==='partial' || study.raw.coverage?.complete===false) &&
            html`<span class="example">${tr('Partial evidence','证据不完整')}</span>`}
          ${study.models.length===1 && html`<span>${study.models[0].name} · ${study.models[0].quantization ?? 'N/A'}</span> · `}
          ${study.raw.hardware?.gpu || study.raw.hardware?.cpu || study.raw.hardware?.legacy_label || 'N/A'} · ${this.combined?tr('Combined','组合数据'):
            study.raw.source_format==='perf_spec_v0.4'?label('legacy'):study.raw.config.backend==='llama-server'?'llama-server':'Ollama'} · ${date(study.raw.created_at)}</p>`}</div>
        <div class="actions">
          ${(showSource || manual) && html`<button class="quiet" type="button" data-act="units" aria-label="${tr('Switch time units','切换时间单位')}" title="${tr('Switch time units','切换时间单位')}">${unit()} ⇄</button>`}
          ${showSource && button('export',tr('Export','导出'),'','download')}
          ${s.page==='new' && button('refresh',tr('Detect again','重新检测'),'','reset')}
          ${tool('help',tr('Help','帮助'),'info')}
        </div>
      </div>
      ${showSource && this.combined && html`<details class="combined-sources"><summary>${tr('Source experiments','源实验')} · ${study.raw.source_ids.length}</summary>${sources(study.raw)}</details>`}
      ${filters.some(Boolean) && html`<div class="filters">${filters}
         ${Object.values(s.filters).some(Boolean) && button('clear-filters',tr('Clear filters','清除筛选'),'','reset','quiet')}</div>`}`;
    this.runState();
  }
  runState() {
    const header=active(this.current) || this.current?.error ? this.current : this.headers.find(changing);
    this.find('.run-state').innerHTML=this.state.page==='history' || !header?'':html`
      ${active(header) && progress(header)}
      ${header.error && note(header.error,'warning')}`;
  }
  render() {
    const s=this.state;
    if (s.page==='new' && this.canRun && !s.editor) s.editor=template(this.caps,this.options.model);
    const study=this.study && filtered(this.study,filterable.includes(s.page)?s.filters:{});
    this.visiblePairs=study?.pairs ?? [];
    this.shell();
    this.head();
    const body=this.find('.body');
    this.chart.unmount(body);
    const {items,chart}=registry();
    this.pages=listPages();
    const ctx={study,chart,state:s,headers:this.headers,mutable:this.mutable,canRun:this.canRun,
      caps:this.caps,telemetry:this.options.telemetry,paginate:this.pages.paginate};
    if (!study && !['new','history','live','regression'].includes(s.page)) {
      body.innerHTML=empty(tr('No experiment selected','尚未选择实验'),tr('Open a saved experiment to inspect measurements.','请打开已保存的实验查看数据。'),
        button('page',label('history'),'history','history'));
    } else if (s.page==='new' && !this.caps) {
      body.innerHTML=empty(tr('Checking installed models…','正在检查本地模型…'),tr('Looking for available backend options.','正在检测可用后端参数。'));
    } else {
      body.innerHTML=views[s.page](ctx);
      this.chart.mount(body,items);
      if (s.page==='history') this.markFavorites();
    }
  }
  markFavorites() {
    const ids=new Set(this.headers.filter(h=>h.favorite).map(h=>h.id));
    for (const el of this.root.querySelectorAll('[data-act=favorite]')) {
      el.setAttribute('aria-pressed',String(ids.has(el.dataset.id)));
    }
  }

  refreshHistory() {
    const table=this.find('.history-table');
    if (table) {
      this.pages=listPages();
      table.innerHTML=historyRows(this.state,this.headers,this.pages.paginate);
      this.markFavorites();
    }
  }
  turnPage(control,page) {
    const section=control.closest('[data-section]');
    if (!section || !this.pages) return;
    const forward=control===control.parentElement?.lastElementChild;
    section.innerHTML=this.pages.draw(Number(section.dataset.section),page);
    if (this.state.page==='history') this.markFavorites();
    const input=section.querySelector('[data-key="list-page"]');
    const index=forward?page+1:page-1;
    const focus=control.tagName==='INPUT'?input:section.querySelector('[data-act="list-page"][data-id="'+index+'"]:not(:disabled)');
    (focus ?? input).focus({preventScroll:true});
  }
  updateSelection(ids) {
    this.state.combineIds=comparisonIds(this.headers,ids);
    const selected=this.state.combineIds;
    this.find('.combine-bar').innerHTML=combineBar(this.state,this.headers);
    for (const input of this.root.querySelectorAll('[data-key="combine-id"]')) {
      input.checked=selected.includes(input.value);
      input.disabled=!input.checked && selected.length>=6;
    }
  }
  input(input) {
    if (input.form?.id==='batch-planner') {
      this.state.planDraft=Object.fromEntries(new FormData(input.form));
      this.state.plan=null;
      this.find('[data-plan-result]').replaceChildren();
    }
    if (input.form?.id==='comparison') {
      const warning=this.find('[data-pending-comparison]');
      const result=this.state.comparison ?? this.study?.raw.regression;
      if (warning && result) {
        const fields=new FormData(input.form);
        warning.hidden=fields.get('baseline')===result.baseline_id &&
          fields.get('candidate')===result.candidate_id && Number(fields.get('threshold_pct'))===result.threshold_pct;
      }
    }
    if (input.dataset.key==='search') {
      this.state.search=input.value;
      this.refreshHistory();
    }
    if (input.dataset.key==='time-zoom') {
      this.state.timeZoom=input.valueAsNumber;
      const panel=input.closest('.panel');
      panel.querySelector('output').textContent=input.value+'×';
      panel.querySelector('.zoom-area').style.width=(input.valueAsNumber*100)+'%';
    }
    if (input.closest('#launch')) {
      const form=input.form;
      this.state.editor=readConfig(form);
      this.state.advanced=form.querySelector('.advanced').open;
      form.querySelector('.plan').innerHTML=launchPreview(this.state.editor,this.caps,this.headers.some(changing));
    }
  }
  keepFocus(name) {
    this.render();
    this.root.querySelector(name)?.focus({preventScroll:true});
  }
  async change(input) {
    const key=input.dataset.key,s=this.state;
    if (key==='inspect-pair') {
      if (this.visiblePairs?.some(p=>String(p.pair)===input.value)) {
        await this.action('pair',input.value);
        this.find('.detail [data-key=inspect-pair]')?.focus({preventScroll:true});
      }
      return;
    }
    if (input.id==='import') {
      const file=input.files[0];
      input.value='';
      if (!file || !this.mutable) return;
      if (file.size>48*1024*1024) throw Error(tr('The file exceeds the import limit of 48 MiB.','文件超出 48 MiB 的导入限制。'));
      const experiment=JSON.parse(await file.text());
      if (combined(experiment)) throw Error(tr('A temporary comparison cannot be imported. Import each original experiment separately.',
        '无法导入临时对比。请分别导入各原始实验。'));
      const legacy=experiment?.schema_version==null && (experiment?.speculative?.workloads ?? experiment?.workloads);
      if (!legacy) normalize(experiment);
      this.pendingImport=experiment;
      this.detail(tr('Import a local experiment','导入本地实验'),html`
        ${note(tr('Only import results you trust. This stores a new local copy and does not start inference.',
          '请仅导入可信结果。此操作会在本地保存一份新副本，不会开始推理。'))}
        ${legacy && note(tr('v0.4 timings lack verified draft attribution. They cannot produce new speedup points.',
            'v0.4 计时缺少可验证的逐请求草稿归属，不能用于生成新的加速散点。'))}
        ${kv([[tr('File','文件'),file.name],[tr('Name','名称'),legacy?'v0.4 · perf_spec.py':experiment.name],
          [tr('Records','记录数'),legacy?Object.values(legacy).reduce((n,g)=>n+2*list(g?.runs).length,0):experiment.records.length]])}
        ${button('confirm-import',tr('Save imported experiment','保存导入的实验'),'','','primary')}`);
      return;
    }
    if (key==='experiment') {
      // Keep the visible source label consistent with the rendered data while
      // loading a large journal or if reading the new selection fails.
      const requested=input.value;
      input.value=this.combined?COMBINED:s.sample?s.publishedId:this.study?.raw.id ?? '';
      if (this.writing) {
        this.toast(tr('Finish the current action before switching experiments.','请先完成当前操作，再切换实验。'));
        return;
      }
      input.disabled=true;
      try { await this.choose(requested); }
      finally { input.disabled=false; }
      return;
    }
    if (key==='list-page') {
      if (input.reportValidity()) this.turnPage(input,input.valueAsNumber-1);
      return;
    }
    if (key==='combine-id') {
      const ids=list(s.combineIds);
      this.updateSelection(input.checked?[...ids,input.value]:ids.filter(id=>id!==input.value));
      return;
    }
    if (key==='lang') {
      s.lang=input.value;
      preferences(s.lang,s.seconds);
      this.options.changeLanguage(s.lang);
      this.keepFocus('[data-key=lang]');
      return;
    }
    if (key==='historyFilter') {
      s.historyFilter=input.value;
      this.refreshHistory();
      return;
    }
    if (key?.startsWith('filter-')) {
      s.filters[key.slice(7)]=input.value;
      s.recordPage=0;
      this.keepFocus('[data-key="'+key+'"]');
      return;
    }
    if (key==='timeA' || key==='timeB') {
      s[key]=input.value;
      if (key==='timeA') s.timeB=null;
      this.keepFocus('[data-key='+key+']');
      return;
    }
    if (input.closest('#launch')) {
      // The input event already refreshed the plan. Replacing its buttons
      // again on blur would swallow the user's first click on Start.
      if (!['mode','backend','kv','speculative'].includes(input.name)) return;
      s.editor=readConfig(input.form);
      const c=s.editor;
      if (input.name==='mode') {
        const draft=template(this.caps,c.models[0],c.mode);
        if (!['ab','compare','context','tune','stress'].some(k=>template(this.caps,c.models[0],k).name===c.name)) draft.name=c.name;
        s.editor={...draft,description:c.description,notes:c.notes};
      } else if (input.name==='backend') {
        const available=list(this.caps.models).filter(m=>m.local && (c.backend==='ollama'||m.direct));
        c.models=c.models.filter(name=>available.some(m=>m.name===name));
        if (!c.models.length && available.length) c.models=[available[0].name];
      } else if (input.name==='kv') {
        if (c.kv!=='f16') c.flash='on';
      }
      this.keepFocus('#launch [name='+input.name+']');
    }
  }
  detail(title,body,large=false) {
    const d=this.find('.detail');
    if (!d.open) this.restoreFocus=this.root.activeElement;
    this.chart.unmount(d);
    d.classList.toggle('large',large);
    d.innerHTML=html`<div class="detail-head"><h2 id="detail-title">${title}</h2>${tool('close',tr('Close','关闭'),'close')}</div>
      <div class="detail-error notice" hidden role="alert"></div><div class="detail-status" role="status" hidden></div>
      <div class="detail-body">${body}</div>`;
    if (!d.open) d.showModal();
    d.scrollTop=0;
    d.querySelector('[data-act=close]').focus();
  }
  enlarge(spec,range) {
    this.detail(spec.title,html`<div class="chart-panel">
      <div class="toolbar-row"><span>${spec.subtitle}</span>
        ${spec.type!=='bar' && html`<div class="tools">${tool('zoom',tr('Zoom in','放大'),'new')}
        ${tool('unzoom',tr('Zoom out','缩小'),'minus')}${tool('reset-chart',tr('Reset','重置'),'reset')}</div>`}
      </div>${frame(spec,'0',true)}</div>`,true);
    this.chart.mount(this.find('.detail'),[spec],range);
  }
  async post(path,data) {
    if (!this.mutable || this.writing) return;
    this.writing=true;
    const target=this.root.activeElement;
    if (target?.tagName==='BUTTON') target.disabled=true;
    const generation=this.generation;
    try {
      const result=await api(path,data,this.signal());
      if (generation!==this.generation) return;
      return result;
    } finally {
      this.writing=false;
      if (target?.tagName==='BUTTON' && target.isConnected) target.disabled=false;
    }
  }
  async submit(form) {
    if (form.id==='launch') {
      const c=readConfig(form);
      const errors=issues(c,this.caps);
      if (!this.canRun || errors.length) throw Error(errors.join(' · '));
      await this.start(c);
    } else if (form.id==='metadata') {
      const metadata=Object.fromEntries(new FormData(form));
      metadata.threshold_pct=Number(metadata.threshold_pct);
      await this.control(form.dataset.id,'edit',metadata);
    } else if (form.id==='batch-planner') {
      if (!this.mutable || this.writing || !plannable(this.study?.raw)) return;
      const s=this.state,serial=this.serial;
      const source=s.sample?{example:published.get(s.publishedId)}:{id:this.study.raw.id};
      const fields=s.planDraft=Object.fromEntries(new FormData(form));
      const body={...source,...planOptions(fields)};
      const submit=form.querySelector('button');
      submit.disabled=true;
      submit.textContent=tr('Calculating…','计算中…');
      this.find('.notice').hidden=true;
      try {
        const plan=await this.post('/plan',body);
        // Discard a response if the user edited an input while it was in flight.
        if (!plan || serial!==this.serial || fields!==s.planDraft) return;
        if (!Array.isArray(plan.groups)) throw Error(tr('Invalid planning result.','规划结果无效。'));
        s.plan=plan;
        if (s.page==='advisor') this.keepFocus('#batch-planner button');
      } finally {
        submit.disabled=false;
        submit.textContent=tr('Calculate','计算规划');
      }
    } else if (form.id==='comparison') {
      const body=Object.fromEntries(new FormData(form));
      if (body.baseline===body.candidate) throw Error(tr('Select two different experiments.','请选择两个不同的实验。'));
      body.threshold_pct=Number(body.threshold_pct);
      const serial=this.serial;
      const result=await this.post('/compare',body);
      if (!result || this.serial!==serial) return;
      Object.assign(this.state,{comparison:result,baseline:body.baseline,candidate:body.candidate,threshold:body.threshold_pct});
      this.render();
    }
  }
  async start(c) {
    const response=await this.post('/experiments',c);
    if (!response) return;
    this.headers=[response,...this.headers.filter(h=>h.id!==response.id)];
    this.state.editor={...c};
    this.find('.detail').close();
    await this.choose(response.id);
    this.toast(tr('Experiment saved to the local queue.','实验已加入本地队列。'));
    this.schedule();
  }
  async control(id,action,extra={}) {
    const response=await this.post(pathFor(id),{action,...extra});
    if (!response) return;
    this.find('.detail').close();
    this.headers=this.headers.map(h=>h.id===id?response:action==='baseline'?{...h,baseline:false}:h);
    if (id===this.study?.raw.id) {
      Object.assign(this.study.raw,response);
      if (action==='edit') {
        for (const key of ['name','description','notes']) this.study.raw.config[key]=response[key];
      }
    }
    this.render();
    this.schedule();
  }
  schedule() {
    clearTimeout(this.timer);
    if (!this.options.dialog.open) return;
    const running=this.headers.some(changing);
    const ms=running || this.state.page==='live'?1500:20000;
    const generation=this.generation;
    this.timer=setTimeout(async ()=>{
      try {
        if (!document.hidden && !this.loading && !this.writing && generation===this.generation) await this.refresh();
      } catch(error) {
        if (this.options.dialog.open && generation===this.generation && !this.stale) {
          this.stale=true;
          this.warn(error);
        }
      } finally { if (this.generation===generation) this.schedule(); }
    },ms);
  }
  async refresh() {
    const focused=this.root.activeElement;
    const safe=!this.find('.detail').open && (!focused || focused.classList.contains('viewport')
      || focused.tagName==='H1' || !focused.closest('.body'));
    if (this.state.page==='live' && safe) this.find('.body').innerHTML=live({telemetry:this.options.telemetry,state:this.state});
    if (!this.mutable) return;
    const generation=this.generation,serial=this.serial;
    const next=list(await api('/experiments',undefined,this.signal()));
    if (generation!==this.generation || serial!==this.serial || this.writing) return;
    this.stale=false;
    const before=this.headers;
    this.headers=next;
    const changed=next.filter(h=>before.some(old=>old.id===h.id && active(old) && !active(h)));
    if (changed.length) this.toast(changed.map(h=>h.name+' · '+label(h.status)).join(' · '));
    if (JSON.stringify(next) !== JSON.stringify(before)) {
      this.runState();
      if (this.state.page==='history' && safe && !focused?.matches('input,select')) this.render();
    }
    const current=this.current;
    if (!current || !safe || ['history','new','live','regression'].includes(this.state.page)) return;
    if (current.updated_at===this.study.raw.updated_at && current.status===this.study.raw.status) return;
    if (changing(current) && current.status===this.study.raw.status) {
      // The small header carries progress. Keep re-reading and re-rendering
      // a large journal out of the hot path while measuring a model.
      if (current.progress?.done===this.study.raw.progress?.done) return;
      const interval=current.progress?.done>256 ? 20000 : current.progress?.done>40 ? 6000 : 3000;
      if (performance.now()-(this.lastRead ?? 0)<interval) return;
    }
    const result=await api(pathFor(current.id),undefined,this.signal());
    if (generation!==this.generation || serial!==this.serial || this.find('.detail').open) return;
    this.study=normalize(result);
    this.state.plan=null;
    this.lastRead=performance.now();
    this.render();
  }

async copy(text) {
    try {
      await navigator.clipboard.writeText(text);
      this.toast(tr('Copied to clipboard','已复制到剪贴板'));
    } catch {
      this.detail(tr('Copy manually','手动复制'),html`<textarea class="copy-text" readonly rows="8" aria-label="${tr('Text to copy','待复制文本')}">${text}</textarea>`);
      const input=this.find('.copy-text');
      input.focus();
      input.select();
    }
  }
  configure(config) {
    this.state.editor={...template(this.caps,config.models?.[0],config.mode),...config};
    this.state.advanced=true;
    this.page('new');
  }
  async action(action,id,b) {
    const s=this.state,study=this.study,e=study?.raw,d=this.find('.detail');
    const header=this.headers.find(h=>h.id===id);
    switch (action) {
      case 'back': this.options.dialog.close();break;
      case 'close':d.close();break;
      case 'dismiss':b.closest('.notice').hidden=true;break;
      case 'page':this.page(id);break;
      case 'choose':await this.choose(id);break;
      case 'combine':{
        const ids=comparisonIds(this.headers,s.combineIds);
        if (ids.length<2 || this.loading) return;
        const serial=this.serial;
        const raw=await this.post('/combine',{ids});
        if (!raw || this.serial!==serial) return;
        if (!combined(raw)) throw Error(tr('Missing comparison sources.','对比结果缺少源实验。'));
        ++this.serial;
        this.study=normalize(raw);
        Object.assign(s,{sample:false,filters:{},recordPage:0,timeA:null,timeB:null,comparison:null,plan:null,planDraft:null});
        this.navigation.remember(null,'restore');
        this.page('models');
        break;
      }
      case 'remove-combine':this.updateSelection(list(s.combineIds).filter(x=>x!==id));break;
      case 'clear-combine':this.updateSelection([]);break;
      case 'exit-compare':await this.choose(e.source_ids[0],'history');break;
      case 'example':await this.choose(SAMPLE);break;
      case 'units':
        s.seconds=!s.seconds;
        preferences(s.lang,s.seconds);
        this.keepFocus('[data-act=units]');
        break;
      case 'clear-filters':
        Object.assign(s,{filters:{},recordPage:0});
        this.render();
        break;
      case 'group':{
        const [model,workload,ctx,max_tokens]=JSON.parse(id);
        Object.assign(s,{filters:{model,workload,ctx,max_tokens},recordPage:0});
        this.page('speculation');
        break;
      }
      case 'group-stats':{
        const g=study.groups.find(g=>g.first_id===id);
        if (g) this.detail(tr('Group measurements','分组测量'),groupDetails(g));
        break;
      }
      case 'pair':{
        const p=study.byPair.get(String(id));
        if (p) this.detail(tr('Matched A/B pair','A/B 配对详情'),html`
          ${pairDetails(p,study,timeline([study.byId.get(p.off_id),study.byId.get(p.on_id)]),this.visiblePairs)}
          ${rawBlock(study.byId.get(p.off_id),tr('Raw A request','A 请求记录'))}
          ${rawBlock(study.byId.get(p.on_id),tr('Raw B request','B 请求记录'))}`,true);
        break;
      }
      case 'record':{
        const r=study.byId.get(id);
        if (r) this.detail(tr('Request details','请求详情'),recordDetails(r));
        break;
      }
      case 'live-detail':{
        const r=s.liveRows[+id];
        if (r) this.detail(tr('Request details','请求详情'),recordDetails(asRecord(r),r));
        break;
      }
      case 'list-page':this.turnPage(b,Number(id));break;
      case 'record-page':
        s.recordPage=Number(id);
        this.render();
        this.find('[data-act=record-page]')?.parentNode.closest('section')?.scrollIntoView({block:'start'});
        break;
      case 'refresh-live':this.render();break;
      case 'task-export':{
        if (!this.mutable || !['csv','json'].includes(id)) return;
        const endpoint=id==='csv'?'/api/drafts.csv':'/api/drafts';
        const res=await fetch(endpoint,{cache:'no-store',redirect:'error',mode:'same-origin',signal:this.signal()});
        if (!res.ok) throw Error(tr('Unable to export task history','无法导出任务历史')+' · HTTP '+res.status);
        download(await res.blob(),'ollama-hud-tasks.'+id);
        break;
      }
      case 'refresh':
        if (this.mutable) {
          this.caps=await api('/capabilities',undefined,this.signal());
          this.headers=list(await api('/experiments',undefined,this.signal()));
          this.render();
        }
        break;
      case 'workloads':{
        const taskIds=list(this.caps.tasks).map(t=>t.id);
        s.editor.workloads=id==='clear'?[]:id==='core'?['copy','edit','free']:
          id==='strict'?['copy','edit','strict_copy','strict_edit']:
          taskIds.filter(k=>id==='edits'?k.startsWith('mutate_'):id==='plain'?k.startsWith('plain_'):id==='prefix'?k.startsWith('prefix_'):!/^(mutate|plain|prefix|strict)_/.test(k));
        if(id==='prefix') s.editor.contexts=[8192];
        if(id==='strict') s.editor.max_tokens=512;
        if(id==='plain') s.editor.max_tokens=256;
        this.keepFocus('[data-act=workloads][data-id="'+id+'"]');
        break;
      }
      case 'preview-tasks': {
        const tasks=list(this.caps.tasks).filter(t=>s.editor.workloads.includes(t.id));
        this.detail(tr('Synthetic prompts','合成提示词'),tasks.length ? tasks.map(t=>html`<h3>${label(t.id)}</h3><pre>${t.prompt}</pre>`) :
          note(tr('Choose at least one workload.','请至少选择一个任务。')));
        break;
      }
      case 'duration': {
        const duration=this.find('[name=duration_s]');
        duration.value=id;
        const budget=this.find('[name=budget_s]');
        if (budget.valueAsNumber<+id) budget.value=String(Number(id)+60);
        this.input(duration);
        break;
      }
      case 'reset-config':
        s.editor=template(this.caps,this.options.model,s.editor.mode);
        this.render();
        break;
      case 'copy-draft':await this.copy(JSON.stringify(readConfig(this.find('#launch')),null,2));break;
      case 'reuse':if (!this.combined) this.configure(e.config);break;
      case 'clone':case 'rerun':{
        const item=await api(pathFor(id),undefined,this.signal());
        const config={...item.config,name:item.name,description:item.description,notes:item.notes};
        if (action==='clone') {
          if (this.combined) {
            this.study=normalize(item);
            Object.assign(s,{sample:false,selectedId:item.id,filters:{},recordPage:0,timeA:null,timeB:null,comparison:null});
          }
          config.name=(item.name+tr(' · Copy',' · 副本')).slice(0,80);
          this.configure(config);
        } else {
          this.pendingRun=config;
          this.detail(tr('Rerun experiment','重新运行实验'),html`
            ${note(tr('This starts a new local run with the saved settings. Check that the model digests and environment still match.',
              '将按保存的设置新建本地运行。请检查模型摘要和环境是否仍然一致。'))}
            <pre>${JSON.stringify(config,null,2)}</pre>
            ${button('confirm-run',tr('Start new run','开始新运行'),'','run','primary')}`);
        }
        break;
      }
      case 'confirm-run':
        if (this.pendingRun) await this.start(this.pendingRun);
        this.pendingRun=null;
        break;
      case 'edit':this.detail(tr('Edit experiment','编辑实验'),editForm(header));break;
      case 'cancel':
        this.detail(tr('Cancel experiment?','取消实验？'),html`<p>${header?.name}</p>
          ${note(tr('Completed measurements will be retained.','已完成的测量数据会保留。'))}
          ${button('confirm-cancel',tr('Cancel experiment','取消实验'),id,'','danger')}`);
        break;
      case 'confirm-cancel':await this.control(id,'cancel');break;
      case 'pause':case 'resume':case 'favorite':case 'baseline':await this.control(id,action);break;
      case 'import':this.find('#import').click();break;
      case 'confirm-import':{
        const h=await this.post('/import',this.pendingImport);
        if (h) {
          this.pendingImport=null;
          this.headers=[h,...this.headers];
          await this.choose(h.id);
          this.toast(tr('Imported locally.','已导入本地。'));
        }
        break;
      }
      case 'template':s.editor=template(this.caps,this.options.model,id);this.page('new');break;
      case 'trial':this.detail(tr('Trial measurements','试验实测'),html`<pre>${JSON.stringify(e.tuning.candidates[+id],null,2)}</pre>`);break;
      case 'recommendation':if (e.tuning.verified) saveJson(e.tuning.recommended,'recommended');break;
      case 'demo-volume':{
        if (this.mutable || !s.sample || s.publishedId!==M2) break;
        const choice=list(e.demo_plans).find(p=>String(p.options.requests)===id);
        if (choice) {
          s.plan=choice;
          this.keepFocus('[data-act="demo-volume"][data-id="'+id+'"]');
        }
        break;
      }
      case 'save-plan':if (s.plan) saveJson(s.plan,'ollama-hud-plan');break;
      case 'plan-detail':case 'plan-retest':case 'save-retest':{
        const group=s.plan?.groups[+id];
        if (!group) break;
        const c=group.retest_config;
        const available=c && this.canRun && !issues(c,this.caps).length &&
          this.caps.models.some(m=>m.name===group.model && m.digest===group.digest);
        if (action==='plan-detail') this.detail(tr('Batch estimate','批次估算'),planDetail(group,id,available,e.config));
        if (action==='save-retest' && c) saveJson(c,'ollama-hud-retest');
        if (action==='plan-retest' && available) this.configure(c);
        break;
      }
      case 'copy-recommendation':if (e.tuning.verified) await this.copy(e.tuning.command);break;
      case 'apply-tuning':if (e.tuning.verified) this.configure(e.tuning.recommended);break;
      case 'comparison-json':case 'comparison-csv':{
        const result=s.comparison ?? e?.regression;
        if(!result)break;
        if(action==='comparison-json')saveJson(result,'ollama-hud-regression');
        else if(list(result.metrics).length)download(comparisonCsv(result),'ollama-hud-regression.csv','text/csv;charset=utf-8');
        break;
      }
      case 'export':this.detail(tr('Export experiment','导出实验'),exportDialog(study,this.mutable && !s.sample && !this.combined));break;
      case 'save-json':saveJson(e,'ollama-hud-'+e.id);break;
      case 'save-raw':
        if (this.mutable && !s.sample && !this.combined) {
          const raw=await api(pathFor(e.id)+'/raw',undefined,this.signal());
          download(raw,'ollama-hud-'+e.id+'-raw.json','application/json;charset=utf-8');
        }
        break;
      case 'save-csv':{
        const content=s.sample || this.combined ? csv(study) : await api(pathFor(e.id)+'/csv',undefined,this.signal());
        download(content,'ollama-hud-'+e.id+'.csv','text/csv;charset=utf-8');
        break;
      }
      case 'save-config':if (!this.combined) saveJson(e.config,'experiment');break;
      case 'save-html':download(report(study),'ollama-hud-'+e.id+'.html','text/html;charset=utf-8');break;
      case 'copy-command':await this.copy('ollama-hud lab --config experiment.json');break;
      case 'copy-config':await this.copy(JSON.stringify(e.config,null,2));break;
      case 'help':this.detail(tr('Using Research Lab','使用研究实验室'),help());break;
    }
  }
}

function help() {
  return html`${kv([
    ['Alt + L',tr('Open or close Research Lab. Esc closes the top dialog.','打开或关闭研究实验室。Esc 关闭最上层对话框。')],
    ['← → / Home / End',tr('Focus a chart point and move between measurements, including overlapping points. Press Enter to inspect a record.',
      '聚焦图表点后切换数据，包含重合的点。按回车查看记录。')],
    [tr('Zoom','缩放'),tr('Use the chart controls or set an exact horizontal range. Reset restores the full domain.','使用图表按钮或指定横轴范围。重置可恢复完整范围。')],
    [tr('Attribution','归属'),tr('Draft counts belong to a specific runner task or an exclusive measurement interval. Missing and ambiguous data stay N/A.',
      '草稿计数必须来自明确的运行器任务或独占测量区间。缺失或归属不明的数据均保留为 N/A。')],
    [tr('Acceptance','采纳率'),tr('Accepted ÷ proposed. No proposals means no rate. Contribution requires evidence of final output membership.',
      '采纳数 ÷ 提出数。无候选时采纳率无定义。贡献率需确认采纳 token 进入最终输出。')],
    [tr('Timing','计时'),tr('A wall time ÷ B wall time measures elapsed speedup. Decode throughput uses B tok/s ÷ A tok/s. TTFT is measured separately.',
      'A 耗时 ÷ B 耗时为端到端加速比。B 解码速率 ÷ A 解码速率为解码加速比。首 token 延迟单独测量。')],
    [tr('Samples','样本'),tr('A valid pair shares the scheduler identity, model, task and settings. Inspect the exclusion list before drawing conclusions.',
      '有效配对具有相同的调度配对标识、模型、任务与可比设置。下结论前请检查排除原因。')],
    [tr('Data scope','数据范围'),tr('Filters select groups on a page. Exports contain the full experiment. Published measurements are labeled and never merged with local history.',
      '筛选按当前页面选择分组。导出包含完整实验。已发布的测量数据单独标注，不会与本地历史合并。')]
  ])}`;
}
