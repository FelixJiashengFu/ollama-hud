// Offline SVG charts share the same renderer for display, PNG, SVG and HTML.
// Values, axis limits and tooltips always refer to the original measurements.
import {html, tr, tool, panel, num, empty, button, integer} from './ui.mjs';
import {finite, unique} from './data.mjs';

export const green = '#73f5bc', blue = '#81d8ff', coral = '#ff998c', gold = '#ffd383';
export const palette = [green,blue,gold,'#f5a7de','#b3b8ff',coral,'#5addd8','#e5ef8e','#a1deff','#ffaf72',
  '#9ceb64','#43bde9','#ffdb52','#e995fc','#b99cfc','#ff7985','#a8f8e2','#b8dd96'];
const bg = '#0b171b', grid = '#284047', muted = '#abc2c7', text = '#e2eeef';
const textFont = 'system-ui, Segoe UI, sans-serif';
const mono = 'Cascadia Mono, Consolas, monospace';

function clip(text,max) {
  const chars = Array.from(String(text));
  let length=0;
  for (let i=0;i<chars.length;i++) {
    length+=chars[i].codePointAt(0)>255?1.8:1;
    if (length>max) return chars.slice(0,i).join('')+'…';
  }
  return chars.join('');
}
const nice = (x,step=1) => num(x,Math.min(5,Math.max(0,1-Math.floor(Math.log10(step)))));
const alpha = (min,max,value) => Math.min(max,Math.max(min,value));
const inside = (domain,x) => finite(x) && x>=domain[0] && x<=domain[1];
function extent(values,lowerBound=false) {
  const a=values.filter(finite);
  if (!a.length) return [0,1];
  let low=Math.min(...a),high=Math.max(...a);
  const pad=(high-low || Math.abs(high) || 1)*.085;
  if (low>=0) low=lowerBound?0:Math.max(0,low-pad); else low-=pad;
  return [low,high+pad];
}
export function ticks([low,high],limit=5) {
  const step = (high-low)/limit;
  if (!(step>0) || !finite(step)) return [];
  const mag=10**Math.floor(Math.log10(step));
  const inc=([1,2,2.5,5,10].find(k=>k*mag>=step) ?? 10)*mag;
  const start=Math.ceil(low/inc-1e-9)*inc,output=[];
  for (let i=0;i<=limit+1;i++) {
    const n = start+i*inc;
    if (n>high+inc*1e-9) break;
    output.push([Math.abs(n)<inc*1e-9?0:n,inc]);
  }
  return output;
}
export function domain(spec) {
  return spec.range ?? extent(spec.points.map(p=>p.x));
}
function symbol(type,x,y,c,size=4.5) {
  const d=size;
  switch (type%6) {
    case 1: return html`<path fill="${c}" d="M${x} ${y-d-1}l${d+1} ${d+1} -${d+1} ${d+1} -${d+1} -${d+1}Z"/>`;
    case 2: return html`<rect x="${x-d}" y="${y-d}" width="${2*d}" height="${2*d}" fill="${c}"/>`;
    case 3: return html`<path d="M${x} ${y-d-1}l${d+1} ${d*2+1}h-${2*d+2}Z" fill="${c}"/>`;
    case 4: return html`<path d="M${x-d} ${y}h${2*d}M${x} ${y-d}v${2*d}" stroke="${c}" stroke-width="3"/>`;
    case 5: return html`<circle cx="${x}" cy="${y}" r="${d}" fill="${bg}" stroke="${c}" stroke-width="2"/>`;
    default: return html`<circle cx="${x}" cy="${y}" r="${d}" fill="${c}"/>`;
  }
}
function target(p,index,contents,initial) {
  return html`<g data-node="${index}" role="${p.act ? 'button' : 'img'}" tabindex="${initial?0:-1}"
    aria-label="${[p.title,p.detail].filter(Boolean).join(' · ')}">${contents}</g>`;
}
const labelTick = (v,step,format) => format ? format(v) : nice(v,step);
function xy(spec,width,height,range) {
  const points=spec.points.map((p,i)=>({...p,i})).filter(p=>inside(range,p.x) && finite(p.y));
  const values=points.map(p=>p.y);
  if (spec.one) values.push(1, .95, 1.05);
  const yRange=spec.yRange ?? extent(values,spec.zero);
  const small=width<450;
  const yt=ticks(yRange,5),xt=ticks(range,Math.max(3,Math.min(10,Math.floor((width-70)/65))));
  const left=Math.max(42,...yt.map(([v,s])=>labelTick(v,s,spec.yTick).length*7+14));
  const right=width-24,top=32,bottom=height-43;
  const x = n=>left+(n-range[0])*(right-left)/(range[1]-range[0]);
  const y = n=>bottom-(n-yRange[0])*(bottom-top)/(yRange[1]-yRange[0]);
  const bracket=spec.bracket?.map(v=>alpha(left,right,x(v)));
  const showBracket=bracket?.length===2 && bracket[1]>bracket[0];
  const paths = spec.lines ? unique(points.map(p=>p.series ?? '')).map(series=>{
    const line=points.filter(p=>(p.series ?? '')===series).sort((a,b)=>a.x-b.x);
    return html`<polyline points="${line.map(p=>x(p.x)+','+y(p.y)).join(' ')}" fill="none" stroke="${line[0].color ?? blue}" opacity=".65" stroke-width="1.5"/>`;
  }) : '';
  const guide=spec.one ? html`
    <rect x="${left}" y="${top}" width="${right-left}" height="${y(1)-top}" fill="${green}" opacity=".038"/>
    <rect x="${left}" y="${y(1)}" width="${right-left}" height="${bottom-y(1)}" fill="${coral}" opacity=".065"/>
    <path d="M${left} ${y(1)}H${right}" stroke="#d8eae3" stroke-width="1.25" stroke-dasharray="6 4"/>
    <text x="${left-8}" y="${y(1)+4}" text-anchor="end" fill="${text}" font-weight="bold">1.0×</text>` : '';
  return html`
    <text x="${left}" y="17" fill="${text}" font-family="${textFont}" font-size="12" font-weight="600">${spec.yLabel}</text>
    ${spec.one && html`<g text-anchor="end" font-family="${textFont}">
    <text x="${right}" y="17" fill="${green}">${tr('↑ Faster','↑ 加速')}</text>
    <text x="${right-(small?58:70)}" y="17" fill="${coral}">${tr('↓ Slower','↓ 减速')}</text></g>`}
    ${yt.filter(([v])=>!spec.one || Math.abs(y(v)-y(1))>13).map(([v,s])=>html`
      <path d="M${left} ${y(v)}H${right}" stroke="${grid}"/>
      <text x="${left-8}" y="${y(v)+4}" text-anchor="end">${labelTick(v,s,spec.yTick)}</text>`)}
    ${xt.map(([v,s])=>html`
      <path d="M${x(v)} ${top}V${bottom}" stroke="${grid}" stroke-dasharray="2 4"/>
      <text x="${x(v)}" y="${bottom+18}" text-anchor="middle">${labelTick(v,s,spec.xTick)}</text>`)}
    <path d="M${left} ${top}V${bottom}H${right}" stroke="#516e75" fill="none"/>
    <text x="${(left+right)/2}" y="${height-5}" text-anchor="middle" font-family="${textFont}" font-size="12" fill="${text}">${spec.xLabel}</text>
    ${guide}
    ${showBracket && html`<rect x="${bracket[0]}" y="${top}" width="${bracket[1]-bracket[0]}" height="${bottom-top}" fill="${gold}" fill-opacity=".1" stroke="${gold}" stroke-dasharray="4 4"><title>${spec.bracketLabel ?? tr('Observed break-even interval','实测盈亏平衡区间')}</title></rect>`}
    ${paths}
    ${points.map((p,index)=>{
      const cx=x(p.x),cy=y(p.y);
      return target(p,p.i,html`${spec.stems && html`<path d="M${cx} ${bottom}V${cy}" stroke="${p.color ?? green}" stroke-width="3"/>`}
        <circle class="halo" cx="${cx}" cy="${cy}" r="9" fill="transparent"/>
        <g stroke="${bg}" stroke-width="1" opacity=".93">${symbol(p.shape,cx,cy,p.color ?? green,spec.lines?3.2:5)}</g>`,index===0);
    })}
    ${!points.length && html`<text x="${(left+right)/2}" y="${height*.4}" text-anchor="middle">${tr('No points in range','范围内没有数据')}</text>`}`;
}

function bars(spec,width,height,range) {
  const start=range[0]-1;
  const rows=spec.points.slice(start,range[1]);
  const total = row => row.values.reduce((a,b)=>finite(b)?(spec.stack?a+b:Math.max(a,b)):a,0);
  const max=Math.max(1e-8,...rows.map(total),spec.one?1:0);
  const top=spec.one?17:0;
  const rowH=(height-30-top)/rows.length,left=Math.min(160,width*.32),w=width-left-73;
  const x=n=>n/max*w;
  return html`
    ${spec.one && html`<line x1="${left+x(1)}" x2="${left+x(1)}" y1="${top}" y2="${height-26}" stroke="${muted}" stroke-dasharray="3 3"/>`}
    ${rows.map((row,i)=>{
      const y=top+i*rowH+rowH/2, size=spec.stack?17:row.values.length===1?10:7;
      let offset=0;
      const marks = row.values.map((v,j)=>{
        if (!finite(v) || v<0) return '';
        const color=row.colors?.[j] ?? spec.legend?.[j]?.color ?? green;
        const yy=spec.stack?y-size/2:y+(j-(row.values.length-1)/2)*(size+3)-size/2;
        const mark = html`<rect x="${left+offset}" y="${yy}" width="${x(v)}" height="${size}" rx="1" fill="${color}"/>
          ${spec.stack && x(v)>48 && html`<text x="${left+offset+x(v)/2}" y="${yy+size/2+4}" fill="${bg}" text-anchor="middle" font-weight="bold">${integer(v)}</text>`}
          ${!spec.stack && html`<text x="${left+x(v)+5}" y="${yy+size/2+3.5}" fill="${color}">${spec.format?.(v) ?? num(v)}</text>`}`;
        if (spec.stack) offset+=x(v);
        return mark;
      });
      return target(row,start+i,html`<rect class="halo" x="1" y="${y-rowH/2+2}" width="${width-2}" height="${rowH-4}" fill="transparent"/>
        <text x="${left-8}" text-anchor="end" y="${y+4}" font-family="${textFont}" fill="${text}" font-size="12">${clip(row.label,left/7.7)}</text>
        <path d="M${left} ${y}h${w}" stroke="${grid}" stroke-width="1"/>${marks}
        ${spec.stack && html`<text x="${left+offset+6}" y="${y+4}" fill="${text}">${integer(total(row))}</text>`}`,i===0);
    })}
    <text x="${left}" y="${height-8}" font-family="${textFont}">${spec.xLabel}</text>
    ${spec.one && html`<text x="${left+x(1)}" y="12" text-anchor="middle" fill="${muted}">1.0×</text>`}
  `;
}
function key(spec,width) {
  if (!spec.legend?.length) return {h:0,body:''};
  let x=10,y=18;
  const items=spec.legend.map(row=>{
    const part=clip(row.label,(width-30)/7.4);
    const w=Array.from(part).reduce((n,c)=>n+(c.codePointAt(0)>255?12:7),34);
    if (x>10 && x+w>width) { x=10; y+=22; }
    const item=html`${symbol(row.shape,x+4,y-4,row.color,4)}
      <text x="${x+16}" y="${y}">${part}</text>`;
    x+=w;
    return item;
  });
  return {h:y+14,body:html`<g font-family="${textFont}" font-size="12">${items}</g>`};
}

export function svg(spec,options={}) {
  const {width=800,heading=false,large=false}=options;
  const bar=spec.type==='bar';
  const range=options.range ?? (bar?[1,Math.min(12,spec.points.length)]:domain(spec));
  const h=bar?(range[1]-range[0]+1)*(spec.one && spec.points.length>10?29:spec.stack || spec.points[0].values.length===1?32:42)+30+(spec.one?17:0)
    : large?480:(spec.height ?? (width>500?306:285));
  const legend=key(spec,width),top=heading?48:0;
  const height=h+top+legend.h;
  return html`<svg xmlns="http://www.w3.org/2000/svg" width="${width}" height="${height}" viewBox="0 0 ${width} ${height}" role="group" aria-label="${spec.title}" fill="${muted}" font-family="${mono}" font-size="11">
    <title>${spec.title}</title><desc>${spec.subtitle}</desc>
    <rect width="${width}" height="${height}" fill="${bg}"/>
    ${heading && html`<text x="12" y="26" fill="${text}" font-size="17" font-family="${textFont}" font-weight="bold">${clip(spec.title,(width-30)/11)}</text>
      <text x="12" y="43" fill="${muted}" font-family="${textFont}">${clip(spec.subtitle || 'Ollama HUD',(width-30)/6.5)}</text>`}
    <g transform="translate(0 ${top})">${bar?bars(spec,width,h,range):xy(spec,width,h,range)}</g>
    <g transform="translate(0 ${top+h})">${legend.body}</g>
  </svg>`;
}

// The registry belongs to a visible page. No listeners, animation loops or
// polling for a closed workspace or an inactive visualization.
export function registry() {
  const items=[];
  function chart(spec) {
    const bar=spec.type==='bar';
    const points=spec.points.filter(p=>bar?p.values.some(n=>finite(n) && n>=0):finite(p.x)&&finite(p.y));
    const id=String(items.length);
    items.push({...spec,points});
    if (!points.length) return panel(spec.title,empty('N/A',spec.reason ??
      tr('No measured values for both axes.','缺少横纵轴对应的实测值。')),spec.subtitle);
    const expand=tool('enlarge',tr('Expand chart','放大图表'),'expand',id);
    return panel(spec.title,frame(items[+id],id),spec.subtitle,
      [!bar && tool('zoom',tr('Zoom in','放大范围'),'new',id),!bar && tool('unzoom',tr('Zoom out','缩小范围'),'minus',id),
       !bar && tool('reset-chart',tr('Reset range','重置范围'),'reset',id),expand], 'chart-panel');
  }
  return {items,chart};
}
export function frame(spec,id,full=false) {
  const bar=spec.type==='bar',pages=bar && spec.points.length>12;
  const range=bar?'':domain(spec);
  const rangeInputs=bar ? '' : html`<details class="range"><summary>${tr('X range','横轴范围')}</summary>
    <form data-range="${id}"><label>${tr('From','起点')}<input type="number" step="any" name="lo" required value="${range[0]}"></label>
    <label>${tr('To','终点')}<input type="number" step="any" name="hi" required value="${range[1]}"></label>
    <button>${tr('Apply','应用')}</button></form></details>`;
  return html`<div class="chart" data-chart="${id}" data-full="${full}">
    <div class="plot"></div>
    ${!full && spec.after}
    <div class="chart-tail">
      ${pages && html`<span class="tools">${button('prev-rows',tr('Previous','上一页'))}<span class="page"></span>${button('next-rows',tr('Next','下一页'))}</span>`}
      ${rangeInputs}
      <span class="subtle">${integer(spec.points.length)} ${tr(spec.points.length===1?'point':'points','个数据点')}</span>
      <span class="tools export">${button('svg','SVG',id,'download','quiet')}${button('png','PNG',id,'download','quiet')}</span>
    </div></div>`;
}

export function zoom(base,current,k,anchor) {
  const width=alpha((base[1]-base[0])*.01,base[1]-base[0],(current[1]-current[0])*k);
  const mid=finite(anchor)?anchor:(current[0]+current[1])/2;
  const start=alpha(base[0],base[1]-width,mid-width/2);
  return [start,start+width];
}
function initialRange(spec) {
  return spec.type==='bar'?[1,Math.min(12,spec.points.length)]:domain(spec);
}

export class Charts {
  constructor(root,activate,save,expand) {
    this.root=root;
    this.activate=activate;
    this.save=save;
    this.expand=expand;
    this.observer=new ResizeObserver(entries=>{
      for (const entry of entries) {
        const el=entry.target;
        const width=Math.floor(entry.contentRect.width);
        if (width>0 && width!==el._width && el.isConnected) {
          el._width=width;
          this.draw(el.closest('.chart'));
        }
      }
    });
    root.addEventListener('pointerover',e=>this.inspect(e));
    root.addEventListener('focusin',e=>this.inspect(e));
    root.addEventListener('pointerout',e=>this.leave(e));
    root.addEventListener('focusout',e=>this.leave(e));
    root.addEventListener('keydown',e=>this.key(e));
    root.addEventListener('click',e=>this.click(e));
    root.addEventListener('submit',e=>this.setRange(e));
  }
  reset() { this.observer.disconnect(); this.hide(); }
  mount(scope,items,range) {
    for (const frame of scope.querySelectorAll('.chart')) {
      frame._spec=items[+frame.dataset.chart];
      frame._range=range ?? initialRange(frame._spec);
      this.observer.observe(frame.querySelector('.plot'));
    }
  }
  unmount(scope) {
    for (const node of scope.querySelectorAll('.plot')) this.observer.unobserve(node);
    this.hide();
  }
  draw(frame) {
    if (!frame?._spec) return;
    this.hide();
    const plot=frame.querySelector('.plot'),spec=frame._spec,range=frame._range;
    plot.innerHTML=svg(spec,{width:Math.max(plot._width||320,230),range,large:frame.dataset.full==='true'});
    for (const [i,value] of range.entries()) {
      const input=frame.querySelector(i?'input[name=hi]':'input[name=lo]');
      if (input && input!==this.root.activeElement) input.value=Number(value.toPrecision(10)).toString();
    }
    const page=frame.querySelector('.page');
    if (page) {
      page.textContent=range.join('–')+' / '+spec.points.length;
      frame.querySelector('[data-act="prev-rows"]').disabled=range[0]===1;
      frame.querySelector('[data-act="next-rows"]').disabled=range[1]>=spec.points.length;
    }
  }
  setRange(event) {
    const form=event.target.closest('[data-range]');
    if (!form) return;
    event.preventDefault();
    const frame=form.closest('.chart'),base=domain(frame._spec);
    const lo=form.elements.lo.valueAsNumber,hi=form.elements.hi.valueAsNumber;
    const range=[Math.max(base[0],lo), Math.min(base[1],hi)];
    if (!(range[1]-range[0] > (base[1]-base[0])*1e-8)) {
      const field=form.elements.hi;
      field.setCustomValidity(tr('Choose an increasing range inside this chart.','请选择图表内从小到大的范围。'));
      field.reportValidity();
      field.setCustomValidity('');
      return;
    }
    frame._range=range;
    this.draw(frame);
  }
  click(event) {
    const p=event.target.closest('[data-node]');
    if (p) {
      const item=p.closest('.chart')._spec.points[+p.dataset.node];
      if (item.act) this.activate(item.act,item.id);
      return;
    }
    const b=event.target.closest('[data-act]');
    if (!b || !['zoom','unzoom','reset-chart','enlarge','prev-rows','next-rows','svg','png'].includes(b.dataset.act)) return;
    const frame=b.closest('.chart') ?? b.closest('.chart-panel')?.querySelector('.chart');
    if (!frame) return;
    const spec=frame._spec,range=frame._range,base=initialRange(spec);
    switch (b.dataset.act) {
      case 'enlarge': this.expand(spec,range);return;
      case 'svg':case 'png':
        this.save(spec,svg(spec,{width:1120,heading:true,large:true,range}),b.dataset.act);
        return;
      case 'zoom': case 'unzoom':
        frame._range=zoom(base,range,b.dataset.act==='zoom'?.5:2,frame._inspection?.x);
        break;
      case 'reset-chart':frame._range=base;break;
      default: {
        const start=range[0]+(b.dataset.act==='prev-rows'?-12:12);
        frame._range=[start,Math.min(start+11,spec.points.length)];
      }
    }
    this.draw(frame);
  }
  key(e) {
    const node=e.target.closest('[data-node]');
    if (!node) return;
    if (['Enter',' '].includes(e.key)) {
      e.preventDefault();
      node.dispatchEvent(new MouseEvent('click',{bubbles:true,composed:true}));
      return;
    }
    if (!['ArrowRight','ArrowLeft','ArrowDown','ArrowUp','Home','End'].includes(e.key)) return;
    const nodes=[...node.closest('svg').querySelectorAll('[data-node]')];
    const index=nodes.indexOf(node);
    let next=e.key==='Home'?0:e.key==='End'?nodes.length-1:index+(['ArrowRight','ArrowDown'].includes(e.key)?1:-1);
    next=alpha(0,nodes.length-1,next);
    e.preventDefault();
    node.tabIndex=-1;
    nodes[next].tabIndex=0;
    nodes[next].focus();
  }
  inspect(e) {
    const node=e.target.closest('[data-node]');
    if (!node || node===this.highlighted) return;
    this.hide();
    const frame=node.closest('.chart'),item=frame._spec.points[+node.dataset.node];
    this.highlighted=node;
    frame._inspection=item;
    if (item.link!=null) {
      for (const f of this.root.querySelectorAll('.chart')) {
        if (!f._spec) continue;
        for (const mark of f.querySelectorAll('[data-node]')) {
          if (f._spec.points[+mark.dataset.node]?.link===item.link) mark.classList.add('linked');
        }
      }
    }
    node.classList.add('linked');
    const dialog=node.closest('dialog');
    const tip=document.createElement('div');
    tip.className='tooltip';
    tip.setAttribute('role','tooltip');
    tip.innerHTML=html`<b>${item.title}</b><span>${item.detail}</span>${item.act && html`<small>${tr('Click or Enter to inspect','点击或按回车查看记录')}</small>`}`;
    (dialog??this.root).append(tip);
    this.tip=tip;
    const pos=node.getBoundingClientRect(),bounds=tip.getBoundingClientRect();
    tip.style.left=alpha(8,innerWidth-bounds.width-8,(pos.left+pos.right)/2-bounds.width/2)+'px';
    tip.style.top=(pos.top>bounds.height+12?pos.top-bounds.height-10:Math.min(pos.bottom+10,innerHeight-bounds.height-8))+'px';
  }
  leave(e) {
    if (this.highlighted && e.target.closest('[data-node]')===this.highlighted &&
      (!(e.relatedTarget instanceof Node) || !this.highlighted.contains(e.relatedTarget))) this.hide();
  }
  hide() {
    if (!this.tip) return;
    this.tip.remove();
    this.tip=null;
    this.highlighted=null;
    for (const el of this.root.querySelectorAll('.linked')) el.classList.remove('linked');
  }
}
