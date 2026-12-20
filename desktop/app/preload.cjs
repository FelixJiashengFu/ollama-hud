'use strict';
const {contextBridge, ipcRenderer} = require('electron');
contextBridge.exposeInMainWorld('desktop', {
  onState(callback) {
    ipcRenderer.on('state', (_event, state) => callback(state));
    ipcRenderer.send('shell-ready');
  },
  action(value) { ipcRenderer.send('action', value); }
});
