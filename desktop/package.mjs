import { packager } from '@electron/packager';
import { execFileSync } from 'node:child_process';
import { createHash } from 'node:crypto';
import { createReadStream } from 'node:fs';
import { access, chmod, copyFile, mkdir, mkdtemp, readFile, rename, rm, writeFile } from 'node:fs/promises';
import { basename, join, resolve } from 'node:path';
import { fileURLToPath } from 'node:url';
import { parseArgs } from 'node:util';

const root = fileURLToPath(new URL('.', import.meta.url));
process.chdir(root);
const {values: opts} = parseArgs({options:{
  arch:{type:'string',default:process.arch}, hud:{type:'string'},
  'no-archive':{type:'boolean'}, 'local-runtime':{type:'string'}
}});
const platform=process.platform, arch=opts.arch;
const version=(await readFile('../Cargo.toml','utf8')).match(/^version = "([^"]+)"/m)[1];
const electronVersion='45.8.2';
const hashes={
  'darwin-arm64':'4b70082b29acbb746d1a0d4f20290ca7f988f2c07a29a2082b2b3b88bac79b1e',
  'darwin-x64':'5f24b6b10fdc4c40ca1ff4927cc4f7f29a3743f63230a4970d10c282f5b8ab2f',
  'linux-x64':'fac4e412c83c71d4fe78c098aba46486db84e76e7511bce28dfe914ee2c737a3',
  'win32-x64':'995589212d0daceb6e37e828dcc565765c343aba9bf2b7acbc4f912c8b1be3b3'
};
const target=platform+'-'+arch, digest=hashes[target];
if (!digest) throw new Error('Unsupported desktop target: '+target);
const mac=platform==='darwin', win=platform==='win32';
const appName='Ollama HUD';
const exe=win?'ollama-hud.exe':'ollama-hud';
const hud=resolve(opts.hud || '../target/release/'+exe);
await access(hud);
const runtime=opts['local-runtime'] && resolve(opts['local-runtime']);
if (runtime && (target!=='darwin-arm64' || !opts['no-archive'])) {
  throw new Error('Local model bundling is only supported for unarchived Apple Silicon builds.');
}

async function sha(filename) {
  const hash=createHash('sha256');
  for await(const chunk of createReadStream(filename)) hash.update(chunk);
  return hash.digest('hex');
}
function run(cmd,args) { execFileSync(cmd,args,{stdio:'inherit'}); }

const cache=resolve('.cache');
await mkdir(cache,{recursive:true});
const zipName='electron-v'+electronVersion+'-'+target+'.zip';
const zip=join(cache,zipName);
if (await sha(zip).catch(()=>null)!==digest) {
  const part=zip+'.part';
  run(win?'curl.exe':'curl',['-fsSL','--retry','3','-o',part,
    'https://github.com/electron/electron/releases/download/v'+electronVersion+'/'+zipName]);
  if (await sha(part)!==digest) throw new Error('Invalid Electron distribution checksum');
  await rename(part,zip);
}

const temp=await mkdtemp(join(cache,'package-'));
let folder;
try {
  const resources=join(temp,'hud');
  await mkdir(resources);
  await copyFile(hud,join(resources,exe));
  if(!win) await chmod(join(resources,exe),0o755);
  await copyFile('../demo/demo.json',join(resources,'demo.json'));
  await copyFile('../LICENSE',join(resources,'LICENSE'));
  [folder]=await packager({
    name:appName,dir:resolve('app'),out:resolve('out'),platform,arch,
    appBundleId:'io.github.felixjiashengfu.ollama-hud',
    appVersion:version,buildVersion:version,appCategoryType:'public.app-category.developer-tools',
    icon:mac||win?resolve('assets/OllamaHUD'):undefined,
    executableName:platform==='linux'?'ollama-hud-desktop':appName,
    electronVersion,electronZipDir:cache,asar:true,prune:false,
    overwrite:true,extraResource:[resources],
    extendInfo:mac?{NSLocalNetworkUsageDescription:'Connect to your local Ollama server.'}:undefined
  });
} finally { await rm(temp,{recursive:true,force:true}); }
const bundle=join(folder,appName+'.app');
if(mac){
  // Sign our shell before adding the separately signed, optional local tools.
  run('codesign',['--force','--deep','--sign','-',bundle]);
  if(runtime){
    const local=join(bundle,'Contents','Resources','offline');
    await mkdir(local);
    for(const name of ['ollama-bin','models','OLLAMA-LICENSE','QWEN-LICENSE']){
      run('cp',['-cR',join(runtime,name),join(local,name)]);
    }
    run('codesign',['--force','--sign','-',bundle]);
  }
  run('codesign',['--verify','--deep','--strict',bundle]);
}
console.log('Built '+folder);
if (!opts['no-archive']){
  const dist=resolve('dist');
  await mkdir(dist,{recursive:true});
  const filename='ollama-hud-desktop-'+version+'-'+target+(platform==='linux'?'.tar.gz':'.zip');
  const archive=join(dist,filename);
  await rm(archive,{force:true});
  if(mac) run('ditto',['-c','-k','--keepParent',bundle,archive]);
  else if(win) run('tar.exe',['-a','-cf',archive,'-C',folder,'.']);
  else run('tar',['-czf',archive,'-C',resolve('out'),basename(folder)]);
  await writeFile(join(dist,'SHA256SUMS.txt'),(await sha(archive))+'  '+filename+'\n');
}
