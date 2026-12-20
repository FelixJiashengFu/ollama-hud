'use strict';

const test = require('node:test');
const assert = require('node:assert/strict');
const http = require('node:http');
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
        ok: attempts !== 2, ollamaOk: false, attempts }));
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
