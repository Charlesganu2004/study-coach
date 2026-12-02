'use strict';

// The Models page: the list of models, how Study Coach chooses between them, adding a
// free model, and the small pieces every page shares: the "Answered by" chip, the banner
// for a model taking over, and the panel shown when nothing can answer. Every string from
// a model or a provider is inserted as text and never as markup.

const modelBook = { list: [], preference: 'quality', lastRefresh: null, providers: [], loaded: false, loading: false, queued: false, error: '', providerSignature: '' };
const checkups = new Map();
const checkupErrors = new Map();
const wizard = { provider: null, modelEdited: false, busy: false };
const preferenceChoices = [
  ['quality', 'Best quality', 'Uses the strongest model that is ready. A weaker model helps only when the stronger ones have run out. This is the default.'],
  ['balanced', 'Balanced', 'A middle path between quality, speed and how much allowance is left.'],
  ['fastest', 'Fastest', 'Prefers the model that usually answers quickest.'],
  ['save', 'Save allowance', 'Prefers models with the most allowance left, so your free limits last longer.'],
];
const attemptWords = { ok: 'answered', limit: 'ran out of allowance', error: 'had a problem', timeout: 'took too long', 'failed-check': 'gave an answer that did not pass the check' };

// ---------- Names and states ----------

// A model that is not in the list is called "A model": its internal id is never shown.
function modelName(id) { return modelBook.list.find(model => model.id === id)?.name || 'A model'; }
function modelProviderLabel(id) { return modelBook.list.find(model => model.id === id)?.provider_label || ''; }
function routeName(route) {
  const known = modelBook.list.find(model => model.id === route.model_id);
  return known?.name || [plainService(route.provider_label), route.model].filter(Boolean).join(' ') || 'a study model';
}
function usableModels() { return modelBook.list.filter(model => model.enabled && model.state === 'ready'); }

function stateInfo(model) {
  const until = Number.isFinite(model.cooldown_until) ? model.cooldown_until : null;
  switch (model.state) {
    case 'ready': return { icon: 'ok', text: 'Ready' };
    case 'cooling': return { icon: 'clock', text: until ? `Resting for ${formatDuration(until - nowSeconds())}` : 'Resting', until };
    case 'needs-key': return { icon: 'key', text: 'Needs a key' };
    case 'offline': return { icon: 'empty', text: model.location === 'this-pc' ? 'Not running' : 'Not reachable' };
    default: return { icon: 'off', text: 'Off' };
  }
}

function updateModelStatus() {
  const node = $('connection-status');
  if (app.closing || app.closed || node.textContent === 'App unavailable') return;
  if (!modelBook.loaded) { node.textContent = modelBook.error ? 'Connected' : 'Checking models…'; return; }
  const ready = usableModels().length;
  node.textContent = ready ? `${ready} ${ready === 1 ? 'model' : 'models'} ready` : 'No model ready';
}

function updateSetupNotice() { $('setup-notice').hidden = !(modelBook.loaded && usableModels().length === 0); }

// ---------- Loading ----------

function applyModelsBody(body) {
  if (!body || !Array.isArray(body.models)) throw new Error('The list of models could not be read. Refresh the page and try again.');
  modelBook.list = body.models.map(model => ({ ...model, provider_label: plainService(model.provider_label) }));
  if (typeof body.preference === 'string') modelBook.preference = body.preference;
  modelBook.lastRefresh = Number.isFinite(body.last_refresh) ? body.last_refresh : null;
  if (Array.isArray(body.providers)) modelBook.providers = body.providers;
  modelBook.loaded = true;
  modelBook.error = '';
  updateModelStatus();
  updateSetupNotice();
  renderModelsPage();
  window.updateGuide?.();
  if (takeoverRoutes) showTakeover(takeoverRoutes);
}

async function loadModels() {
  if (modelBook.loading) { modelBook.queued = true; return; }
  modelBook.loading = true;
  try { applyModelsBody(await api('/api/models')); }
  catch (error) { modelBook.error = error.message; updateModelStatus(); renderModelsPage(); window.updateGuide?.(); }
  finally {
    modelBook.loading = false;
    if (modelBook.queued) { modelBook.queued = false; loadModels(); }
  }
}

async function refreshFreeModels() {
  const body = await api('/api/models/refresh', { method: 'POST', body: '{}' });
  applyModelsBody(body);
  refreshUsage();
  return body;
}

window.afterStateRendered = () => { loadModels(); startUsage(); };
window.hasReadyModel = () => usableModels().length > 0;
window.modelsKnown = () => modelBook.loaded || Boolean(modelBook.error);
window.openModelsPage = () => { renderModelsPage(true); loadModels(); refreshUsage(); };
window.renderModelMeters = () => renderModelCards();

// ---------- The "Answered by" chip, the takeover banner and the unavailable panel ----------

function routeChip(route) {
  if (!route || typeof route !== 'object') return null;
  const details = element('details', null, 'route-chip');
  const summary = element('summary');
  summary.append(meterIcon('chip'), element('span', `Answered by ${routeName(route)}`));
  const body = element('div', null, 'route-detail');
  if (typeof route.why === 'string' && route.why) body.append(element('p', route.why));
  const attempts = Array.isArray(route.attempts) ? route.attempts : [];
  if (attempts.length) {
    body.append(element('p', attempts.length === 1 ? 'What happened' : 'What happened, in order', 'route-label'));
    const list = element('ol', null, 'route-attempts');
    for (const attempt of attempts) {
      const item = element('li', `${modelName(attempt.model_id)} ${attemptWords[attempt.outcome] || 'did not answer'}.`);
      if (typeof attempt.reason === 'string' && attempt.reason) item.append(element('small', attempt.reason));
      list.append(item);
    }
    body.append(list);
  }
  const used = (Number(route.usage?.input_tokens) || 0) + (Number(route.usage?.output_tokens) || 0);
  if (used > 0) body.append(element('p', `This used about ${formatCount(Math.round(used * 0.75))} words of the model’s allowance.`, 'route-label'));
  details.append(summary, body);
  return details;
}

function showRouteChip(slot, route) {
  const node = typeof slot === 'string' ? $(slot) : slot;
  const chip = routeChip(route);
  if (chip) node.replaceChildren(chip); else node.replaceChildren();
}

// "4:10 PM": when a resting model comes back, from the Models list.
function clockTime(unixSeconds) {
  return new Date(unixSeconds * 1000).toLocaleTimeString('en-US', { hour: 'numeric', minute: '2-digit' });
}

// The banner appears only when a different model gave the answer than the one asked first.
function takeoverSentence(route) {
  const attempts = Array.isArray(route?.attempts) ? route.attempts : [];
  if (attempts.length < 2 || !route.model_id || attempts[0].model_id === route.model_id) return null;
  const failed = attempts.find(attempt => attempt.outcome !== 'ok' && attempt.model_id !== route.model_id);
  if (!failed) return null;
  const verb = ({ limit: 'ran out', timeout: 'took too long', 'failed-check': 'gave an answer that did not pass the check' })[failed.outcome] || 'had a problem';
  const answerer = modelBook.list.some(model => model.id === route.model_id) ? modelName(route.model_id) : routeName(route);
  let text = `${modelName(failed.model_id)} ${verb}, so ${answerer} took over.`;
  const until = failed.outcome === 'limit' ? modelBook.list.find(model => model.id === failed.model_id)?.cooldown_until : null;
  if (Number.isFinite(until) && until > nowSeconds()) text += ` ${modelName(failed.model_id)} is back at ${clockTime(until)}.`;
  return text;
}

let takeoverRoutes = null;

function showTakeover(routes) {
  takeoverRoutes = [].concat(routes);
  const text = takeoverRoutes.map(takeoverSentence).find(Boolean);
  const banner = $('takeover-banner');
  if (!text) { takeoverRoutes = null; banner.replaceChildren(); return; }
  const dismiss = element('button', 'Dismiss', 'text-button');
  dismiss.type = 'button';
  dismiss.addEventListener('click', () => { takeoverRoutes = null; banner.replaceChildren(); });
  banner.replaceChildren(meterIcon('low'), element('p', text), dismiss);
}

// Called after every response from a route that asks a model.
window.afterModelCall = routes => {
  showTakeover(routes);
  refreshUsage();
  loadModels();
};

function unavailableButton(text, className, action) {
  const button = element('button', text, className);
  button.type = 'button';
  button.addEventListener('click', action);
  return button;
}

// The panel shown in place of an error line when no model could answer (HTTP 503).
function renderUnavailable(node, error, retry) {
  clearInterval(node.unavailableTimer);
  const token = {};
  node.unavailableToken = token;
  const actions = element('div', null, 'unavailable-actions');
  const result = element('p', null, 'unavailable-result');
  result.setAttribute('role', 'status');
  const openModels = unavailableButton('Open Models', 'button small', () => navigate('settings'));
  const refresh = unavailableButton('Refresh free models', 'button small', async () => {
    refresh.setAttribute('aria-disabled', 'true');
    result.textContent = 'Looking for models…';
    try {
      const body = await refreshFreeModels();
      result.textContent = (body.changes || []).join(' ') || 'Nothing new was found.';
    } catch (failure) { result.textContent = failure.message; }
    finally { refresh.removeAttribute('aria-disabled'); }
  });
  const again = unavailableButton('Try again', 'button small', () => {
    if (again.getAttribute('aria-disabled') === 'true') return;
    clearInterval(node.unavailableTimer);
    if (retry) retry(); else node.hidden = true;
  });
  const quiet = button => { button.className = 'text-button'; return button; };
  switch (error.reason) {
    case 'needs-setup': actions.append(openModels); break;
    case 'no-models': actions.append(refresh, quiet(openModels)); break;
    case 'all-resting': actions.append(again, quiet(openModels)); break;
    case 'all-failed': actions.append(again, quiet(openModels), quiet(refresh)); break;
    default: actions.append(openModels, quiet(refresh));
  }
  node.replaceChildren(element('p', error.message, 'unavailable-sentence'), actions, result);
  node.className = 'notice error unavailable';
  node.hidden = false;
  if (error.reason === 'all-resting' && Number.isFinite(error.nextReadyAt)) {
    const tick = () => {
      if (!node.isConnected || node.hidden || node.unavailableToken !== token) { clearInterval(node.unavailableTimer); return; }
      const left = error.nextReadyAt - nowSeconds();
      if (left > 0) { again.setAttribute('aria-disabled', 'true'); again.textContent = `Try again in ${formatCountdown(left)}`; }
      else { again.removeAttribute('aria-disabled'); again.textContent = 'Try again'; clearInterval(node.unavailableTimer); }
    };
    tick();
    node.unavailableTimer = setInterval(tick, 1000);
  }
}
window.renderUnavailable = renderUnavailable;

// ---------- Model cards ----------

function qualityWords(quality) {
  if (!quality || !Number.isFinite(quality.score)) return 'Quality not known yet';
  const score = Math.round(quality.score * 100);
  const basis = ({ estimate: 'estimated from the model’s name', 'check-up': 'measured by a quality check', results: `from ${formatCount(quality.samples || 0)} real ${quality.samples === 1 ? 'answer' : 'answers'}` })[quality.basis] || 'estimated';
  return `Quality ${score} out of 100, ${basis}`;
}

function modelCard(model, index) {
  const info = stateInfo(model);
  const card = element('article', null, 'model-card');
  card.dataset.modelId = model.id;
  card.dataset.state = model.state;
  const titleId = `model-title-${index}`;
  card.setAttribute('aria-labelledby', titleId);
  const head = element('div', null, 'model-head');
  const title = element('h3', model.name);
  title.id = titleId;
  const badge = element('span', null, 'state-badge');
  badge.dataset.state = model.state;
  if (info.until) badge.dataset.until = String(info.until);
  badge.append(meterIcon(info.icon), element('span', info.text));
  head.append(title, badge);
  const origin = ({ bundled: 'Built in', saved: 'Added by you', discovered: 'Found by Study Coach' })[model.origin] || '';
  card.append(head, element('p', [model.provider_label, model.location === 'this-pc' ? 'on this PC' : 'online', origin].filter(Boolean).join(' · '), 'model-where'));
  if ((model.state === 'needs-key' || model.state === 'offline') && model.state_reason) card.append(element('p', model.state_reason, 'model-reason'));

  const facts = element('div', null, 'model-facts');
  const quality = element('div', null, 'model-quality');
  const bar = element('span', null, 'meter-bar');
  bar.setAttribute('aria-hidden', 'true');
  bar.dataset.known = String(Number.isFinite(model.quality?.score));
  const fill = element('span');
  fill.style.width = `${Math.round((model.quality?.score ?? 0) * 100)}%`;
  bar.append(fill);
  quality.append(element('span', qualityWords(model.quality)), bar);
  facts.append(quality, element('p', Number.isFinite(model.context_window) ? `Memory size: about ${formatCount(Math.round(model.context_window * 0.75))} words` : 'Memory size: not known', 'model-memory'));
  card.append(facts);

  const usage = usageFor(model.id);
  const meterBox = element('div', null, 'model-meters');
  if (usage) meterBox.append(meterRow('Requests', usage.requests, model.provider_label), meterRow('Amount of text', usage.tokens, model.provider_label));
  else meterBox.append(element('p', 'Usage numbers are not available right now.', 'muted'));
  card.append(meterBox);

  const controls = element('div', null, 'model-controls');
  const switchLabel = element('label', null, 'switch');
  const toggle = element('input');
  toggle.type = 'checkbox';
  toggle.setAttribute('role', 'switch');
  toggle.checked = Boolean(model.enabled);
  toggle.dataset.focus = 'switch';
  toggle.setAttribute('aria-label', `Use ${model.name}`);
  toggle.addEventListener('change', () => setModelEnabled(model, toggle));
  switchLabel.append(toggle, element('span', null, 'switch-track'), element('span', model.enabled ? 'On' : 'Off', 'switch-label'));
  switchLabel.querySelector('.switch-track').setAttribute('aria-hidden', 'true');
  controls.append(switchLabel);

  const phase = checkups.get(model.id);
  const check = element('button', phase === 'running' ? 'Checking…' : 'Check quality', 'text-button');
  check.type = 'button';
  check.dataset.focus = 'checkup';
  check.disabled = model.state !== 'ready' || phase === 'running';
  check.setAttribute('aria-label', `Check the quality of ${model.name}`);
  check.addEventListener('click', () => { checkups.set(model.id, 'confirm'); renderModelCards(); });
  controls.append(check);
  card.append(controls);
  if (model.state !== 'ready') card.append(element('p', 'A quality check is available when the model is ready.', 'field-hint model-hint'));
  if (phase === 'confirm') {
    const confirm = element('div', null, 'checkup-confirm');
    confirm.setAttribute('role', 'group');
    confirm.setAttribute('aria-label', `Quality check for ${model.name}`);
    const start = element('button', 'Start the check', 'button small');
    start.type = 'button';
    start.dataset.focus = 'checkup-start';
    start.addEventListener('click', () => runCheckup(model));
    const cancel = element('button', 'Not now', 'text-button');
    cancel.type = 'button';
    cancel.dataset.focus = 'checkup-cancel';
    cancel.addEventListener('click', () => {
      checkups.delete(model.id);
      renderModelCards();
      $('model-cards').querySelector(`[data-model-id="${CSS.escape(model.id)}"] [data-focus="checkup"]`)?.focus();
    });
    confirm.append(element('p', 'A quality check asks this model five short questions with known answers. It uses about 5 requests from its allowance.'), start, cancel);
    card.append(confirm);
  }
  if (phase === 'running') card.append(element('p', 'Asking the five questions. This can take a minute.', 'muted model-hint'));
  if (checkupErrors.has(model.id)) card.append(element('p', checkupErrors.get(model.id), 'model-error'));
  return card;
}

function renderModelCards() {
  if (app.page !== 'settings') return;
  const host = $('model-cards');
  const active = document.activeElement;
  const keep = host.contains(active) && active.dataset.focus ? [active.closest('.model-card')?.dataset.modelId, active.dataset.focus] : null;
  host.replaceChildren(...modelBook.list.map(modelCard));
  $('models-empty').hidden = modelBook.list.length > 0;
  $('models-empty').textContent = modelBook.error
    ? `The list of models could not be loaded. ${modelBook.error}`
    : modelBook.loaded ? 'No models yet. Choose Refresh free models, or add a free model below.' : 'Loading your models…';
  if (keep?.[0]) host.querySelector(`[data-model-id="${CSS.escape(keep[0])}"] [data-focus="${keep[1]}"]`)?.focus({ preventScroll: true });
}

function updateRestingBadges() {
  for (const badge of document.querySelectorAll('.state-badge[data-until]')) {
    const left = Number(badge.dataset.until) - nowSeconds();
    badge.lastElementChild.textContent = left > 0 ? `Resting for ${formatDuration(left)}` : 'Ready soon';
  }
}
setInterval(() => { if (app.page === 'settings' && document.visibilityState === 'visible') updateRestingBadges(); }, 15000);

// The switch stays enabled while the change is saved, so keyboard focus is not lost when
// the cards are drawn again.
async function setModelEnabled(model, toggle) {
  message('models-message', '');
  try {
    applyModelsBody(await api('/api/models/preferences', { method: 'POST', body: JSON.stringify({ enabled: { [model.id]: toggle.checked } }) }));
    message('models-message', `${model.name} is now ${toggle.checked ? 'on' : 'off'}.`);
    refreshUsage();
  } catch (error) {
    toggle.checked = !toggle.checked;
    message('models-message', error.message, true);
  }
}

async function runCheckup(model) {
  checkups.set(model.id, 'running');
  checkupErrors.delete(model.id);
  renderModelCards();
  try {
    const updated = await api('/api/models/checkup', { method: 'POST', body: JSON.stringify({ id: model.id }) });
    if (updated && typeof updated === 'object' && updated.id === model.id) modelBook.list = modelBook.list.map(item => item.id === model.id ? { ...item, ...updated } : item);
    const score = modelBook.list.find(item => item.id === model.id)?.quality?.score;
    message('models-message', `Quality check finished for ${model.name}.${Number.isFinite(score) ? ` Quality is now ${Math.round(score * 100)} out of 100.` : ''}`);
    refreshUsage();
  } catch (error) { checkupErrors.set(model.id, error.message); }
  finally { checkups.delete(model.id); renderModelCards(); }
}

// ---------- The rest of the page ----------

function renderPreference() {
  const group = $('preference-options');
  if (group.dataset.rendered === modelBook.preference && group.children.length > 1) return;
  const chosen = preferenceChoices.some(choice => choice[0] === modelBook.preference) ? modelBook.preference : 'quality';
  group.replaceChildren(element('legend', 'How Study Coach chooses', 'sr-only'));
  for (const [value, label, hint] of preferenceChoices) {
    const row = element('label', null, 'choice-row');
    const radio = element('input');
    radio.type = 'radio';
    radio.name = 'model-preference';
    radio.value = value;
    radio.checked = value === chosen;
    radio.addEventListener('change', () => savePreference(value));
    const words = element('span', null, 'choice-words');
    words.append(element('strong', label), element('small', hint));
    row.append(radio, words);
    group.append(row);
  }
  group.dataset.rendered = modelBook.preference;
}

async function savePreference(value) {
  message('models-message', '');
  try {
    applyModelsBody(await api('/api/models/preferences', { method: 'POST', body: JSON.stringify({ preference: value }) }));
    message('models-message', `Study Coach will now choose by: ${preferenceChoices.find(choice => choice[0] === value)[1]}.`);
  } catch (error) { message('models-message', error.message, true); renderPreference(); }
}

function cardNeed(provider) {
  const value = provider.needs_card;
  if (value === true || value === 'yes') return 'You need a payment card';
  if (value === false || value === 'no') return 'No payment card needed';
  return 'Payment card: not stated';
}

function safeLink(url) {
  try { const parsed = new URL(url); return parsed.protocol === 'https:' ? parsed.href : null; } catch { return null; }
}

function starterModel(provider) {
  const bundled = app.state?.profiles?.find(profile => profile.provider === provider.id && !String(profile.id).startsWith('custom-'));
  if (bundled?.model) return bundled.model;
  return provider.starter_model || '';
}

function renderWizardProviders() {
  const group = $('wizard-providers');
  const signature = JSON.stringify(modelBook.providers);
  if (signature === modelBook.providerSignature) return;
  modelBook.providerSignature = signature;
  group.replaceChildren(element('legend', 'Provider', 'sr-only'));
  if (!modelBook.providers.length) {
    group.append(element('p', 'The list of providers is not available. Use Another compatible service under Advanced.', 'muted'));
    return;
  }
  for (const [index, provider] of modelBook.providers.entries()) {
    const card = element('div', null, 'provider-card');
    const label = element('label', null, 'provider-pick');
    const radio = element('input');
    radio.type = 'radio';
    radio.name = 'wizard-provider';
    radio.value = provider.id;
    radio.id = `wizard-provider-${index}`;
    radio.checked = wizard.provider?.id === provider.id;
    radio.addEventListener('change', () => chooseProvider(provider));
    label.append(radio, element('strong', provider.label));
    card.append(label, element('p', plainWords(provider.free_allowance), 'provider-free'), element('p', cardNeed(provider), 'provider-card-need'));
    if (provider.data_note) card.append(element('p', `What happens to your text: ${provider.data_note}`, 'provider-note'));
    const href = safeLink(provider.key_page);
    if (href) {
      const link = element('a', 'Open the key page');
      link.href = href;
      link.target = '_blank';
      link.rel = 'noopener noreferrer';
      link.setAttribute('aria-label', `Open the ${provider.label} key page in a new tab`);
      card.append(link);
    }
    group.append(card);
  }
}

function chooseProvider(provider) {
  wizard.provider = provider;
  $('wizard-account-field').hidden = !String(provider.endpoint || '').includes('{account_id}');
  if (!wizard.modelEdited) $('wizard-model').value = starterModel(provider);
  $('wizard-result').replaceChildren();
  message('wizard-message', '');
  updateWizardButton();
}

function updateWizardButton() {
  const needsAccount = !$('wizard-account-field').hidden;
  $('wizard-find').disabled = wizard.busy || !wizard.provider || !$('wizard-key').value.trim() || !$('wizard-model').value.trim() || (needsAccount && !$('wizard-account').value.trim());
}

async function findMyModels(event) {
  event.preventDefault();
  const provider = wizard.provider;
  if (!provider || wizard.busy) return;
  const key = $('wizard-key').value.trim();
  const model = $('wizard-model').value.trim();
  let endpoint = String(provider.endpoint || '');
  if (endpoint.includes('{account_id}')) {
    const account = $('wizard-account').value.trim();
    if (!/^[A-Za-z0-9]{8,64}$/.test(account)) { message('wizard-message', 'Copy your account ID exactly as the key page shows it. It uses only letters and numbers.', true); $('wizard-account').focus(); return; }
    endpoint = endpoint.replace('{account_id}', account);
  }
  wizard.busy = true;
  updateWizardButton();
  $('wizard-find').textContent = 'Looking for models…';
  $('wizard-result').replaceChildren();
  message('wizard-message', '');
  try {
    // Ask the service once with this key before anything is saved, so a typo is caught here.
    const test = await api('/api/connections/test', { method: 'POST', body: JSON.stringify({ provider: provider.id, model, endpoint, api_key: key }) });
    if (!test.ok) {
      message('wizard-message', test.message, true);
      if (test.reason === 'model') { $('wizard-model-choice').open = true; $('wizard-model').focus(); }
      else if (test.reason === 'key') $('wizard-key').focus();
      return;
    }
    const known = (app.state?.providers || []).some(item => item.id === provider.id && item.id !== 'custom');
    const state = await api('/api/connections', { method: 'POST', body: JSON.stringify({ provider: known ? provider.id : 'custom', name: `${provider.label} · ${model}`.slice(0, 80), model, endpoint, api_key: key }) });
    $('wizard-key').value = '';
    renderState(state);
    let body;
    try { body = await refreshFreeModels(); }
    catch (error) { message('wizard-message', `Your key is saved, but the models could not be listed yet. ${error.message}`, true); return; }
    const found = body.models.filter(item => item.provider === provider.id || item.provider_label === provider.label);
    const lines = [element('p', found.length ? `Found ${found.length} ${found.length === 1 ? 'model' : 'models'} from ${provider.label}.` : `Your key is saved, but ${provider.label} listed no models yet. Try Refresh free models again in a minute.`)];
    if (found.length) {
      const list = element('ul', null, 'found-models');
      for (const item of found) list.append(element('li', `${item.name}: ${stateInfo(item).text}`));
      lines.push(list);
    }
    if ((body.changes || []).length) {
      const changes = element('ul', null, 'change-list');
      for (const sentence of body.changes) changes.append(element('li', sentence));
      lines.push(changes);
    }
    $('wizard-result').replaceChildren(...lines);
  } catch (error) { message('wizard-message', error.message, true); }
  finally {
    wizard.busy = false;
    $('wizard-find').textContent = 'Find my models';
    updateWizardButton();
  }
}

function renderModelsPage(force = false) {
  if (app.page !== 'settings') return;
  renderModelCards();
  renderPreference();
  renderWizardProviders();
  $('models-last-refresh').textContent = modelBook.lastRefresh ? `Last refreshed ${formatAgo(modelBook.lastRefresh)}.` : 'Not refreshed yet.';
  if (force) updateRestingBadges();
}

$('models-refresh').addEventListener('click', async () => {
  const button = $('models-refresh');
  button.disabled = true;
  button.textContent = 'Looking for models…';
  $('models-refresh-result').replaceChildren();
  try {
    const body = await refreshFreeModels();
    const sentences = body.changes || [];
    if (!sentences.length) $('models-refresh-result').append(element('p', 'Nothing new. Your list is up to date.'));
    else {
      const list = element('ul', null, 'change-list');
      for (const sentence of sentences) list.append(element('li', sentence));
      $('models-refresh-result').append(element('p', 'What changed', 'route-label'), list);
    }
  } catch (error) { $('models-refresh-result').append(element('p', error.message, 'model-error')); }
  finally { button.disabled = false; button.textContent = 'Refresh free models'; }
});
$('wizard-form').addEventListener('submit', findMyModels);
for (const id of ['wizard-key', 'wizard-model', 'wizard-account']) $(id).addEventListener('input', () => { if (id === 'wizard-model') wizard.modelEdited = true; updateWizardButton(); });
updateWizardButton();
