'use strict';

// The fuel meter, the number rows shown for each model, the low-allowance warnings and
// the context meter. Every string that comes from a model or a provider is inserted as
// text and never as markup.

const meters = { data: null, skew: 0, loading: false, queued: false, started: false, open: false, warned: new Map() };
const levelRank = { ok: 0, unknown: 0, low: 1, critical: 2, empty: 3 };
const levelWords = { ok: 'Plenty left', low: 'Running low', critical: 'Almost out', empty: 'Used up', unknown: 'Limit not published' };
const iconShapes = {
  ok: ['circle', 'M8 12.5l3 3 5-6'],
  low: ['circle', 'M8 12h8'],
  critical: ['M12 4l9 16H3z', 'M12 10v4M12 17v.5'],
  empty: ['circle', 'M9 9l6 6M15 9l-6 6'],
  unknown: ['circle', 'M9.5 9.5a2.5 2.5 0 1 1 3.5 2.3c-.7.4-1 .9-1 1.7M12 17v.5'],
  clock: ['circle', 'M12 7v5l3 2'],
  off: ['circle', 'M6 6l12 12'],
  key: ['circle', 'M10 14a3 3 0 1 1 2-2.8l4 4M14 16l1.5 1.5'],
  chip: ['M7 7h10v10H7z', 'M10 4v3M14 4v3M10 17v3M14 17v3M4 10h3M4 14h3M17 10h3M17 14h3'],
};

function meterIcon(name) {
  const svg = document.createElementNS('http://www.w3.org/2000/svg', 'svg');
  svg.setAttribute('viewBox', '0 0 24 24');
  svg.setAttribute('class', 'meter-icon');
  svg.setAttribute('aria-hidden', 'true');
  for (const shape of iconShapes[name] || iconShapes.unknown) {
    const node = document.createElementNS('http://www.w3.org/2000/svg', shape === 'circle' ? 'circle' : 'path');
    if (shape === 'circle') { node.setAttribute('cx', '12'); node.setAttribute('cy', '12'); node.setAttribute('r', '9'); }
    else node.setAttribute('d', shape);
    svg.append(node);
  }
  return svg;
}

function nowSeconds() { return Date.now() / 1000 + meters.skew; }
function formatCount(value) { return Number(value).toLocaleString('en-US'); }

// "12 min", "2 h 10 min", "3 days": a length of time a learner can picture.
function formatDuration(seconds) {
  const total = Math.max(0, Math.round(seconds));
  if (total < 60) return 'under 1 min';
  const minutes = Math.ceil(total / 60);
  if (minutes < 60) return `${minutes} min`;
  const hours = Math.floor(minutes / 60);
  if (hours >= 48) return `${Math.round(hours / 24)} days`;
  return minutes % 60 ? `${hours} h ${minutes % 60} min` : `${hours} h`;
}

// The same length of time down to the second, for a short wait with a live count.
function formatCountdown(seconds) {
  const total = Math.max(0, Math.ceil(seconds));
  if (total >= 3600) return formatDuration(total);
  const minutes = Math.floor(total / 60);
  return minutes ? `${minutes} min ${String(total % 60).padStart(2, '0')} s` : `${total} s`;
}

function formatAgo(unixSeconds) {
  const gap = nowSeconds() - unixSeconds;
  return gap < 60 ? 'just now' : `${formatDuration(gap)} ago`;
}

function basisWords(basis, label) {
  const who = label || 'the provider';
  return ({ provider: `reported by ${who}`, documented: `published by ${who}`, observed: `seen when ${who} said no`, counted: 'counted by Study Coach' })[basis] || 'counted by Study Coach';
}

function percentLeft(meter) {
  if (!meter || !Number.isFinite(meter.limit) || !(meter.limit > 0) || !Number.isFinite(meter.remaining)) return null;
  return Math.max(0, Math.min(100, Math.round(meter.remaining / meter.limit * 100)));
}

// One line of numbers: what was used, what is left, where the number comes from and when
// it resets. An unknown limit is said plainly and never guessed.
function meterRow(title, meter, providerLabel) {
  const row = element('div', null, 'meter-row');
  const windowWords = meter?.window === 'minute' ? ' this minute' : meter?.window === 'day' ? ' today' : '';
  row.append(element('span', title + windowWords, 'meter-title'));
  const left = percentLeft(meter);
  const bar = element('span', null, 'meter-bar');
  bar.setAttribute('aria-hidden', 'true');
  bar.dataset.known = String(left !== null);
  const fill = element('span');
  fill.style.width = `${left ?? 0}%`;
  bar.append(fill);
  row.append(bar);
  const used = Number.isFinite(meter?.used) ? meter.used : 0;
  const known = Number.isFinite(meter?.limit) && meter.limit > 0;
  const parts = known
    ? [`${formatCount(used)} of ${formatCount(meter.limit)} used`, basisWords(meter.basis, providerLabel)]
    : [`${formatCount(used)} used`, 'counted by Study Coach', 'limit not published'];
  if (Number.isFinite(meter?.resets_at) && meter.resets_at > nowSeconds()) parts.push(`resets in ${formatDuration(meter.resets_at - nowSeconds())}`);
  row.append(element('span', parts.join(', ') + '.', 'meter-text'));
  return row;
}

function usageFor(id) { return meters.data?.models?.find(entry => entry.id === id) || null; }

// ---------- Fuel meter ----------

// The gauge says the percent first and the state in words after it. A phone shows only
// the percent; the icon and the button's name still carry the state.
// With no published limit the gauge still says what was counted today.
function unpublishedWords(today) {
  const count = today?.requests;
  if (!Number.isFinite(count) || count < 0) return levelWords.unknown;
  return `${formatCount(count)} ${count === 1 ? 'request' : 'requests'} today, limit not published`;
}

function fuelSummary(overall, today) {
  const state = levelRank[overall.state] === undefined ? 'unknown' : overall.state;
  const percent = Number.isFinite(overall.percent_left) ? Math.max(0, Math.min(100, Math.round(overall.percent_left))) : null;
  if (percent === null) return { state, percent, main: '', left: '', extra: unpublishedWords(today) };
  return { state, percent, main: `${percent}%`, left: ' left', extra: state === 'ok' ? '' : ` · ${levelWords[state]}` };
}

function buildFuelButton() {
  const button = element('button', null, 'fuel-button');
  button.type = 'button';
  button.setAttribute('aria-expanded', 'false');
  button.setAttribute('aria-controls', 'fuel-panel');
  const gauge = element('span', null, 'fuel-gauge');
  gauge.setAttribute('aria-hidden', 'true');
  gauge.append(element('span'));
  const text = element('span', null, 'fuel-text');
  text.append(element('span', null, 'fuel-main'), element('span', null, 'fuel-left'), element('span', null, 'fuel-extra'));
  button.append(element('span', null, 'fuel-icon-slot'), gauge, text);
  button.addEventListener('click', () => toggleFuelPanel());
  return button;
}

function renderFuel() {
  const host = $('fuel-meter');
  const overall = meters.data?.overall;
  if (!overall) { host.replaceChildren(); closeFuelPanel(false); return; }
  const { state, percent, main, left, extra } = fuelSummary(overall, meters.data?.today);
  const button = host.querySelector('.fuel-button') || host.appendChild(buildFuelButton());
  button.dataset.state = state;
  button.querySelector('.fuel-icon-slot').replaceChildren(meterIcon(state));
  button.querySelector('.fuel-gauge').dataset.known = String(percent !== null);
  button.querySelector('.fuel-gauge span').style.width = `${percent ?? 0}%`;
  button.querySelector('.fuel-main').textContent = main;
  button.querySelector('.fuel-left').textContent = left;
  button.querySelector('.fuel-extra').textContent = extra;
  button.setAttribute('aria-label', `Free allowance today: ${percent === null ? unpublishedWords(meters.data?.today) : `${percent}% left, ${levelWords[state]}`}. Show details.`);
  if (meters.open) renderFuelPanel();
}

function renderFuelPanel() {
  const panel = $('fuel-panel');
  const data = meters.data;
  if (!data) return;
  const hadFocus = panel.contains(document.activeElement) && document.activeElement !== panel;
  const overall = data.overall;
  const heading = element('h2', 'Today’s free allowance');
  heading.id = 'fuel-panel-title';
  const nodes = [heading];
  if (overall.headline) nodes.push(element('p', overall.headline, 'fuel-headline'));
  const facts = [];
  if (Number.isFinite(overall.models_total)) facts.push(`${formatCount(overall.models_ready ?? 0)} of ${formatCount(overall.models_total)} models ready`);
  if (Number.isFinite(overall.next_reset_at) && overall.next_reset_at > nowSeconds()) facts.push(`next allowance resets in ${formatDuration(overall.next_reset_at - nowSeconds())}`);
  if (facts.length) nodes.push(element('p', facts.join(' · ') + '.', 'fuel-facts'));
  const list = element('ul', null, 'fuel-models');
  for (const entry of data.models || []) {
    const item = element('li', null, 'fuel-model');
    item.dataset.state = levelRank[entry.state] === undefined ? 'unknown' : entry.state;
    const head = element('div', null, 'fuel-model-head');
    head.append(element('strong', modelName(entry.id)), element('span', levelWords[item.dataset.state], 'fuel-model-state'));
    const label = modelProviderLabel(entry.id);
    item.append(head, meterRow('Requests', entry.requests, label), meterRow('Amount of text', entry.tokens, label));
    if (entry.note) item.append(element('p', entry.note, 'fuel-note'));
    list.append(item);
  }
  if (!list.children.length) nodes.push(element('p', 'No model has been used yet, so there is nothing to count.', 'fuel-facts'));
  else nodes.push(list);
  const open = element('button', 'Open Models', 'text-button');
  open.type = 'button';
  open.id = 'fuel-open-models';
  open.addEventListener('click', () => { closeFuelPanel(false); navigate('settings'); });
  nodes.push(open);
  panel.replaceChildren(...nodes);
  panel.setAttribute('aria-labelledby', 'fuel-panel-title');
  if (hadFocus) open.focus({ preventScroll: true });
}

function toggleFuelPanel() { if (meters.open) closeFuelPanel(true); else openFuelPanel(); }

function openFuelPanel() {
  const button = document.querySelector('#fuel-meter .fuel-button');
  if (!button || !meters.data) return;
  meters.open = true;
  button.setAttribute('aria-expanded', 'true');
  $('fuel-panel').hidden = false;
  renderFuelPanel();
  refreshUsage();
}

function closeFuelPanel(returnFocus) {
  if (!meters.open) return;
  meters.open = false;
  const button = document.querySelector('#fuel-meter .fuel-button');
  button?.setAttribute('aria-expanded', 'false');
  $('fuel-panel').hidden = true;
  if (returnFocus) button?.focus();
}
window.closeFuelPanel = closeFuelPanel;

document.addEventListener('keydown', event => {
  if (event.key === 'Escape' && meters.open) { event.preventDefault(); closeFuelPanel(true); }
});
document.addEventListener('pointerdown', event => {
  if (meters.open && !event.target.closest('#fuel-panel, #fuel-meter')) closeFuelPanel(false);
});

// ---------- Warnings before an allowance runs out ----------

function nextModelFor(id) {
  const candidates = modelBook.list.filter(model => model.id !== id && model.enabled && model.state === 'ready' && usageFor(model.id)?.state !== 'empty');
  candidates.sort((a, b) => (b.quality?.score ?? 0) - (a.quality?.score ?? 0) || a.name.localeCompare(b.name));
  return candidates[0] || null;
}

function showFuelWarning(entry, level) {
  const region = $('fuel-warnings');
  const name = modelName(entry.id);
  const next = nextModelFor(entry.id);
  const tail = next
    ? (level === 'low' ? ` Study Coach will switch to ${next.name} when it runs out.` : ` Study Coach will switch to ${next.name}.`)
    : ' No other model is ready, so add another free model in Models to keep studying.';
  const head = level === 'low' ? `${name} is running low.` : level === 'critical' ? `${name} is almost out of allowance.` : `${name} has no allowance left.`;
  for (const old of region.querySelectorAll(`[data-model-id="${CSS.escape(entry.id)}"]`)) old.remove();
  const card = element('div', null, 'fuel-warning');
  card.dataset.modelId = entry.id;
  card.dataset.state = level;
  card.append(meterIcon(level), element('p', head + tail));
  if (!next) {
    const open = element('button', 'Open Models', 'text-button');
    open.type = 'button';
    open.addEventListener('click', () => navigate('settings'));
    card.append(open);
  }
  const dismiss = element('button', 'Dismiss', 'text-button');
  dismiss.type = 'button';
  dismiss.setAttribute('aria-label', `Dismiss the warning about ${name}`);
  dismiss.addEventListener('click', () => { rememberDismissed(entry.id, level); card.remove(); });
  card.append(dismiss);
  region.append(card);
  while (region.children.length > 3) region.firstElementChild.remove();
}

// The warnings a learner dismissed today are remembered in this browser, so reopening the app
// does not repeat them. Another day, or a worse state, warns again.
function dismissedKey() { return `studyCoachFuelDismissed:${new Date().toDateString()}`; }
function dismissedWarnings() {
  try { return new Set(JSON.parse(localStorage.getItem(dismissedKey()) || '[]')); } catch { return new Set(); }
}
function rememberDismissed(id, level) {
  try { localStorage.setItem(dismissedKey(), JSON.stringify([...dismissedWarnings().add(`${id}:${level}`)])); } catch { /* Not remembered; the warning may return. */ }
}

// A model that is low, almost out or empty is warned about as soon as the numbers load, also when
// the app was just opened. A warning goes away by itself when the model is fine again.
function checkFuelWarnings() {
  const region = $('fuel-warnings');
  const dismissed = dismissedWarnings();
  for (const entry of meters.data?.models || []) {
    const level = levelRank[entry.state] ?? 0;
    const model = modelBook.list.find(item => item.id === entry.id);
    const shown = [...region.querySelectorAll(`[data-model-id="${CSS.escape(entry.id)}"]`)];
    if (level === 0) { meters.warned.delete(entry.id); shown.forEach(card => card.remove()); continue; }
    if (model && !model.enabled) continue;
    if (shown.some(card => card.dataset.state === entry.state)) continue;
    if (level > (meters.warned.get(entry.id) ?? 0) || !shown.length) {
      meters.warned.set(entry.id, level);
      if (!dismissed.has(`${entry.id}:${entry.state}`)) showFuelWarning(entry, entry.state);
    }
  }
}

// ---------- Loading today's numbers ----------

async function refreshUsage() {
  if (meters.loading) { meters.queued = true; return; }
  meters.loading = true;
  try {
    const data = await api('/api/usage');
    if (!data || typeof data !== 'object' || !data.overall) throw new Error('No usage numbers.');
    meters.data = data;
    if (Number.isFinite(data.now)) meters.skew = data.now - Date.now() / 1000;
    renderFuel();
    checkFuelWarnings();
    window.renderModelMeters?.();
  } catch { /* The last numbers stay on screen; the meter stays hidden if there never were any. */ }
  finally {
    meters.loading = false;
    if (meters.queued) { meters.queued = false; refreshUsage(); }
  }
}

function startUsage() {
  if (meters.started) return;
  meters.started = true;
  refreshUsage();
  setInterval(() => { if (document.visibilityState === 'visible') refreshUsage(); }, 60000);
  document.addEventListener('visibilitychange', () => { if (document.visibilityState === 'visible') refreshUsage(); });
  window.addEventListener('focus', refreshUsage);
}

// ---------- Context meter ----------

// Shows how much of the model's memory a request would fill. `collect()` returns either
// { idle: 'sentence' } when there is nothing to check or { body } for POST /api/context.
function createContextMeter(options) {
  const mount = $(options.mount);
  const line = element('p', null, 'context-line');
  const bar = element('span', null, 'context-bar');
  bar.setAttribute('aria-hidden', 'true');
  bar.append(element('span'));
  const detail = element('p', null, 'context-detail');
  const alert = element('p', null, 'context-alert');
  alert.setAttribute('role', 'status');
  mount.classList.add('context-meter');
  mount.replaceChildren(line, bar, detail, alert);
  let timer = 0;
  let sequence = 0;

  function show(state, lineText, detailText, alertText) {
    mount.dataset.state = state;
    line.replaceChildren(meterIcon(state === 'bad' ? 'critical' : state === 'warn' ? 'low' : state === 'idle' ? 'unknown' : 'ok'), document.createTextNode(lineText));
    detail.textContent = detailText || '';
    alert.textContent = alertText || '';
  }

  async function run() {
    const mine = ++sequence;
    const plan = options.collect();
    if (plan.idle) { bar.firstChild.style.width = '0%'; show('idle', plan.idle, ''); return; }
    try {
      const result = await api('/api/context', { method: 'POST', body: JSON.stringify(plan.body) });
      if (mine !== sequence) return;
      const percent = Number.isFinite(result.percent) ? result.percent : null;
      bar.firstChild.style.width = `${Math.min(100, percent ?? 0)}%`;
      const tokens = Number.isFinite(result.estimated_tokens) ? result.estimated_tokens : 0;
      const words = count => formatCount(Math.round(count * 0.75));
      const size = Number.isFinite(result.window) ? `about ${words(tokens)} of ${words(result.window)} words` : `about ${words(tokens)} words`;
      const checked = result.model_id ? ` Checked against ${modelName(result.model_id)}.` : '';
      const estimate = `An estimate: ${size}.${checked}`;
      if (percent === null) { show('idle', 'Study Coach cannot tell how big this model’s memory is, so it cannot check the fit.', estimate); return; }
      const lineText = `Your notes fill about ${percent}% of this model’s memory`;
      if (result.fits === false) show('bad', lineText, estimate, `This would not fit in the model’s memory. ${options.fewer}`);
      else show(percent >= 80 ? 'warn' : 'ok', lineText, estimate);
    } catch {
      if (mine !== sequence) return;
      bar.firstChild.style.width = '0%';
      show('idle', 'Study Coach could not check the size just now.', '');
    }
  }

  return {
    update(delay = 0) {
      clearTimeout(timer);
      timer = setTimeout(run, delay);
    },
  };
}
window.createContextMeter = createContextMeter;

const homeContext = createContextMeter({
  mount: 'home-context',
  fewer: 'Choose fewer notes: remove a source in My notes, then ask again.',
  collect: () => app.state?.sources?.length
    ? { body: { task: 'answer', text: $('question').value } }
    : { idle: 'Add your first note and Study Coach will show how much of the model’s memory it fills.' },
});
$('question').addEventListener('input', () => homeContext.update(400));
window.sourcesChanged = () => homeContext.update(0);
