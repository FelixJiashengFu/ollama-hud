'use strict';
const {app, BrowserWindow, WebContentsView, Menu, ipcMain, shell, dialog, session} = require('electron');
const fs = require('node:fs');
const path = require('node:path');
const os = require('node:os');
const {setTimeout:delay} = require('node:timers/promises');
const {startEngine} = require('./engine.cjs');
const {valid, preferences, externalLink, ollamaPath, modelPath, isModels, argumentsFor, launchMode} = require('./config.cjs');

const smoke = process.env.HUD_DESKTOP_SMOKE;
if (smoke) app.setPath('userData',fs.mkdtempSync(path.join(os.tmpdir(),'hud-check-')));
const userData = app.getPath('userData');
const prefsFile = path.join(userData,'desktop.json');
const settings = preferences(prefsFile);
const resources = path.join(process.resourcesPath,'hud');
const offline = path.join(process.resourcesPath,'offline');
const bundled = isModels(path.join(offline,'models'));
const binary = path.join(resources, process.platform==='win32' ? 'ollama-hud.exe' : 'ollama-hud');
const secure = {nodeIntegration:false,contextIsolation:true,sandbox:true,webSecurity:true,webviewTag:false};
let win, view, engine, controller, quitting=false, stopped=false, busy=false;
let openBrowserOnce = !smoke && app.commandLine.hasSwitch('open-browser');
let state = {mode:'replay',status:'starting',message:'',version:app.getVersion(),bundled};
let lang = settings.language || 'en';
const tr = (en,zh) => lang === 'zh' ? zh : en;
const save = () => {
  try { fs.writeFileSync(prefsFile,JSON.stringify(settings),{mode:0o600}); }
  catch { /* A read-only profile does not prevent a session. */ }
};
function send(update = {}) {
  state={...state,...update,lang};
  if (win && !win.isDestroyed()) win.webContents.send('state',state);
}

function resize() {
  if (!view) return;
  const [width,height]=win.getContentSize();
  view.setBounds({x:0,y:48,width,height:Math.max(1,height-48)});
}
function closeView() {
  if (!view) return;
  const current=view;
  view=null;
  if (!win.isDestroyed()) win.contentView.removeChildView(current);
  if (!current.webContents.isDestroyed()) current.webContents.close();
}

function newView(url) {
  view = new WebContentsView({webPreferences:{
    ...secure,preload:path.join(__dirname,'prefs.cjs'),partition:'hud',backgroundThrottling:!smoke,
    additionalArguments:['--hud-language='+lang,'--hud-layout='+(settings.layout || 'cockpit')]
  }});
  win.contentView.addChildView(view);
  view.setVisible(false);
  resize();
  const contents=view.webContents;
  const outside=target => {
    const link=externalLink(target);
    if (link) shell.openExternal(link).catch(()=>{});
  };
  contents.setWindowOpenHandler(({url:target})=>{ outside(target); return {action:'deny'}; });
  contents.on('will-navigate',(event,target)=>{
    if (target !== url) { event.preventDefault(); outside(target); }
  });
  contents.on('will-redirect',e=>e.preventDefault());
  contents.on('render-process-gone',()=>{
    if (!quitting && view?.webContents===contents) {
      closeView();
      send({status:'error',message:tr('The dashboard stopped. Try restarting.','界面已停止，请重启引擎。')});
    }
  });
  return contents;
}

async function smokeResult(contents, health, mode) {
  const replay=mode==='replay';
  if (replay) await contents.executeJavaScript(`new Promise((resolve,reject)=>{
    let n=0;
    const timer=setInterval(()=>{
      const button=document.querySelector('#play-peak:not([hidden])');
      if (button && !button.disabled) { clearInterval(timer); button.click(); resolve(true); }
      else if (++n>100) {clearInterval(timer);reject(new Error("Replay did not initialize"));}
    },100);
  })`);
  for (let i=0;i<100;i++) {
    const ready=await contents.executeJavaScript(
      replay ? "document.body.dataset.mode === 'replay' && !!document.querySelector('#play-peak:not([hidden])') && document.querySelector('#sum-tps')?.textContent.includes('20.6')" :
        "document.body.dataset.mode === 'live' && !!document.querySelector('#lab-ab:not([hidden])')"
    );
    if (ready) {
      // Exercise the actual packaged dynamic modules, CSS and measured sample.
      await contents.executeJavaScript(`document.querySelector('#lab-btn:not([hidden])').click()`);
      let points=0;
      for (let attempt=0;attempt<160&&!points;attempt++){
        points=await contents.executeJavaScript(
          "document.querySelector('#lab-dialog[open] #lab-host')?.shadowRoot?.querySelector('.plot')?.querySelectorAll('[data-node]').length || 0"
        );
        if (!points) await delay(100);
      }
      if (!points) throw new Error('Research Lab did not render its recorded A/B points');
      // Optional local acceptance artifact. Capture this isolated test view
      // only, before any menu selection or model inference.
      if (app.commandLine.hasSwitch('smoke-capture')) {
        await delay(450);
        const frame=await contents.capturePage();
        if (frame.isEmpty()) throw new Error('Empty Lab capture');
        fs.writeFileSync(smoke+'.png',frame.toPNG(),{flag:'wx'});
      }
      // Traverse the secondary samples in the packaged, offline renderer.
      const controls=await contents.executeJavaScript(`(async()=>{
        const lab=document.querySelector('#lab-host').shadowRoot;
        const count=()=>lab.querySelector('.plot')?.querySelectorAll('[data-node]').length;
        async function select(key,id,expected) {
          const control=lab.querySelector('[data-key='+key+']');
          control.value=id;
          control.dispatchEvent(new Event('change',{bubbles:true}));
          for(let i=0;i<100;i++){
            await new Promise(resolve=>setTimeout(resolve,75));
            const field=lab.querySelector('[data-key='+key+']');
            if(field?.value===id && !field.disabled && count()===expected &&
               (id!=='~format'||lab.querySelector('.body').textContent.includes('5.809')))return count();
          }
          throw new Error('Offline study control did not refresh');
        }
        const input=await select('experiment','~inputs',24);
        const edits=await select('experiment','~edits',42);
        const rejected=await select('experiment','~rejected',48);
        const format=await select('experiment','~format',24);
        const checked=await select('filter-checked','tasks',12);
        return {input,edits,rejected,format,checked};
      })()`);
      fs.writeFileSync(smoke,JSON.stringify({ok:true,mode,version:health.version,points,controls}),{flag:'wx'});
      app.quit();
      return;
    }
    await delay(100);
  }
  throw new Error('Dashboard did not paint: ' + await contents.executeJavaScript("[document.hidden,document.body.dataset.mode,document.querySelector('#sum-tps')?.textContent].join('/')"));
}

async function switchMode(mode, remember=true) {
  if (busy || quitting || !valid.mode.includes(mode)) return;
  busy=true;
  controller=new AbortController();
  const current=controller;
  const {signal}=current;
  send({mode,status:'starting',message:tr('Starting the local dashboard…','正在启动本地座舱…')});
  closeView();
  let reason='';
  try {
    await engine?.stop();
    engine=null;
    const opts={resources,userData};
    if (mode==='local' || mode==='spec') {
      opts.binary=ollamaPath(offline);
      if (!opts.binary) {
        reason=tr('Install Ollama or connect to a running server. Offline replay is available.','请安装 Ollama 或连接已有服务。也可以直接使用离线回放。');
        throw new Error('Missing Ollama');
      }
      opts.models=await modelPath(offline,userData,settings.models);
      if (!isModels(opts.models)) {
        reason=tr('Choose an Ollama models directory containing manifests and blobs.','请选择包含 manifests 和 blobs 的 Ollama 模型目录。');
        throw new Error('Missing models');
      }
    }
    signal.throwIfAborted();
    engine=await startEngine({binary,cwd:resources,args:argumentsFor(mode,opts),signal,
      onExit:()=>{
        if (quitting || controller!==current) return;
        closeView();
        send({status:'error',message:tr('Engine stopped. Restart or select another mode.','引擎已停止。请重启或切换模式。')});
      }
    });
    signal.throwIfAborted();
    const {url,health}=engine;
    const contents=newView(url);
    await contents.loadURL(!smoke && app.commandLine.hasSwitch('research') ? url+'#research' : url);
    signal.throwIfAborted();
    view.setVisible(true);
    if (!smoke) contents.focus();
    if (openBrowserOnce) {
      openBrowserOnce=false;
      openLabBrowser();
    }
    if (remember) {
      settings.mode=mode;
      save();
    }
    send({status:'ready',version:health.version,message:mode==='replay' ? 'Gemma 4 · RTX 2080' :
      mode==='attach' ? '127.0.0.1:11434' : tr('4 slots · Local only','4 个槽位 · 仅本机')});
    if (smoke) await smokeResult(contents,health,mode);
  } catch(error) {
    closeView();
    await engine?.stop();
    engine=null;
    if (!quitting) {
      send({status:'error',message:reason||tr('Unable to start. Verify your model folder or try replay.','启动失败。请检查模型目录，或尝试离线回放。')});
      if(smoke) { console.error(error.message); app.quit(); }
    }
  } finally { busy=false; }
}

async function chooseFolder() {
  const result=await dialog.showOpenDialog(win,{properties:['openDirectory'],title:tr('Ollama model folder','选择 Ollama 模型目录')});
  if(result.canceled || quitting) { send(); return; }
  if (!isModels(result.filePaths[0])) {
    await dialog.showMessageBox(win,{type:'warning',message:tr('Select the models folder containing manifests and blobs.','请选择含 manifests 和 blobs 的 models 文件夹。')});
    send();
    return;
  }
  settings.models=result.filePaths[0];
  save();
  await switchMode(state.mode==='spec'?'spec':'local');
}

// Only the validated, owned Rust listener from startEngine can be opened.
// No URL or filesystem path is accepted from the web renderer.
function openLabBrowser() {
  if (engine && /^http:\/\/127\.0\.0\.1:\d{1,5}\/$/.test(engine.url)) {
    shell.openExternal(engine.url+'#research').catch(()=>{
      dialog.showErrorBox('Ollama HUD',tr('Could not open the browser.','无法打开浏览器。'));
    });
  }
}
async function action(op) {
  if (busy || quitting) { send(); return; }
  if (op==='choose') return chooseFolder();
  if (op==='reset') {
    delete settings.models;
    save();
    return switchMode('local');
  }
  return switchMode(op==='restart' ? state.mode : op);
}

function menu() {
  const mac=process.platform==='darwin';
  const option=(label,op,accelerator)=>({label,accelerator,click:()=>action(op)});
  Menu.setApplicationMenu(Menu.buildFromTemplate([
    ...(mac?[{role:'appMenu'}]:[]),
    {label:tr('Engine','引擎'),submenu:[
      option(tr('Local engine','本机引擎'),'local','CmdOrCtrl+1'),
      option(tr('Speculative decoding','投机解码'),'spec','CmdOrCtrl+2'),
      option(tr('Running Ollama','已有 Ollama'),'attach','CmdOrCtrl+3'),
      option(tr('Offline replay','离线回放'),'replay','CmdOrCtrl+4'),
      {type:'separator'},
      option(tr('Choose model folder…','选择模型库…'),'choose'),
      option(tr('Restore default model folder','恢复默认模型库'),'reset'),
      option(tr('Restart engine','重启引擎'),'restart','CmdOrCtrl+Shift+R'),
      ...(!mac?[{role:'quit'}]:[])
    ]},
    {role:'editMenu'},
    {label:tr('View','显示'),submenu:[
      {label:tr('Open Research Lab in browser','在浏览器中打开研究实验室'),accelerator:'CmdOrCtrl+Shift+L',click:openLabBrowser},
      {type:'separator'},{role:'resetZoom'},{role:'zoomIn'},{role:'zoomOut'},{role:'togglefullscreen'}]},
    {role:'windowMenu'}
  ]));
}

async function launch() {
  if (!settings.language) lang = bundled || app.getLocale().startsWith('zh') ? 'zh':'en';
  const hudSession=session.fromPartition('hud');
  hudSession.setPermissionRequestHandler((_web,_name,respond)=>respond(false));
  hudSession.setPermissionCheckHandler(()=>false);
  hudSession.on('will-download',(event,item,source)=>{
    const origin=engine && new URL(engine.url).origin;
    if(!view || view.webContents!==source || !origin || !item.getURL().startsWith('blob:'+origin+'/')
      || !/\.(csv|json|html|svg|png)$/i.test(item.getFilename())) event.preventDefault();
    // Electron's default save dialog keeps the destination under user control.
  });
  win=new BrowserWindow({
    title:'Ollama HUD',width:1420,height:940,minWidth:880,minHeight:610,show:false,
    backgroundColor:'#0b151c',icon:path.join(__dirname,'icon.png'),
    webPreferences:{...secure,preload:path.join(__dirname,'preload.cjs')}
  });
  win.webContents.setWindowOpenHandler(()=>({action:'deny'}));
  win.webContents.on('will-navigate',e=>e.preventDefault());
  win.on('resize',resize);
  win.on('close',event=>{ if(!stopped) {event.preventDefault();app.quit();} });
  win.once('ready-to-show',()=>{if(smoke) win.showInactive(); else win.show();});
  ipcMain.on('shell-ready',event=>{if(event.sender===win.webContents)send();});
  ipcMain.on('action',(event,op)=>{if(event.sender===win.webContents)action(op);});
  ipcMain.on('display',(event,key,value)=>{
    if(event.sender!==view?.webContents || !['language','layout'].includes(key) || !valid[key].includes(value)) return;
    settings[key]=value;
    if(key==='language') {lang=value;menu();send();}
    save();
  });
  menu();
  await win.loadFile(path.join(__dirname,'shell.html'));
  const override=launchMode(app.commandLine);
  let initial=override || settings.mode;
  if (!smoke && !initial && !bundled) {
    try {
      const res=await fetch('http://127.0.0.1:11434/api/version',{signal:AbortSignal.timeout(900),redirect:'error'});
      if (res.ok && typeof (await res.json()).version==='string') initial='attach';
    } catch { /* No user service on the default port. */ }
  }
  await switchMode(smoke?(override || 'replay'):(initial || (bundled?'local':'replay')), !override && !smoke);
}

if(!app.requestSingleInstanceLock()) app.quit();
else {
  app.on('second-instance',()=>{if (win) {win.restore();win.show();win.focus();}});
  app.on('before-quit',event=>{
    if (stopped) return;
    event.preventDefault();
    if (quitting) return;
    quitting=true;
    controller?.abort();
    closeView();
    (async()=>{
      while(busy) await delay(40);
      await engine?.stop();
    })().finally(()=>{ stopped=true; app.quit(); });
  });
  for(const sig of ['SIGINT','SIGTERM']) process.on(sig,()=>app.quit());
  app.whenReady().then(launch).catch(error=>{console.error(error.message);app.quit();});
}
