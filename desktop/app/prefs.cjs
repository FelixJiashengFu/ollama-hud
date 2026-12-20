'use strict';
// The local HTTP origin changes on every launch. Carry only display preferences.
const {ipcRenderer} = require('electron');
if (process.isMainFrame && location.protocol === 'http:' && location.hostname === '127.0.0.1') {
  for (const [key,id] of [['language','lang-select'],['layout','layout-select']]) {
    const flag='--hud-'+key+'=';
    const value=process.argv.find(v => v.startsWith(flag))?.slice(flag.length);
    if (value) localStorage.setItem('ollamaHud.'+key,value);
    document.addEventListener('change', event => {
      if (event.target.id === id) ipcRenderer.send('display',key,event.target.value);
    },true);
  }
}
