'use strict';

const { spawn, execFile } = require('node:child_process');
const http = require('node:http');
const path = require('node:path');
const { setTimeout: delay } = require('node:timers/promises');

const windows = process.platform === 'win32';

// Keep the user's model location, but never inherit a LAN listener, an
// alternative Ollama endpoint or a log path from the shell that opened the app.
function engineEnvironment() {
  return Object.fromEntries(Object.entries(process.env).filter(([key]) =>
    !/^(?:COCKPIT_|OLLAMA_(?:HOST|LOG)$)/i.test(key)));
}

async function waitForHealth(url, signal) {
  while (!signal.aborted) {
    try {
      // Fixed loopback URL, direct connection, no redirects or system proxy.
      const res = await new Promise((resolve, reject) => {
        http.get(url + 'api/health', {
          agent: false,
          signal: AbortSignal.any([signal, AbortSignal.timeout(2000)]),
        }, resolve).on('error', reject);
      });
      let body = '';
      for await (const piece of res.setEncoding('utf8')) {
        body += piece;
        if (body.length > 65536) break;
      }
      if (res.statusCode === 200 && body.length <= 65536) {
        const health = JSON.parse(body);
        // An offline Ollama is a valid state for the HUD.
        if (health?.ok === true && health.engine === 'rust') return health;
      }
    } catch {
      // The Rust banner is printed just before the HTTP server starts.
    }
    await delay(150, undefined, { signal });
  }
  signal.throwIfAborted();
}

function killGroup(pid) {
  // detached:true gives this HUD its own session on Unix. Only target that
  // group, including an orphaned runner if the HUD unexpectedly exited.
  if (windows || !(pid > 1)) return true;
  try { process.kill(-pid, 'SIGKILL'); } catch (e) {
    return e.code === 'ESRCH';
  }
  return true;
}

async function terminate(child, exited) {
  if (windows) {
    const taskkill = path.join(process.env.SystemRoot || 'C:\\Windows', 'System32', 'taskkill.exe');
    await new Promise(resolve => {
      execFile(taskkill, ['/PID', String(child.pid), '/T', '/F'],
        { shell: false, windowsHide: true, timeout: 7000 }, () => resolve());
    });
    if (child.exitCode === null && child.signalCode === null) child.kill();
  } else {
    // Let the Rust launch command close its private Ollama before escalating.
    child.kill('SIGTERM');
  }
  let timer;
  const wait = ms => Promise.race([
    exited, new Promise(resolve => { timer = setTimeout(resolve, ms); }),
  ]).finally(() => clearTimeout(timer));
  let stopped = await wait(7000);
  if (stopped === undefined) {
    if (windows) child.kill();
    else killGroup(child.pid);
    stopped = await wait(2000);
  }
  if (!stopped) throw new Error('Unable to stop the HUD process tree.');
}

async function startEngine({ binary, cwd, args, onExit, signal }) {
  if (typeof binary !== 'string' || !path.isAbsolute(binary)
      || typeof cwd !== 'string' || !path.isAbsolute(cwd) || !Array.isArray(args)
      || args.some(arg => typeof arg !== 'string' || /^--lan(?:=|$)/.test(arg))) {
    throw new Error('Invalid local HUD configuration.');
  }
  const cancelled = () => Object.assign(new Error('HUD startup cancelled.'), { name: 'AbortError' });
  if (signal?.aborted) throw cancelled();
  let child;
  try {
    child = spawn(binary, args, {
      cwd, env: engineEnvironment(), shell: false, windowsHide: true, detached: !windows,
      stdio: ['ignore', 'pipe', 'pipe'],
    });
  } catch {
    throw new Error('Unable to start the HUD executable.');
  }
  // Never relay private paths, prompts or raw diagnostics to the renderer.
  child.stderr.resume();
  const startup = new AbortController();
  const cancel = () => startup.abort(cancelled());
  const timeout = setTimeout(() => startup.abort(new Error('HUD startup timed out.')), 75000);
  signal?.addEventListener('abort', cancel, { once: true });

  let running = false, finished = false, stopping;
  const exited = new Promise(resolve => {
    child.once('exit', code => {
      finished = true;
      resolve(killGroup(child.pid));
      const error = new Error('HUD stopped unexpectedly' +
        (Number.isInteger(code) ? ' (exit ' + code + ').' : '.'));
      if (!running) startup.abort(error);
      else if (!stopping) onExit?.(error);
    });
    child.on('error', () => {
      if (!child.pid) {
        finished = true;
        resolve(true);
        startup.abort(new Error('Unable to start the HUD executable.'));
      }
    });
  });
  const stop = () => stopping ??= finished ? Promise.resolve() : terminate(child, exited);
  try {
    const url = await new Promise((resolve, reject) => {
      startup.signal.addEventListener('abort', () => reject(startup.signal.reason), { once: true });
      // launch prints its Ollama address first. Only the HUD line ends in /metrics.
      let tail = '';
      child.stdout.setEncoding('utf8');
      function banner(chunk) {
        tail += chunk;
        const found = tail.match(/http:\/\/127\.0\.0\.1:(\d{1,5})\/metrics[ \t]*\r?\n/);
        tail = tail.slice(-128);
        if (!found || +found[1] < 1 || +found[1] > 65535) return;
        child.stdout.off('data', banner);
        child.stdout.resume();
        resolve('http://127.0.0.1:' + found[1] + '/');
      }
      child.stdout.on('data', banner);
    });
    const health = await waitForHealth(url, startup.signal);
    startup.signal.throwIfAborted();
    running = true;
    return { url, health, stop };
  } catch (error) {
    await stop();
    throw startup.signal.reason ?? error;
  } finally {
    clearTimeout(timeout);
    signal?.removeEventListener('abort', cancel);
  }
}

module.exports = { startEngine };
