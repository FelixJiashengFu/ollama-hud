'use strict';
const {app, BrowserWindow, WebContentsView, Menu, ipcMain, shell, dialog, session} = require('electron');
const fs = require('node:fs');
const path = require('node:path');
const os = require('node:os');
const {setTimeout:delay} = require('node:timers/promises');
const {startEngine} = require('./engine.cjs');
const {valid, preferences, externalLink, ollamaPath, modelPath, isModels, argumentsFor} = require('./config.cjs');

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

async function smokeResult(contents, health) {
  await contents.executeJavaScript(`new Promise((resolve,reject)=>{
    let n=0;
    const timer=setInterval(()=>{
      const button=document.querySelector('#play-peak:not([hidden])');
      if (button && !button.disabled) { clearInterval(timer); button.click(); resolve(true); }
      else if (++n>100) {clearInterval(timer);reject(new Error("Replay did not initialize"));}
    },100);
  })`);
  for (let i=0;i<100;i++) {
    const ready=await contents.executeJavaScript(
      "document.body.dataset.mode === 'replay' && !!document.querySelector('#play-peak:not([hidden])') && document.querySelector('#sum-tps')?.textContent.includes('20.6')"
    );
    if (ready) {
      fs.writeFileSync(smoke,JSON.stringify({ok:true,mode:'replay',version:health.version}),{flag:'wx'});
      app.quit();
      return;
    }
    await delay(100);
  }
  throw new Error('Replay did not paint: ' + await contents.executeJavaScript("[document.hidden,document.body.dataset.mode,document.querySelector('#sum-tps')?.textContent].join('/')"));
}

async function switchMode(mode) {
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
    await contents.loadURL(url);
    signal.throwIfAborted();
    view.setVisible(true);
    if (!smoke) contents.focus();
    settings.mode=mode;
    save();
    send({status:'ready',version:health.version,message:mode==='replay' ? 'Gemma 4 · RTX 2080' :
      mode==='attach' ? '127.0.0.1:11434' : tr('4 slots · Local only','4 个槽位 · 仅本机')});
    if (smoke) await smokeResult(contents,health);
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
    {label:tr('View','显示'),submenu:[{role:'resetZoom'},{role:'zoomIn'},{role:'zoomOut'},{role:'togglefullscreen'}]},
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
      || !/\.(csv|json)$/i.test(item.getFilename())) event.preventDefault();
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
  let initial=settings.mode;
  if (!smoke && !initial && !bundled) {
    try {
      const res=await fetch('http://127.0.0.1:11434/api/version',{signal:AbortSignal.timeout(900),redirect:'error'});
      if (res.ok && typeof (await res.json()).version==='string') initial='attach';
    } catch { /* No user service on the default port. */ }
  }
  await switchMode(smoke?'replay':(initial || (bundled?'local':'replay')));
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
