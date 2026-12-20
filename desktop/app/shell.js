'use strict';

const $ = selector => document.querySelector(selector);
const mode = $('#engine-mode');
const copy = {
  en: {
    starting: 'Starting', ready: 'Ready', error: 'Unavailable',
    engine: 'Engine mode', local: 'Local engine', spec: 'Speculative',
    attach: 'Running Ollama', replay: 'Offline replay',
    choose: 'Choose model folder', restart: 'Restart', retry: 'Retry',
    bundled: 'Uses the bundled Ollama runtime', installed: 'Requires a local Ollama installation',
    waiting: 'Starting the engine…', failed: 'Could not start the engine. Retry or select another mode.',
  },
  zh: {
    starting: '启动中', ready: '就绪', error: '不可用',
    engine: '引擎模式', local: '本机引擎', spec: '投机解码',
    attach: '已有 Ollama', replay: '离线回放',
    choose: '选择模型库', restart: '重启', retry: '重试',
    bundled: '使用内置 Ollama', installed: '需要本机已安装 Ollama',
    waiting: '正在启动引擎…', failed: '引擎启动失败，请重试或切换模式。',
  },
};

function render({lang, status, mode: current, message, version, bundled}) {
  const text = lang === 'zh' ? copy.zh : copy.en;
  const ready = status === 'ready', error = status === 'error';
  const privateEngine = current === 'local' || current === 'spec';
  const runtime = bundled ? text.bundled : text.installed;
  document.documentElement.lang = lang === 'zh' ? 'zh-CN' : 'en';
  document.body.dataset.status = status;
  $('#status').textContent = text[status];
  mode.setAttribute('aria-label', text.engine);
  mode.title = privateEngine ? runtime : text.engine;
  for (const option of mode.options) option.textContent = text[option.value];
  mode.value = current;
  mode.disabled = status === 'starting';
  $('#detail').textContent = ready ? message || (privateEngine ? runtime : '') : '';
  $('#detail').title = $('#detail').textContent;
  $('#choose span').textContent = text.choose;
  $('#restart span').textContent = text.restart;
  $('#choose').disabled = status === 'starting';
  $('#restart').disabled = status === 'starting';
  $('main').hidden = ready;
  $('#version').textContent = version ? 'v' + version : '';
  $('#progress').hidden = status !== 'starting';
  $('#message').textContent = ready ? '' : message || (error ? text.failed : text.waiting);
  $('#recovery').hidden = !error;
  $('#retry').textContent = text.retry;
  $('#replay').textContent = text.replay;
  $('#replay').hidden = current === 'replay';
}

mode.addEventListener('change', () => window.desktop.action(mode.value));
for (const [id, action] of Object.entries({choose: 'choose', restart: 'restart', retry: 'restart', replay: 'replay'})) {
  $('#' + id).addEventListener('click', () => window.desktop.action(action));
}
window.desktop.onState(render);
