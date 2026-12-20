'use strict';
const path = require('node:path');
const os = require('node:os');
const fs = require('node:fs');
const fsp = require('node:fs/promises');

const modes = ['local','spec','attach','replay'];
const valid = {mode:modes, layout:['cockpit','bench','compact','operations'], language:['en','zh']};

function preferences(file) {
  let data = {};
  try { data = JSON.parse(fs.readFileSync(file, 'utf8')); } catch { /* First run. */ }
  const out = {};
  for (const [key, values] of Object.entries(valid)) {
    if (values.includes(data?.[key])) out[key] = data[key];
  }
  if (typeof data?.models === 'string' && path.isAbsolute(data.models)) out.models = data.models;
  return out;
}

function externalLink(input) {
  try {
    const u = new URL(input);
    if (u.protocol === 'https:' && !u.username && !u.password && !u.port) return u.href;
  } catch { /* Drop malformed links. */ }
  return null;
}

function ollamaPath(offline) {
  const candidates = [
    path.join(offline,'ollama-bin',process.platform === 'win32' ? 'ollama.exe' : 'ollama')
  ];
  if (process.platform === 'win32') {
    if (process.env.LOCALAPPDATA) candidates.push(path.join(process.env.LOCALAPPDATA,'Programs','Ollama','ollama.exe'));
    if (process.env.ProgramFiles) candidates.push(path.join(process.env.ProgramFiles,'Ollama','ollama.exe'));
  } else {
    candidates.push('/Applications/Ollama.app/Contents/Resources/ollama','/opt/homebrew/bin/ollama','/usr/local/bin/ollama','/usr/bin/ollama',path.join(os.homedir(),'.local/bin/ollama'));
  }
  return candidates.find(file => {
    try { fs.accessSync(file, fs.constants.X_OK); return fs.statSync(file).isFile(); } catch { return false; }
  });
}

function isModels(folder) {
  return Boolean(folder && ['manifests', 'manifests-v2'].some(name => fs.existsSync(path.join(folder,name))));
}

// Never write into the signed bundle or merge a starter model into the user's own library.
async function modelPath(offline, userData, custom) {
  if (custom) return custom;
  const source = path.join(offline,'models');
  if (!isModels(source)) return process.env.OLLAMA_MODELS || path.join(os.homedir(),'.ollama','models');
  const target = path.join(userData,'starter-models');
  if (isModels(target)) return target;
  const tmp = await fsp.mkdtemp(path.join(userData,'setup-'));
  try {
    await fsp.cp(source,tmp,{recursive:true, mode:fs.constants.COPYFILE_FICLONE,verbatimSymlinks:true});
    await fsp.rename(tmp,target);
    return target;
  } finally {
    await fsp.rm(tmp,{recursive:true,force:true});
  }
}

function argumentsFor(mode, options) {
  const {resources, userData, binary, models} = options;
  if (mode === 'replay') return ['serve','--port','0','--replay',path.join(resources,'demo.json')];
  if (mode === 'attach') return ['serve','--port','0','--ollama','127.0.0.1:11434','--data-dir',path.join(userData,'records')];
  if (mode !== 'local' && mode !== 'spec') throw new Error('Unknown mode');
  return ['launch','--port','0','--ollama-bin',binary,'--models',models,'--parallel','4',
    '--lab-dir',path.join(userData,'records'),
    ...(mode === 'spec' ? ['--speculative'] : [])];
}

function launchMode(commandLine) {
  if (!commandLine.hasSwitch('local-engine')) return null;
  return commandLine.hasSwitch('speculative') ? 'spec' : 'local';
}

module.exports = {valid, preferences, externalLink, ollamaPath, modelPath, isModels, argumentsFor, launchMode};
