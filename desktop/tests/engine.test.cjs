'use strict';

const test = require('node:test');
const assert = require('node:assert/strict');
const http = require('node:http');
const fs = require('node:fs');
const os = require('node:os');
const path = require('node:path');
const { once } = require('node:events');
const { startEngine } = require('../app/engine.cjs');

// Run with node --test. The mock uses Node on all platforms, no shell or Ollama.
const mock = String.raw`
  const http = require('node:http');
  const leaked = Object.keys(process.env).some(k => /^(COCKPIT_|OLLAMA_(HOST|LOG)$)/i.test(k));
  if (leaked) process.exit(70);
  setTimeout(() => process.exit(71), 15000).unref();
  let attempts = 0;
  const server = http.createServer((req, res) => {
    if (req.url === '/exit') {
      res.end('ok', () => setTimeout(() => process.exit(42), 25));
    } else if (req.url === '/api/health') {
      attempts++;
      res.end(JSON.stringify({ engine: attempts === 1 ? 'other' : 'rust',
        ok: attempts !== 2, ollamaOk: false, attempts, tmp:require('node:os').tmpdir() }));
    } else res.writeHead(404).end();
  });
  server.listen(0, '127.0.0.1', () => {
    const url = 'http://127.0.0.1:' + server.address().port + '/';
    process.stderr.write('private data'.repeat(100000), () => {
      process.stdout.write('Ollama · http://127.0.0.1:1 · local only\r\n');
      process.stdout.write('◆ Ollama 座舱 (Rust v1) 本机: ' + url + '  指标: ' + url + 'met');
      setTimeout(() => process.stdout.write('rics\r\n'), 20);
    });
  });
`;

const options = {binary:process.execPath, cwd:__dirname, args:['-e', mock]};
const timeout = {timeout:15000};

test('private temporary logs are removed when the engine exits', timeout, async t => {
  const engine=await startEngine(options);
  t.after(engine.stop);
  const dir=engine.health.tmp;
  assert.equal(path.relative(path.dirname(dir),fs.realpathSync.native(os.tmpdir())),'');
  assert.match(path.basename(dir),/^ollama-hud-session-/);
  const file=path.join(dir,'private.log');
  fs.writeFileSync(file,'private synthetic test');
  await engine.stop();
  assert.equal(engine.cleanupStatus,'cleared');
  assert.equal(fs.existsSync(file),false);
  assert.equal(fs.existsSync(dir),false);
});

test('a transient Windows sharing error retries only the original session', timeout, async t=>{
  const engine=await startEngine(options);
  t.after(engine.stop);
  const dir=engine.health.tmp;
  const remove=fs.promises.rm;
  let calls=0;
  t.mock.method(fs.promises,'rm',async (target,opts)=>{
    if (target===dir && ++calls===1) throw Object.assign(new Error('busy'),{code:'EBUSY'});
    return remove(target,opts);
  });
  await engine.stop();
  assert.equal(calls,2);
  assert.equal(engine.cleanupStatus,'cleared');
  assert.equal(fs.existsSync(dir),false);
});

test('a replacement directory must survive session cleanup',timeout,async t=>{
  const engine=await startEngine(options);
  t.after(engine.stop);
  const dir=engine.health.tmp;
  const parent=fs.realpathSync.native(os.tmpdir());
  assert.equal(path.relative(parent,path.dirname(fs.realpathSync.native(dir))),'');
  assert.match(path.basename(dir),/^ollama-hud-session-/);
  const moved=dir+'-original';
  assert.equal(fs.existsSync(moved),false);
  fs.renameSync(dir,moved);
  fs.mkdirSync(dir);
  const file=path.join(dir,'unrelated.txt');
  fs.writeFileSync(file,'untouched',{flag:'wx'});
  t.after(()=>{
    fs.unlinkSync(file);
    fs.rmdirSync(dir);
    fs.rmdirSync(moved);
  });
  const warning=t.mock.method(console,'warn',()=>{});
  await engine.stop();
  assert.equal(engine.cleanupStatus,'identity-changed');
  assert.equal(fs.readFileSync(file,'utf8'),'untouched');
  assert.equal(warning.mock.calls.length,1);
  assert.ok(!String(warning.mock.calls[0].arguments).includes(dir));
});

test('stop also closes the private server running in a descendant', timeout, async t => {
  const launcher = "require('node:child_process').spawn(process.execPath,['-e',process.argv[1]],{stdio:'inherit'})";
  const engine = await startEngine({...options, args:['-e', launcher, mock]});
  t.after(engine.stop);
  await engine.stop();
  await assert.rejects(fetch(engine.url + 'api/health'));
});

test('waits for a split HUD banner and healthy Rust response, then stops once', timeout, async t => {
  const exits = [];
  const keys = ['COCKPIT_LAN','COCKPIT_FAKE','OLLAMA_HOST','OLLAMA_LOG'];
  const prior = keys.map(key => process.env[key]);
  let startup;
  try {
    for (const key of keys) process.env[key] = 'must not leak';
    startup = startEngine({...options, onExit:e => exits.push(e)});
  } finally {
    keys.forEach((key, i) => {
      if (prior[i] === undefined) delete process.env[key];
      else process.env[key] = prior[i];
    });
  }
  const engine = await startup;
  t.after(engine.stop);
  assert.match(engine.url, /^http:\/\/127\.0\.0\.1:\d+\/$/);
  assert.equal(engine.health.attempts, 3);
  assert.equal(engine.health.ollamaOk, false);
  await Promise.all([engine.stop(),engine.stop()]);
  await assert.rejects(fetch(engine.url + 'api/health'));
  assert.deepEqual(exits, []);
});

test('unexpected exit notifies exactly once without console output', timeout, async t => {
  let notify;
  const ended = new Promise(resolve => { notify = resolve; });
  const errors = [];
  const engine = await startEngine({...options, onExit:e => { errors.push(e); notify(); }});
  t.after(engine.stop);
  assert.equal(await (await fetch(engine.url + 'exit')).text(), 'ok');
  await ended;
  assert.equal(errors.length, 1);
  assert.match(errors[0].message, /exit 42/);
  assert.doesNotMatch(errors[0].message, /private data/);
});

test('cancelling startup aborts an in-flight health probe without onExit', timeout, async t => {
  const controller = new AbortController();
  const exits = [];
  const server = http.createServer(() => controller.abort());
  server.listen(0,'127.0.0.1');
  await once(server,'listening');
  t.after(() => { server.closeAllConnections(); server.close(); });
  const line = 'http://127.0.0.1:' + server.address().port + '/metrics';
  const args = ['-e', 'console.log(process.argv[1]); setTimeout(() => {}, 10000)', line];
  await assert.rejects(startEngine({...options, args, signal:controller.signal,
    onExit:e => exits.push(e)}), {name:'AbortError'});
  await assert.rejects(startEngine({...options, signal:controller.signal}), {name:'AbortError'});
  assert.deepEqual(exits, []);
});

test('invalid settings, failed spawn and startup failure are sanitized', timeout, async () => {
  await assert.rejects(startEngine({...options, args:['serve','--lan']}), /Invalid local/);
  await assert.rejects(startEngine({...options, cwd:'.'}), /Invalid local/);
  await assert.rejects(startEngine({...options, binary:path.join(__dirname, 'missing-private-path')}),
    {message:'Unable to start the HUD executable.'});
  const args = ['-e', 'console.error("private"); process.exit(23)'];
  await assert.rejects(startEngine({...options, args}), {message:'HUD stopped unexpectedly (exit 23).'});
});
