'use strict';
const test=require('node:test');
const assert=require('node:assert/strict');
const fs=require('node:fs');
const path=require('node:path');
const os=require('node:os');
const {preferences,modelPath,isModels,argumentsFor,externalLink,launchMode}=require('../app/config.cjs');

function folder(t){
  const dir=fs.mkdtempSync(path.join(os.tmpdir(),'hud-desktop-test-'));
  t.after(()=>fs.rmSync(dir,{recursive:true,force:true}));
  return dir;
}

test('a speculative launch requires an explicit private engine',()=>{
  const mode=(...flags)=>launchMode({hasSwitch:key=>flags.includes(key)});
  assert.equal(mode(),null);
  assert.equal(mode('speculative'),null);
  assert.equal(mode('local-engine'),'local');
  assert.equal(mode('local-engine','speculative'),'spec');
});

test('local modes never expose LAN or open an external browser',()=>{
  const opts={resources:'assets',userData:'user data',binary:'bin path',models:'model path'};
  const local=argumentsFor('local',opts);
  assert.deepEqual(local,['launch','--port','0','--ollama-bin','bin path','--models','model path','--parallel','4',
    '--lab-dir',path.join('user data','records')]);
  assert.deepEqual(argumentsFor('spec',opts),[...local,'--speculative']);
  assert.deepEqual(argumentsFor('replay',opts),['serve','--port','0','--replay',path.join('assets','demo.json')]);
  assert.deepEqual(argumentsFor('attach',opts),['serve','--port','0','--ollama','127.0.0.1:11434','--data-dir',path.join('user data','records')]);
  assert.throws(()=>argumentsFor('arbitrary',opts));
});

test('starter model is copied once, leaving the bundle and a chosen library alone',async t=>{
  const dir=folder(t), starter=path.join(dir,'models');
  fs.mkdirSync(path.join(starter,'manifests'),{recursive:true});
  fs.writeFileSync(path.join(starter,'test'),'original');
  const managed=await modelPath(dir,dir,null);
  assert.notEqual(managed,starter);
  assert(isModels(managed));
  fs.writeFileSync(path.join(managed,'test'),'updated');
  const next=await modelPath(dir,dir,null);
  assert.equal(fs.readFileSync(path.join(next,'test'),'utf8'),'updated');
  assert.equal(fs.readFileSync(path.join(starter,'test'),'utf8'),'original');
  assert.equal(await modelPath(dir,dir,'custom folder'),'custom folder');
});

test('invalid preferences and non-web navigation are rejected',t=>{
  const filename=path.join(folder(t),'desktop.json');
  fs.writeFileSync(filename,JSON.stringify({mode:'unknown',layout:'compact',language:'zh',models:'../other',binary:'/bin/sh'}));
  assert.deepEqual(preferences(filename),{layout:'compact',language:'zh'});
  fs.writeFileSync(filename,'bad');
  assert.deepEqual(preferences(filename),{});
  assert.equal(externalLink('https://ollama.com/download'),'https://ollama.com/download');
  for(const input of ['file:///tmp/status','javascript:alert(1)','data:text/plain,test','http://localhost/','https://user:password@test.com/']){
    assert.equal(externalLink(input),null);
  }
});
