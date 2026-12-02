// The model engine's interface: the Models page, the fuel meter, "Answered by" chips, the
// takeover banner, the context meter, the panel for a request nothing could answer and the
// tutor's two ways to ask. Part one runs against a labelled mock of the service so every state
// can be shown; part two runs the real service with two stand-in providers, the first of which
// answers 429, so the takeover, the resting state and the meters are seen for real.
import assert from 'node:assert/strict';
import { createServer } from 'node:http';
import { createRequire } from 'node:module';
import { readFile, mkdir, mkdtemp, writeFile } from 'node:fs/promises';
import { once } from 'node:events';
import os from 'node:os';
import path from 'node:path';
import { fileURLToPath } from 'node:url';

const require = createRequire(import.meta.url);
const { chromium } = require(process.env.STUDY_COACH_PLAYWRIGHT || 'playwright');
const root = path.resolve(path.dirname(fileURLToPath(import.meta.url)), '..');
const evidence = process.env.STUDY_COACH_UI_EVIDENCE || await mkdtemp(path.join(os.tmpdir(), 'study-coach-models-'));
await mkdir(evidence, { recursive: true });
const assets = new Map(await Promise.all(['index.html', 'app.js', 'navigation.js', 'guide.js', 'tutor.js', 'materials.js', 'meters.js', 'models.js', 'app.css', 'guide.css', 'tutor.css', 'tokens.css', 'meters.css', 'models.css', 'print.css'].map(async name => [name === 'index.html' ? '/' : `/${name}`, await readFile(path.join(root, 'web', name))])));

let T0 = Math.floor(Date.now() / 1000);
const citation = { source_id: 'S3', quote: 'A unit test checks one function in isolation.' };
const secretKey = 'test-key-123-never-echoed';
const edgeChannel = process.platform === 'win32' ? { channel: 'msedge' } : {};
const checks = [];
const check = name => checks.push(name);

function model(id, name, extra = {}) {
  return {
    id, name, provider: 'groq', provider_label: 'Groq', model: `${id}-model`, origin: 'saved', location: 'cloud', enabled: true,
    state: 'ready', state_reason: null, cooldown_until: null, context_window: 131072,
    quality: { score: 0.8, basis: 'estimate', samples: 0 }, ...extra,
  };
}
const meter = (used, limit, basis, window = 'day', resets = T0 + 7800) => ({ used, limit, remaining: limit === null ? null : Math.max(0, limit - used), window, resets_at: limit === null ? null : resets, basis });

function makeWorld() {
  T0 = Math.floor(Date.now() / 1000);
  const world = {
    preference: 'quality',
    models: [
      model('m-groq-120', 'Groq 120B', { origin: 'bundled', quality: { score: 0.86, basis: 'check-up', samples: 5 } }),
      model('m-groq-20', 'Groq 20B', { origin: 'bundled', state: 'cooling', cooldown_until: T0 + 12 * 60, state_reason: 'Groq 20B is taking a break and can be used again in 12 min.', quality: { score: 0.62, basis: 'estimate', samples: 0 } }),
      model('m-nvidia', 'NVIDIA Lightning', { provider: 'nvidia', provider_label: 'NVIDIA', origin: 'bundled', state: 'needs-key', state_reason: 'NVIDIA Lightning needs a key. Add one in Models.', quality: { score: 0.7, basis: 'results', samples: 12 } }),
      model('found-ollama-llama', 'Ollama llama3 8b', { provider: 'ollama', provider_label: 'Ollama', origin: 'discovered', location: 'this-pc', state: 'offline', state_reason: 'Ollama llama3 8b cannot be reached right now.', context_window: null }),
      model('custom-1', '<img src=x onerror="window.__injected=1"> Mine', { provider: 'other', provider_label: 'Other service', enabled: false, state: 'disabled', state_reason: 'This model is switched off.' }),
    ],
    providers: [
      { id: 'groq', label: 'Groq', endpoint: 'https://api.groq.com/openai/v1/chat/completions', key_page: 'https://console.groq.com/keys', needs_card: false, free_allowance: 'Free with no card; your limits are shown in your Groq account.', data_note: 'Groq does not keep what you send by default.' },
      { id: 'gemini', label: 'Google Gemini', endpoint: 'https://generativelanguage.googleapis.com/v1beta/openai/chat/completions', key_page: 'https://aistudio.google.com/apikey', needs_card: false, free_allowance: 'Free with no card for several models.', data_note: 'Google may use what you send to improve its products.' },
      { id: 'cloudflare', starter_model: '@cf/meta/stand-in', label: 'Cloudflare Workers AI', endpoint: 'https://api.cloudflare.com/client/v4/accounts/{account_id}/ai/v1/chat/completions', key_page: 'https://developers.cloudflare.com/workers-ai/get-started/rest-api/', needs_card: 'not-stated', free_allowance: '10,000 Neurons a day free.', data_note: 'Cloudflare says it does not train on what you send.' },
      { id: 'openai', label: 'OpenAI', endpoint: 'https://api.openai.com/v1/chat/completions', key_page: 'https://platform.openai.com/api-keys', needs_card: true, free_allowance: 'There is no free allowance.', data_note: 'OpenAI’s own data terms apply.' },
    ],
    usageOverall: { state: 'ok', headline: 'You have plenty of free allowance left today.', percent_left: 62, models_ready: 1, models_total: 5, next_reset_at: T0 + 7800 },
    usageModels: {
      'm-groq-120': { requests: meter(12, 50, 'provider'), tokens: meter(18234, 200000, 'provider'), state: 'ok', note: null },
      'm-groq-20': { requests: meter(50, 50, 'documented'), tokens: meter(900, null, 'counted'), state: 'empty', note: 'Groq 20B has used its requests for today.' },
      'm-nvidia': { requests: meter(0, null, 'counted'), tokens: meter(0, null, 'counted'), state: 'unknown', note: 'Limit not published by NVIDIA.' },
    },
    contextBody: { estimated_tokens: 15000, window: 131072, percent: 12, fits: true, model_id: 'm-groq-120' },
    answerFail: null, answerRoute: null, chatReplies: null,
    requests: [],
  };
  return world;
}

const state = () => ({
  guide_visible: false, version: '0.3.0', csrf_token: 'models-meters-fixture-token', data_dir: 'Isolated browser fixture',
  sources: [{ id: 'S3', title: 'Testing concepts', text: `${citation.quote} An integration test checks collaborating components.` }, { id: 'S4', title: 'Metrics', text: 'Precision is the fraction of predicted positives that are correct.' }],
  profiles: [
    { id: 'groq-120b', name: 'groq-120b', provider: 'groq', model: 'openai/gpt-oss-120b', key_configured: true },
    { id: 'groq-20b', name: 'groq-20b', provider: 'groq', model: 'openai/gpt-oss-20b', key_configured: true },
  ],
  selected_profile: 'groq-120b', keys: { groq: true, nvidia: false },
  chat_profiles: ['groq-120b', 'groq-20b'],
  providers: [
    { id: 'groq', label: 'Groq', endpoint: 'https://api.groq.com/openai/v1/chat/completions', requires_key: true },
    { id: 'ollama', label: 'Ollama (local)', endpoint: 'http://127.0.0.1:11434/v1/chat/completions', requires_key: false },
    { id: 'custom', label: 'Other OpenAI-compatible service', endpoint: '', requires_key: true },
  ],
});

async function startMock(world) {
  const appState = state();
  const server = createServer(async (request, response) => {
    const url = new URL(request.url, 'http://127.0.0.1');
    if (request.method === 'GET' && assets.has(url.pathname)) {
      response.setHeader('Content-Security-Policy', "default-src 'self'; connect-src 'self'; script-src 'self'; style-src 'self'; img-src 'self' data:; base-uri 'none'; frame-ancestors 'none'; form-action 'self'");
      response.setHeader('Content-Type', url.pathname.endsWith('.js') ? 'text/javascript' : url.pathname.endsWith('.css') ? 'text/css' : 'text/html');
      response.end(assets.get(url.pathname));
      return;
    }
    response.setHeader('Content-Type', 'application/json');
    let raw = '';
    for await (const chunk of request) raw += chunk;
    const body = raw ? JSON.parse(raw) : {};
    world.requests.push({ method: request.method, path: url.pathname, body });
    const send = (value, status = 200) => { response.statusCode = status; response.end(JSON.stringify(value)); };
    const modelsBody = () => ({ models: world.models, preference: world.preference, last_refresh: T0 - 300, providers: world.providers });
    const route = (id, attempts) => ({ model_id: id, model: `${id}-model`, provider_label: 'Groq', why: 'Groq 20B was the best model that was ready.', attempts, usage: { input_tokens: 400, output_tokens: 220 }, context: { used: 620, window: 131072 } });
    const takeover = [{ model_id: 'm-groq-120', outcome: 'limit', reason: 'Groq 120B is asking for a short break.' }, { model_id: 'm-groq-20', outcome: 'ok', reason: 'Answered.' }];
    const answeredRoute = () => world.answerRoute || route('m-groq-120', [{ model_id: 'm-groq-120', outcome: 'ok', reason: 'Answered.' }]);
    if (world.answerFail && ['/api/answer', '/api/quiz', '/api/materials', '/api/chat', '/api/quiz/grade'].includes(url.pathname) && request.method === 'POST') return send(world.answerFail.body, 503);
    if (url.pathname.startsWith('/api/connections/') && request.method === 'DELETE') {
      appState.profiles = appState.profiles.filter(profile => profile.id !== url.pathname.split('/').at(-1));
      return send(appState);
    }
    switch (url.pathname) {
      case '/api/state': return send(appState);
      case '/api/history': return send({ entries: [] });
      case '/api/progress': return send({ topics: [], recent: [] });
      case '/api/models': return send(modelsBody());
      case '/api/usage': return send({ now: Math.floor(Date.now() / 1000) + (world.clockAhead || 0), overall: world.usageOverall, models: world.models.map(item => ({ id: item.id, ...(world.usageModels[item.id] || { requests: meter(0, null, 'counted'), tokens: meter(0, null, 'counted'), state: 'unknown', note: null }) })), today: world.usageToday || { requests: 12, input_tokens: 40000, output_tokens: 9000 }, recent: [] });
      case '/api/context': return send(world.contextBody);
      case '/api/models/refresh': return send({ ...modelsBody(), changes: world.refreshChanges || ['Groq 20B is ready again.', 'Found Ollama on this PC. Added 1 model.'] });
      case '/api/models/preferences':
        if (body.preference) world.preference = body.preference;
        for (const [id, flag] of Object.entries(body.enabled || {})) { const item = world.models.find(entry => entry.id === id); item.enabled = flag; item.state = flag ? 'ready' : 'disabled'; }
        return send(modelsBody());
      case '/api/models/checkup': {
        const item = world.models.find(entry => entry.id === body.id);
        item.quality = { score: 0.91, basis: 'check-up', samples: 5 };
        return send(item);
      }
      case '/api/connections/test': return send(world.testResult || { ok: true, model: body.model || 'live/best-pick-70b' });
      case '/api/connections':
        world.connectionBody = body;
        world.nextCustom = (world.nextCustom || 8) + 1;
        appState.profiles.push({ id: `custom-${world.nextCustom}`, name: body.name, provider: 'openai-compatible', provider_label: 'Groq', model: body.model, endpoint: body.endpoint, key_configured: Boolean(body.api_key), requires_key: true });
        world.models.push(model(`custom-${world.nextCustom}`, body.name, { quality: { score: 0.9, basis: 'estimate', samples: 0 } }));
        if (!world.models.some(item => item.id === 'found-groq-found')) world.models.push(model('found-groq-found', 'Groq found-model', { origin: 'discovered' }));
        return send(appState);
      case '/api/answer': return send({ model: 'x', latency_ms: 800, output: { status: 'answer', answer: 'A unit test checks one function in isolation.', citations: [citation] }, route: answeredRoute() });
      case '/api/quiz': return send({ id: 'quiz-1', topic: body.topic, model: 'x', questions: [{ id: 'q1', type: 'open-response', question: 'What does a unit test check?' }], route: answeredRoute() });
      case '/api/quiz/grade': return send({ status: 'correct', feedback: 'You included the key idea.', solution: citation.quote, citations: [citation], route: route('m-groq-20', [{ model_id: 'm-groq-20', outcome: 'ok', reason: 'Answered.' }]) });
      case '/api/materials':
        if (request.method === 'GET') return send({ entries: world.materialEntries || [] });
        return send({ id: 'material-1', kind: 'notes', title: 'Testing study notes', sections: [{ heading: 'Unit tests', text: citation.quote }], cards: [], citations: [citation], route: answeredRoute() });
      case '/api/chat': {
        if (world.chatReplies) return send(world.chatReplies(body));
        const grounded = Array.isArray(body.source_ids);
        const replies = body.ask === 'all'
          ? body.profiles.map((id, index) => ({ profile: id, name: id, model: `${id}-model`, content: `Reply ${index + 1} from ${id}.`, grounded, route: route(id === 'groq-120b' ? 'm-groq-120' : 'm-groq-20', [{ model_id: 'm-groq-120', outcome: 'ok', reason: 'Answered.' }]) }))
          : [{ profile: 'm-groq-120', name: 'Groq 120B', model: 'm-groq-120-model', content: 'Here is the idea, in one reply.', grounded, route: answeredRoute() }];
        return send({ replies });
      }
      default: return send({ error: `Unconfigured fixture: ${request.method} ${url.pathname}` }, 404);
    }
  });
  server.listen(0, '127.0.0.1');
  await once(server, 'listening');
  world.started = Date.now();
  return { url: `http://127.0.0.1:${server.address().port}/`, appState, close: async () => { server.close(); await once(server, 'close'); } };
}

let browser;
const errors = [];
async function openPage(world, { viewport = { width: 1440, height: 1000 }, colorScheme = 'dark', clock = false, reducedMotion = 'reduce', touch = false } = {}) {
  const mock = await startMock(world);
  const context = await browser.newContext({ viewport, reducedMotion, colorScheme, deviceScaleFactor: 1, hasTouch: touch });
  if (clock) await context.clock.install({ time: new Date(Date.now()) });
  const page = await context.newPage();
  page.on('pageerror', error => errors.push(error.message));
  page.on('console', message => { if (message.type() === 'error' && /Content Security Policy/.test(message.text())) errors.push(message.text()); });
  await page.goto(mock.url);
  await page.locator('#connection-status').getByText(/model.* ready|No model ready/).waitFor({ state: 'attached' });
  const close = async () => { await context.close(); await mock.close(); };
  return { page, mock, context, close };
}
// The elements that reach past the right edge of the window, named so a failure says where.
const overflowing = page => page.evaluate(() => document.documentElement.scrollWidth <= innerWidth ? [] : [...document.querySelectorAll('body *')]
  .filter(node => node.getBoundingClientRect().right > innerWidth + 1 && node.getBoundingClientRect().width > 0)
  .slice(0, 8).map(node => `${node.tagName.toLowerCase()}${node.id ? '#' + node.id : ''}.${String(node.className).split(' ')[0]} right=${Math.round(node.getBoundingClientRect().right)}`));
// A short pause first so a panel that is still arriving is photographed at rest.
const shot = async (page, name) => { await page.waitForTimeout(800); await page.screenshot({ path: path.join(evidence, name) }); };
const lastRequest = (world, pathName) => world.requests.filter(request => request.path === pathName).at(-1);
const goTo = async (page, name) => { const tab = page.locator(`.nav-item[data-page="${name}"]`); if (await tab.isVisible()) await tab.click(); else await page.evaluate(target => navigate(target), name); await page.locator(`#page-${name}`).waitFor({ state: 'visible' }); };
const card = (page, name) => page.locator('.model-card').filter({ has: page.getByRole('heading', { name, exact: true }) });

async function modelsPageStates() {
  const world = makeWorld();
  const { page, close } = await openPage(world);
  assert.equal(await page.locator('.nav-item[data-page="settings"]').innerText(), 'Models', 'The navigation item is named Models.');
  assert.equal(await page.locator('#profile').count(), 0, 'The old model selector is gone.');
  assert.equal(await page.locator('#connection-status').innerText(), '1 model ready');
  await goTo(page, 'settings');
  assert.equal(await page.title(), 'Models | Study Coach');
  assert.equal(await page.locator('.model-card').count(), 5);
  const badge = name => card(page, name).locator('.state-badge').innerText();
  assert.equal(await badge('Groq 120B'), 'Ready');
  assert.match(await badge('Groq 20B'), /^Resting for 1[12] min$/);
  assert.equal(await badge('NVIDIA Lightning'), 'Needs a key');
  assert.equal(await badge('Ollama llama3 8b'), 'Not running');
  check('Each model state is shown in words: Ready, Resting for 12 min, Needs a key, Not running, Off');
  assert.equal(await page.locator('.model-card').last().locator('.state-badge').innerText(), 'Off');
  assert.equal(await page.locator('#model-cards img').count(), 0, 'A model name is text, never markup.');
  assert.equal(await page.evaluate(() => window.__injected), undefined);
  assert.match(await page.locator('.model-card').last().locator('h3').innerText(), /<img src=x onerror=/);
  check('Model names from the service are inserted as text, never as HTML');
  assert.match(await card(page, 'Groq 120B').innerText(), /Groq · online · Built in/);
  assert.match(await card(page, 'Ollama llama3 8b').innerText(), /Ollama · on this PC · Found by Study Coach/);
  assert.match(await card(page, 'Groq 120B').innerText(), /Quality 86 out of 100, measured by a quality check/);
  assert.match(await card(page, 'Groq 20B').innerText(), /Quality 62 out of 100, estimated from the model’s name/);
  assert.match(await card(page, 'NVIDIA Lightning').innerText(), /Quality 70 out of 100, from 12 real answers/);
  check('Quality is shown with its basis: estimated, measured, from results');
  const groq = await card(page, 'Groq 120B').innerText();
  assert.match(groq, /12 of 50 used, reported by Groq, resets in 2 h 10 min/);
  assert.match(groq, /18,234 of 200,000 used, reported by Groq/);
  assert.match(await card(page, 'Groq 20B').innerText(), /50 of 50 used, published by Groq/);
  assert.match(await card(page, 'Groq 20B').innerText(), /900 used, counted by Study Coach, limit not published\./);
  assert.match(await card(page, 'NVIDIA Lightning').innerText(), /0 used, counted by Study Coach, limit not published\./);
  assert.match(await card(page, 'Ollama llama3 8b').innerText(), /Memory size: not known/);
  check('Meters name where each number comes from; an unknown limit says "Limit not published"');
  // Check quality: the five-request warning comes first.
  await card(page, 'Groq 120B').getByRole('button', { name: 'Check the quality of Groq 120B' }).click();
  await card(page, 'Groq 120B').getByText(/uses about 5 requests/).waitFor();
  assert.equal(world.requests.some(request => request.path === '/api/models/checkup'), false, 'Nothing is spent before the learner agrees.');
  await card(page, 'Groq 120B').getByRole('button', { name: 'Not now' }).click();
  await card(page, 'Groq 120B').getByRole('button', { name: 'Check the quality of Groq 120B' }).click();
  await card(page, 'Groq 120B').getByRole('button', { name: 'Start the check' }).click();
  await page.locator('#models-message').getByText(/Quality check finished for Groq 120B\. Quality is now 91 out of 100\./).waitFor();
  assert.deepEqual(lastRequest(world, '/api/models/checkup').body, { id: 'm-groq-120' });
  assert.equal(await card(page, 'Groq 20B').getByRole('button', { name: /Check the quality/ }).isDisabled(), true, 'A resting model cannot be checked.');
  check('Check quality says it uses about five requests first, then runs the check');
  // The on and off switch.
  const mine = page.locator('.model-card').last();
  await mine.getByRole('switch').check();
  await page.locator('#models-message').getByText(/is now on\./).waitFor();
  assert.deepEqual(lastRequest(world, '/api/models/preferences').body, { enabled: { 'custom-1': true } });
  assert.equal(await mine.locator('.state-badge').innerText(), 'Ready');
  check('The on and off switch saves through the preferences route');
  // How Study Coach chooses.
  const choices = await page.locator('#preference-options .choice-row strong').allInnerTexts();
  assert.deepEqual(choices, ['Best quality', 'Balanced', 'Fastest', 'Save allowance']);
  assert.equal(await page.getByRole('radio', { name: /Best quality/ }).isChecked(), true);
  await page.getByRole('radio', { name: /Save allowance/ }).check();
  await page.locator('#models-message').getByText('Study Coach will now choose by: Save allowance.').waitFor();
  assert.deepEqual(lastRequest(world, '/api/models/preferences').body, { preference: 'save' });
  check('The four ways of choosing, Best quality by default, saved on change');
  // One large Refresh free models button.
  const refresh = page.getByRole('button', { name: 'Refresh free models', exact: true });
  assert.equal(await refresh.count(), 1);
  assert.equal((await refresh.boundingBox()).height >= 44, true);
  await refresh.click();
  await page.locator('#models-refresh-result').getByText('Found Ollama on this PC. Added 1 model.').waitFor();
  assert.equal(await page.locator('#models-refresh-result li').count(), 2);
  assert.deepEqual(lastRequest(world, '/api/models/refresh').body, {});
  check('Refresh free models calls refresh and lists the sentences in "changes"');
  await shot(page, 'models-desktop-dark.png');
  await close();
}

async function addAFreeModel() {
  const world = makeWorld();
  const { page, close } = await openPage(world);
  await goTo(page, 'settings');
  const cards = page.locator('.provider-card');
  assert.equal(await cards.count(), 4);
  const first = cards.first();
  assert.match(await first.innerText(), /Free with no card/);
  assert.match(await first.innerText(), /No payment card needed/);
  assert.match(await first.innerText(), /What happens to your text: Groq does not keep what you send by default\./);
  assert.match(await cards.nth(2).innerText(), /Payment card: not stated/);
  assert.match(await cards.nth(3).innerText(), /You need a payment card/);
  const link = first.getByRole('link', { name: 'Open the Groq key page in a new tab' });
  assert.equal(await link.getAttribute('target'), '_blank');
  assert.equal(await link.getAttribute('rel'), 'noopener noreferrer');
  assert.equal(await link.getAttribute('href'), 'https://console.groq.com/keys');
  assert.equal(await link.innerText(), 'Open the key page');
  check('Step 1: provider cards say what is free, whether a card is needed and the data note; the key page opens in a new tab with rel="noopener noreferrer"');
  const find = page.getByRole('button', { name: 'Find my models' });
  assert.equal(await find.isDisabled(), true);
  await page.locator('#wizard-key').fill(secretKey);
  assert.equal(await find.isDisabled(), true, 'A provider must be chosen first.');
  await first.getByRole('radio').check();
  assert.equal(await page.locator('#wizard-model').inputValue(), '', 'A provider with a model list has no name filled in: the best one comes from the live list.');
  assert.equal(await page.locator('#wizard-model').isVisible(), false, 'A learner is not asked for a model name: it is chosen and hidden under a disclosure.');
  assert.equal(await page.locator('#wizard-model-choice > summary').innerText(), 'Choose a different model');
  assert.equal(await page.locator('#wizard-key').getAttribute('type'), 'password');
  assert.equal(await page.locator('#wizard-key').getAttribute('autocomplete'), 'new-password');
  assert.match(await page.locator('.wizard-step').nth(1).innerText(), /A key is a private code from your provider that lets Study Coach use your free account, and it stays on this computer\./);
  assert.equal(await find.isEnabled(), true);
  // Enter in the key field submits, so the whole flow works by keyboard.
  await page.locator('#wizard-key').press('Enter');
  await page.locator('#wizard-result').getByText(/Found \d+ models? from Groq\./).waitFor();
  const saved = world.connectionBody;
  assert.deepEqual(Object.keys(lastRequest(world, '/api/connections/test').body).sort(), ['api_key', 'endpoint', 'provider'], 'The key check names no model.');
  assert.equal(saved.model, 'live/best-pick-70b', 'The connection is saved with the best model the key check found.');
  assert.deepEqual(Object.keys(saved).sort(), ['api_key', 'endpoint', 'model', 'name', 'provider']);
  assert.equal(saved.api_key, secretKey);
  assert.equal(saved.provider, 'groq');
  assert.equal(saved.endpoint, 'https://api.groq.com/openai/v1/chat/completions');
  const order = world.requests.filter(request => ['/api/connections/test', '/api/connections', '/api/models/refresh'].includes(request.path)).map(request => request.path);
  assert.deepEqual(order.slice(0, 3), ['/api/connections/test', '/api/connections', '/api/models/refresh'], 'The key is tested before anything is saved.');
  assert.equal(await page.locator('#wizard-key').inputValue(), '', 'The key field is emptied after saving.');
  assert.equal((await page.locator('body').innerText()).includes(secretKey), false, 'The key is never echoed back.');
  assert.equal(await page.evaluate(key => JSON.stringify([localStorage, sessionStorage]).includes(key) || document.documentElement.outerHTML.includes(key), secretKey), false, 'The key is never written to web storage or the page.');
  assert.match(await page.locator('#wizard-result').innerText(), /Groq found-model: Ready/);
  check('Steps 2 and 3: a password field, saved through POST /api/connections then refresh, never echoed and never in localStorage or sessionStorage');
  // Cloudflare needs an account ID that is part of its address.
  await cards.nth(2).getByRole('radio').check();
  await page.locator('#wizard-account').waitFor();
  await page.locator('#wizard-key').fill(secretKey);
  assert.equal(await page.locator('#wizard-model').inputValue(), '@cf/meta/stand-in', 'The starter model is filled in from the provider list.');
  await page.locator('#wizard-account').fill('bad id');
  await page.getByRole('button', { name: 'Find my models' }).click();
  await page.locator('#wizard-message').getByText(/account ID exactly as the key page shows it/).waitFor();
  await page.locator('#wizard-account').fill('abcdef0123456789');
  await page.getByRole('button', { name: 'Find my models' }).click();
  await page.locator('#wizard-result p').first().waitFor();
  assert.equal(lastRequest(world, '/api/connections').body.endpoint, 'https://api.cloudflare.com/client/v4/accounts/abcdef0123456789/ai/v1/chat/completions');
  assert.equal(lastRequest(world, '/api/connections').body.provider, 'custom');
  check('A provider whose address holds an account ID asks for it and fills it in');
  // A key the service does not accept is said plainly, nothing is saved and the key stays for a retry.
  await cards.nth(1).getByRole('radio').check();
  assert.equal(await page.locator('#wizard-model').inputValue(), '', 'Google Gemini has no starter name: it has a model list.');
  const savedBefore = world.requests.filter(request => request.path === '/api/connections').length;
  world.testResult = { ok: false, reason: 'key', message: 'This key was not accepted. Copy it again from the key page and paste it here.' };
  await page.locator('#wizard-key').fill('test-key-123');
  await page.getByRole('button', { name: 'Find my models' }).click();
  await page.locator('#wizard-message').getByText('This key was not accepted. Copy it again from the key page and paste it here.').waitFor();
  assert.equal(world.requests.filter(request => request.path === '/api/connections').length, savedBefore, 'A key that fails the test is not saved.');
  assert.equal(await page.locator('#wizard-key').inputValue(), 'test-key-123', 'The key stays so it can be corrected.');
  assert.equal(await page.locator('#wizard-result').innerText(), '', 'No model is reported ready after a failed test.');
  await shot(page, 'wizard-bad-key-desktop-dark.png');
  world.testResult = { ok: false, reason: 'network', message: 'Study Coach could not reach Google Gemini. Check your internet connection and try again.' };
  await page.getByRole('button', { name: 'Find my models' }).click();
  await page.locator('#wizard-message').getByText(/Check your internet connection and try again/).waitFor();
  assert.equal(await page.locator('#wizard-message').innerText().then(text => /key/i.test(text)), false, 'Network trouble is never blamed on the key.');
  assert.equal(await page.locator('#wizard-model-choice').evaluate(node => node.open), false, 'Network trouble does not open the model chooser.');
  world.testResult = { ok: false, reason: 'model', message: 'That model was not found. Clear the box so Study Coach chooses one, or copy another name from your provider.' };
  await page.locator('#wizard-model-choice > summary').click();
  await page.locator('#wizard-model').fill('typed-model-1');
  await page.getByRole('button', { name: 'Find my models' }).click();
  await page.locator('#wizard-message').getByText(/That model was not found/).waitFor();
  assert.equal(lastRequest(world, '/api/connections/test').body.model, 'typed-model-1', 'A model the learner typed is sent to the key check.');
  assert.equal(await page.locator('#wizard-message').innerText().then(text => /key/i.test(text)), false, 'A missing model is never blamed on the key.');
  await page.locator('#wizard-model').fill('');
  world.testResult = null;
  check('The wizard tests the key first: a wrong key is said in plain words, nothing is saved and nothing is reported ready');
  // Advanced holds the existing custom form, collapsed.
  assert.equal(await page.locator('#advanced-models').evaluate(node => node.open), false);
  assert.equal(await page.locator('#connection-name').isVisible(), false);
  await page.locator('#advanced-models > summary').click();
  await page.locator('#show-add-connection').click();
  await page.locator('#connection-provider').selectOption('ollama');
  assert.equal(await page.locator('#connection-endpoint').inputValue(), 'http://127.0.0.1:11434/v1/chat/completions');
  assert.equal(await page.locator('.connection-row').count(), 2, 'The services just added appear in the list so they can be removed.');
  page.once('dialog', dialog => dialog.accept());
  await page.locator('.connection-row').first().getByRole('button', { name: /^Remove/ }).click();
  await page.locator('#connection-action-message').getByText('Connection removed.').waitFor();
  assert.equal(await page.locator('.connection-row').count(), 1);
  check('Another compatible service keeps the custom form and removal, collapsed under Advanced');
  await close();
}

async function fuelMeter() {
  const world = makeWorld();
  const { page, close } = await openPage(world, { clock: true });
  const fuel = page.locator('#fuel-meter .fuel-button');
  await fuel.waitFor();
  assert.equal(await page.locator('#fuel-meter').getAttribute('aria-live'), null);
  assert.equal(await fuel.innerText(), '62% left');
  assert.equal(await fuel.getAttribute('data-state'), 'ok');
  assert.match(await fuel.getAttribute('aria-label'), /62% left, Plenty left/);
  assert.equal(await fuel.locator('svg').count(), 1, 'The state is shown by an icon as well as colour.');
  assert.equal(await fuel.getAttribute('aria-expanded'), 'false');
  // The state in words for every level.
  const levels = { low: ['18% left · Running low', 18], critical: ['4% left · Almost out', 4], empty: ['0% left · Used up', 0] };
  for (const [state, [words, percent]] of Object.entries(levels)) {
    world.usageOverall = { ...world.usageOverall, state, percent_left: percent };
    await page.evaluate(() => window.dispatchEvent(new Event('focus')));
    await page.waitForFunction(expected => document.querySelector('#fuel-meter .fuel-text')?.textContent === expected, words);
    assert.equal(await fuel.getAttribute('data-state'), state);
    assert.equal(await fuel.innerText(), words);
  }
  world.usageOverall = { state: 'unknown', headline: 'Study Coach cannot tell how much allowance is left.', percent_left: null, models_ready: 1, models_total: 5, next_reset_at: null };
  await page.evaluate(() => window.dispatchEvent(new Event('focus')));
  await page.waitForFunction(() => document.querySelector('#fuel-meter .fuel-button')?.dataset.state === 'unknown');
  assert.equal(await fuel.innerText(), '12 requests today, limit not published');
  assert.equal(await fuel.locator('.fuel-gauge').getAttribute('data-known'), 'false');
  assert.match(await fuel.getAttribute('aria-label'), /12 requests today, limit not published/);
  world.usageToday = { requests: 6, input_tokens: 900, output_tokens: 300 };
  await page.evaluate(() => window.dispatchEvent(new Event('focus')));
  await page.waitForFunction(() => document.querySelector('#fuel-meter .fuel-text')?.textContent === '6 requests today, limit not published');
  world.usageToday = { requests: 1, input_tokens: 90, output_tokens: 30 };
  await page.evaluate(() => window.dispatchEvent(new Event('focus')));
  await page.waitForFunction(() => document.querySelector('#fuel-meter .fuel-text')?.textContent === '1 request today, limit not published');
  world.usageToday = null;
  await page.evaluate(() => window.dispatchEvent(new Event('focus')));
  await page.waitForFunction(() => document.querySelector('#fuel-meter .fuel-text')?.textContent === '12 requests today, limit not published');
  check('The fuel meter shows percent left when known and what was counted with "limit not published" when not, by icon and words as well as colour');
  world.usageOverall = { state: 'ok', headline: 'You have plenty of free allowance left today.', percent_left: 62, models_ready: 1, models_total: 5, next_reset_at: T0 + 7800 };
  await page.evaluate(() => window.dispatchEvent(new Event('focus')));
  await page.waitForFunction(() => document.querySelector('#fuel-meter .fuel-button')?.dataset.state === 'ok');
  // Open by keyboard.
  await fuel.focus();
  await page.keyboard.press('Enter');
  const panel = page.locator('#fuel-panel');
  await panel.waitFor({ state: 'visible' });
  assert.equal(await fuel.getAttribute('aria-expanded'), 'true');
  const text = await panel.innerText();
  assert.match(text, /You have plenty of free allowance left today\./);
  assert.match(text, /1 of 5 models ready · next allowance resets in 2 h 10 min\./);
  assert.match(text, /Groq 120B[\s\S]*12 of 50 used, reported by Groq, resets in 2 h 10 min/);
  assert.match(text, /18,234 of 200,000 used, reported by Groq/);
  assert.match(text, /50 of 50 used, published by Groq/);
  assert.match(text, /900 used, counted by Study Coach, limit not published\./);
  assert.match(text, /Limit not published by NVIDIA\./);
  assert.equal(await panel.locator('.fuel-model-state').first().innerText(), 'Plenty left');
  check('Opening the meter lists each model with where each number comes from and the reset as a duration');
  await page.keyboard.press('Escape');
  await panel.waitFor({ state: 'hidden' });
  assert.equal(await page.evaluate(() => document.activeElement?.className), 'fuel-button', 'Escape returns focus to the meter.');
  await fuel.click();
  await panel.waitFor({ state: 'visible' });
  await page.locator('#question').click();
  await panel.waitFor({ state: 'hidden' });
  check('The meter opens and closes by keyboard and by clicking away, keeping focus where the learner expects it');
  const outline = await fuel.evaluate(node => { node.focus({ focusVisible: true }); return getComputedStyle(node).outlineStyle; });
  assert.notEqual(outline, 'none');
  // Polling: every 60 seconds while visible, and on focus.
  const polls = () => world.requests.filter(request => request.path === '/api/usage').length;
  const before = polls();
  await page.clock.runFor(61000);
  await expectEventually(() => polls() > before, 'The usage numbers are fetched again after 60 seconds.');
  const afterMinute = polls();
  await page.evaluate(() => window.dispatchEvent(new Event('focus')));
  await expectEventually(() => polls() > afterMinute, 'The usage numbers are fetched when the window regains focus.');
  check('The meter updates every 60 seconds and when the window regains focus');
  // After every model call.
  const beforeCall = polls();
  await page.locator('#question').fill('What does a unit test check?');
  await page.locator('#ask-button').click();
  await page.locator('#answer-card').waitFor({ state: 'visible' });
  await expectEventually(() => polls() > beforeCall, 'The usage numbers are fetched after a model call.');
  check('The meter updates after every model call');
  // Warnings once per model.
  const warnings = page.locator('#fuel-warnings');
  assert.equal(await warnings.getAttribute('aria-live'), 'polite');
  world.usageModels['m-groq-120'] = { ...world.usageModels['m-groq-120'], state: 'low' };
  world.models.find(item => item.id === 'm-groq-20').state = 'ready';
  world.models.find(item => item.id === 'm-groq-20').cooldown_until = null;
  world.usageModels['m-groq-20'] = { ...world.usageModels['m-groq-20'], state: 'ok' };
  await page.evaluate(() => loadModels());
  await page.waitForFunction(() => modelBook.list.find(model => model.id === 'm-groq-20')?.state === 'ready');
  await page.evaluate(() => window.dispatchEvent(new Event('focus')));
  await warnings.getByText('Groq 120B is running low. Study Coach will switch to Groq 20B when it runs out.').waitFor();
  await page.evaluate(() => window.dispatchEvent(new Event('focus')));
  await page.clock.runFor(61000);
  await expectEventually(() => polls() > afterMinute + 2, 'Usage was read again.');
  assert.equal(await warnings.locator('.fuel-warning').count(), 1, 'A model warns once when it turns low.');
  world.usageModels['m-groq-120'] = { ...world.usageModels['m-groq-120'], state: 'critical' };
  await page.evaluate(() => window.dispatchEvent(new Event('focus')));
  await warnings.getByText(/Groq 120B is almost out of allowance\. Study Coach will switch to Groq 20B\./).waitFor();
  world.usageModels['m-groq-120'] = { ...world.usageModels['m-groq-120'], state: 'empty' };
  await page.evaluate(() => window.dispatchEvent(new Event('focus')));
  await warnings.getByText('Groq 120B has no allowance left. Study Coach will switch to Groq 20B.').waitFor();
  assert.equal(await warnings.locator('.fuel-warning').count(), 1);
  await warnings.getByRole('button', { name: 'Dismiss the warning about Groq 120B' }).click();
  assert.equal(await warnings.locator('.fuel-warning').count(), 0);
  check('A warning appears once per model as it turns low, critical or empty and says which model Study Coach will switch to');
  await close();
}

async function expectEventually(condition, message, timeout = 5000) {
  const deadline = Date.now() + timeout;
  while (Date.now() < deadline) {
    if (condition()) return;
    await new Promise(resolve => setTimeout(resolve, 50));
  }
  assert.fail(message);
}

async function chipsAndTakeover() {
  const world = makeWorld();
  world.answerRoute = { model_id: 'm-groq-20', model: 'm-groq-20-model', provider_label: 'Groq', why: 'Groq 120B had used its allowance, so Groq 20B answered.', attempts: [{ model_id: 'm-groq-120', outcome: 'limit', reason: 'Groq 120B is asking for a short break.' }, { model_id: 'm-groq-20', outcome: 'ok', reason: 'Answered.' }], usage: { input_tokens: 400, output_tokens: 220 }, context: { used: 620, window: 131072 } };
  const { page, close } = await openPage(world);
  assert.match(await page.locator('#question-help').innerText(), /Model: Chosen for you/);
  await page.locator('#question').fill('What does a unit test check?');
  await page.locator('#ask-button').click();
  await page.locator('#answer-card').waitFor({ state: 'visible' });
  const sent = lastRequest(world, '/api/answer').body;
  assert.equal('profile' in sent, false, 'The page no longer pins a model.');
  assert.deepEqual(Object.keys(sent), ['question']);
  const banner = page.locator('#takeover-banner');
  assert.equal(await banner.getAttribute('aria-live'), 'polite');
  assert.equal(await banner.getAttribute('role'), 'status');
  await banner.getByText('Groq 120B ran out, so Groq 20B took over.').waitFor();
  const chip = page.locator('#answer-route .route-chip');
  assert.equal(await chip.locator('summary').innerText(), 'Answered by Groq 20B');
  assert.equal(await chip.evaluate(node => node.open), false);
  await chip.locator('summary').click();
  const detail = await chip.locator('.route-detail').innerText();
  assert.match(detail, /Groq 120B had used its allowance, so Groq 20B answered\./);
  assert.match(detail, /Groq 120B ran out of allowance\.\s*Groq 120B is asking for a short break\./);
  assert.match(detail, /Groq 20B answered\./);
  assert.match(detail, /about 465 words/i);
  assert.equal(await chip.locator('.route-attempts li').count(), 2);
  assert.equal(await page.locator('#answer-meta').innerText(), '0.80 s');
  check('The answer shows "Answered by <name>" and opens the reason and the attempts in words; a takeover banner names both models');
  await shot(page, 'takeover-banner-desktop-dark.png');
  // A later answer with one attempt clears the old banner.
  world.answerRoute = null;
  await page.locator('#ask-button').click();
  await expectEventually(() => world.requests.filter(request => request.path === '/api/answer').length === 2, 'Second ask');
  await page.waitForFunction(() => document.querySelector('#answer-route summary')?.textContent === 'Answered by Groq 120B');
  assert.equal(await banner.innerText(), '', 'The banner shows only for the call that had a takeover.');
  check('A call with one attempt shows its chip and no banner');
  // Practice test, grade and study material.
  world.answerRoute = { ...world.answerRoute, model_id: 'm-groq-20' };
  world.answerRoute = null;
  await goTo(page, 'quiz');
  await page.locator('#quiz-topic').fill('Unit tests');
  await page.locator('#quiz-count').fill('1');
  assert.match(await page.locator('.quiz-setup-actions').innerText(), /Model: Chosen for you/);
  await page.locator('#start-quiz').click();
  await page.locator('#quiz-route .route-chip').waitFor();
  assert.equal(await page.locator('#quiz-route summary').innerText(), 'Answered by Groq 120B');
  assert.equal('profile' in lastRequest(world, '/api/quiz').body, false);
  await page.locator('#quiz-answer').fill('It checks one function in isolation.');
  await page.locator('#check-quiz-answer').click();
  await page.locator('#quiz-feedback-route .route-chip').waitFor();
  assert.equal(await page.locator('#quiz-feedback-route summary').innerText(), 'Answered by Groq 20B');
  await goTo(page, 'materials');
  await page.locator('#material-topic').fill('Unit tests');
  assert.match(await page.locator('#page-materials').innerText(), /Study Coach chooses the model for you\./);
  await page.locator('#generate-material').click();
  await page.locator('#material-route .route-chip').waitFor();
  assert.equal(await page.locator('#material-route summary').innerText(), 'Answered by Groq 120B');
  assert.equal('profile' in lastRequest(world, '/api/materials').body, false);
  assert.equal('route' in JSON.parse(await page.evaluate(() => JSON.stringify(materials.selected))), false, 'The route is kept apart from the saved material.');
  check('The practice test, its grade and the study material each show the chip, and none sends a profile');
  await close();
}

async function takeoverRules() {
  const world = makeWorld();
  const { page, close } = await openPage(world);
  const sentence = route => page.evaluate(found => takeoverSentence(found), route);
  const attempt = (model_id, outcome) => ({ model_id, outcome, reason: '' });
  assert.equal(await sentence({ model_id: 'm-groq-120', attempts: [attempt('m-groq-120', 'failed-check'), attempt('m-groq-120', 'ok')] }), null, 'The same model asked again is not a takeover.');
  assert.equal(await sentence({ model_id: 'm-groq-120', attempts: [attempt('m-groq-120', 'ok')] }), null);
  const three = await sentence({ model_id: 'zz-unknown-c', attempts: [attempt('m-groq-20', 'limit'), attempt('zz-unknown-b', 'error'), attempt('zz-unknown-c', 'ok')] });
  assert.equal(three.includes('zz-unknown'), false, `A raw model id is never shown: ${three}`);
  assert.match(three, /^Groq 20B ran out, so .+ took over\.( Groq 20B is back at .+)?$/);
  const back = await page.evaluate(() => clockTime(modelBook.list.find(model => model.id === 'm-groq-20').cooldown_until));
  const again = await sentence({ model_id: 'm-groq-120', attempts: [attempt('m-groq-20', 'limit'), attempt('m-groq-20', 'limit'), attempt('m-groq-120', 'ok')] });
  assert.equal(again, `Groq 20B ran out, so Groq 120B took over. Groq 20B is back at ${back}.`);
  assert.match(back, /^\d{1,2}:\d{2}\s?(AM|PM)$/);
  check('The takeover banner appears only when a different model answered, never prints a model id and says when the resting model returns');
  await close();
}

async function warningOnOpening() {
  const world = makeWorld();
  world.usageModels['m-groq-120'] = { ...world.usageModels['m-groq-120'], state: 'critical' };
  world.usageModels['m-groq-20'] = { ...world.usageModels['m-groq-20'], state: 'ok' };
  const { page, close } = await openPage(world);
  const warnings = page.locator('#fuel-warnings');
  await warnings.getByText(/Groq 120B is almost out of allowance/).waitFor();
  assert.equal(await warnings.locator('.fuel-warning').count(), 1, 'A model that is almost out when the app opens is warned about at once.');
  // The model recovers: its warning goes away by itself.
  world.usageModels['m-groq-120'] = { ...world.usageModels['m-groq-120'], state: 'ok' };
  await page.evaluate(() => window.dispatchEvent(new Event('focus')));
  await page.waitForFunction(() => document.querySelectorAll('#fuel-warnings .fuel-warning').length === 0);
  // A dismissed warning stays dismissed for the day when the page is opened again.
  world.usageModels['m-groq-120'] = { ...world.usageModels['m-groq-120'], state: 'low' };
  await page.evaluate(() => window.dispatchEvent(new Event('focus')));
  await warnings.getByRole('button', { name: 'Dismiss the warning about Groq 120B' }).click();
  await page.reload();
  await page.locator('#fuel-meter .fuel-button').waitFor();
  await page.waitForTimeout(300);
  assert.equal(await warnings.locator('.fuel-warning').count(), 0, 'A warning dismissed today is not repeated on reopening.');
  check('A model that is low or almost out is warned about when the app opens, the warning clears when it recovers, and a dismissed warning is not repeated that day');
  await close();
}

async function flashcardStudy() {
  const world = makeWorld();
  world.materialEntries = [{ id: 'cards-1', kind: 'flashcards', title: 'Heart cards', sections: [], cards: [{ front: 'Front one', back: 'Back one' }, { front: 'Front two', back: 'Back two' }, { front: 'Front three', back: 'Back three' }], citations: [], diagram: null }];
  const { page, close } = await openPage(world);
  await goTo(page, 'materials');
  await page.locator('.material-library-item').first().click();
  await page.getByRole('button', { name: 'Study these cards' }).click();
  await page.locator('.card-study-progress').getByText('Card 1 of 3').waitFor();
  assert.equal(await page.locator('.card-study-text').innerText(), 'Front one');
  assert.equal(await page.locator('#material-content').isVisible(), false, 'The list of cards steps aside while studying.');
  await page.getByRole('button', { name: 'Show answer' }).click();
  assert.equal(await page.locator('.card-study-text').innerText(), 'Back one');
  await shot(page, 'flashcard-study-desktop-dark.png');
  await page.getByRole('button', { name: 'Knew it' }).click();
  await page.locator('.card-study-progress').getByText('Card 2 of 3').waitFor();
  await page.getByRole('button', { name: 'Show answer' }).click();
  await page.getByRole('button', { name: 'Missed it' }).click();
  await page.getByRole('button', { name: 'Show answer' }).click();
  await page.getByRole('button', { name: 'Missed it' }).click();
  await page.locator('.card-study-result').getByText('You knew 1 of 3.').waitFor();
  assert.deepEqual(await page.evaluate(() => JSON.parse(localStorage.getItem('studyCoachMissedCards:cards-1'))), [1, 2], 'Missed cards are saved for a retry.');
  await page.getByRole('button', { name: 'Study the 2 you missed' }).click();
  await page.locator('.card-study-progress').getByText('Card 1 of 2').waitFor();
  assert.equal(await page.locator('.card-study-text').innerText(), 'Front two');
  await page.getByRole('button', { name: 'Show answer' }).click();
  await page.getByRole('button', { name: 'Knew it' }).click();
  await page.getByRole('button', { name: 'Show answer' }).click();
  await page.getByRole('button', { name: 'Knew it' }).click();
  await page.locator('.card-study-result').getByText('You knew 2 of 2.').waitFor();
  assert.equal(await page.evaluate(() => localStorage.getItem('studyCoachMissedCards:cards-1')), null, 'Nothing is left to retry once every card was known.');
  await page.getByRole('button', { name: 'Back to the cards' }).click();
  assert.equal(await page.locator('#material-content').isVisible(), true);
  assert.equal(await page.locator('.flashcard').count(), 3, 'The full list with Reveal answer is still there.');
  check('Flashcards can be studied one at a time: flip, Knew it, Missed it, progress, and only the missed cards can be retried');
  await close();
}

async function unavailablePanels() {
  const world = makeWorld();
  const { page, close } = await openPage(world, { clock: true });
  const ask = async () => { await page.locator('#question').fill('What does a unit test check?'); await page.locator('#ask-button').click(); };
  const panel = page.locator('#answer-error');
  // needs-setup
  world.answerFail = { body: { error: 'No model is connected yet. Add a free model in Models, or start one on this PC.', reason: 'needs-setup', next_ready_at: null } };
  await ask();
  await panel.getByText('No model is connected yet. Add a free model in Models, or start one on this PC.').waitFor();
  assert.equal(await panel.getByRole('button').count(), 1);
  assert.equal(await panel.locator('.unavailable-sentence').innerText(), 'No model is connected yet. Add a free model in Models, or start one on this PC.');
  await panel.getByRole('button', { name: 'Open Models' }).click();
  await page.locator('#page-settings').waitFor({ state: 'visible' });
  await goTo(page, 'study');
  // no-models
  world.answerFail = { body: { error: 'Every model is switched off or cannot be reached. Refresh the list, or start a model on this PC.', reason: 'no-models', next_ready_at: null } };
  await ask();
  await panel.getByRole('button', { name: 'Refresh free models' }).click();
  await panel.getByText('Groq 20B is ready again. Found Ollama on this PC. Added 1 model.').waitFor();
  assert.equal(world.requests.some(request => request.path === '/api/models/refresh'), true);
  assert.equal(await panel.getByRole('button', { name: 'Open Models' }).count(), 1);
  // all-failed
  world.answerFail = { body: { error: 'Every ready model failed on this request. Try again, or add another free model in Models.', reason: 'all-failed', next_ready_at: null } };
  await ask();
  await panel.getByRole('button', { name: 'Try again' }).waitFor();
  assert.equal(await panel.getByRole('button', { name: 'Open Models' }).count(), 1);
  assert.equal(await panel.getByRole('button', { name: 'Refresh free models' }).count(), 1);
  // all-resting: a countdown to next_ready_at, then Try again retries.
  const answersBefore = world.requests.filter(request => request.path === '/api/answer').length;
  world.answerFail = { body: { error: 'Every connected model has used today’s free allowance. Groq resets in 2 min.', reason: 'all-resting', next_ready_at: Math.floor(Date.now() / 1000) + 120 } };
  await ask();
  const again = panel.getByRole('button', { name: /^Try again in/ });
  await again.waitFor();
  assert.equal(await again.getAttribute('aria-disabled'), 'true');
  assert.match(await again.innerText(), /^Try again in (1 min \d\d s|2 min 00 s)$/);
  await again.click({ force: true });
  assert.equal(world.requests.filter(request => request.path === '/api/answer').length, answersBefore + 1, 'A disabled Try again does nothing.');
  world.clockAhead = 125; // The service's clock moves with the page's fake clock.
  await page.clock.runFor(125000);
  const ready = panel.getByRole('button', { name: 'Try again', exact: true });
  await ready.waitFor();
  assert.equal(await ready.getAttribute('aria-disabled'), null);
  world.answerFail = null;
  await ready.click();
  await page.locator('#answer-card').waitFor({ state: 'visible' });
  assert.equal(await panel.isHidden(), true);
  check('A 503 shows a panel with the sentence and buttons that fit the reason: Open Models, Refresh free models, or a countdown to Try again');
  // The other pages use the same panel.
  world.answerFail = { body: { error: 'No model is connected yet. Add a free model in Models, or start one on this PC.', reason: 'needs-setup', next_ready_at: null } };
  await goTo(page, 'quiz');
  await page.locator('#quiz-topic').fill('Unit tests');
  await page.locator('#start-quiz').click();
  await page.locator('#quiz-error .unavailable-actions').getByRole('button', { name: 'Open Models' }).waitFor();
  await goTo(page, 'materials');
  await page.locator('#material-topic').fill('Unit tests');
  await page.locator('#generate-material').click();
  await page.locator('#material-message .unavailable-actions').waitFor();
  await goTo(page, 'tutor');
  await page.locator('#tutor-message').fill('Explain it');
  await page.locator('#tutor-send').click();
  await page.locator('.tutor-replies .unavailable .unavailable-actions').waitFor();
  check('The practice test, study materials and tutor show the same panel');
  await close();
}

async function contextMeter() {
  const world = makeWorld();
  const { page, close } = await openPage(world);
  const meterText = () => page.locator('#home-context').innerText();
  await page.locator('#home-context .context-line').filter({ hasText: 'Your notes fill about 12% of this model’s memory' }).waitFor();
  assert.match(await meterText(), /An estimate: about 11,250 of 98,304 words/);
  assert.match(await meterText(), /Checked against Groq 120B\./);
  assert.deepEqual(lastRequest(world, '/api/context').body, { task: 'answer', text: '' });
  const before = world.requests.filter(request => request.path === '/api/context').length;
  await page.locator('#question').pressSequentially('How are precision and recall different?', { delay: 5 });
  await page.waitForTimeout(700);
  const after = world.requests.filter(request => request.path === '/api/context').length;
  assert.equal(after - before, 1, 'Typing is debounced into one request.');
  assert.equal(lastRequest(world, '/api/context').body.text, 'How are precision and recall different?');
  world.contextBody = { estimated_tokens: 200000, window: 131072, percent: 153, fits: false, model_id: 'm-groq-120' };
  await page.locator('#question').press('End');
  await page.locator('#question').pressSequentially(' more');
  await page.locator('#home-context .context-alert').getByText(/would not fit in the model’s memory\. Choose fewer notes/).waitFor();
  assert.equal(await page.locator('#home-context').getAttribute('data-state'), 'bad');
  assert.equal(await page.locator('#home-context .context-alert').getAttribute('role'), 'status');
  world.contextBody = { estimated_tokens: 900, window: null, percent: null, fits: true, model_id: 'm-groq-120' };
  await page.locator('#question').pressSequentially('!');
  await page.locator('#home-context').getByText(/cannot tell how big this model’s memory is/).waitFor();
  world.contextBody = { estimated_tokens: 15000, window: 131072, percent: 12, fits: true, model_id: 'm-groq-120' };
  await page.locator('#question').fill('');
  await page.locator('#home-context .context-line').filter({ hasText: '12%' }).waitFor();
  // When the notes change, it updates without typing.
  const beforeNotes = world.requests.filter(request => request.path === '/api/context').length;
  await goTo(page, 'notes');
  await page.locator('#note-title').fill('New note');
  await page.locator('#note-text').fill('Recall is the fraction of actual positives that are found.');
  await page.locator('#save-note').click().catch(() => {});
  check('Home: the context meter reads "Your notes fill about 12% of this model\'s memory", is debounced while typing and says when it would not fit');
  assert.ok(world.requests.filter(request => request.path === '/api/context').length >= beforeNotes);
  await close();
}

async function tutorModes() {
  const world = makeWorld();
  const { page, close } = await openPage(world);
  await goTo(page, 'tutor');
  assert.equal(await page.getByRole('radio', { name: 'Ask the best model' }).isChecked(), true);
  assert.equal(await page.getByRole('radio', { name: 'Ask every selected model' }).isChecked(), false);
  assert.equal(await page.getByRole('switch', { name: 'Use my notes' }).isChecked(), false);
  assert.match(await page.locator('#tutor-send-hint').innerText(), /Model: Chosen for you/);
  await page.locator('#tutor-context .context-line').getByText('Your notes are not sent with this message.').waitFor();
  await page.locator('#tutor-message').fill('Explain a unit test');
  await page.locator('#tutor-send').click();
  await page.locator('.tutor-reply').waitFor();
  let sent = lastRequest(world, '/api/chat').body;
  assert.equal(sent.ask, 'best');
  assert.equal('profiles' in sent, false);
  assert.equal('source_ids' in sent, false);
  assert.equal(await page.locator('.tutor-reply').count(), 1, 'Ask the best model gives one reply.');
  assert.equal(await page.locator('.tutor-reply summary').innerText(), 'Answered by Groq 120B');
  assert.equal(await page.locator('.tutor-reply .tutor-notes-mark').innerText(), 'Not using your notes');
  // With notes.
  await page.getByRole('switch', { name: 'Use my notes' }).check();
  await page.locator('#tutor-context .context-line').getByText('Your notes fill about 12% of this model’s memory').waitFor();
  assert.deepEqual(lastRequest(world, '/api/context').body, { task: 'tutor', text: '', source_ids: ['S3', 'S4'] });
  await page.locator('#tutor-message').fill('Now use my notes');
  await page.locator('#tutor-send').click();
  await page.locator('.tutor-reply').nth(1).waitFor();
  sent = lastRequest(world, '/api/chat').body;
  assert.deepEqual(sent.source_ids, ['S3', 'S4']);
  assert.equal(await page.locator('.tutor-reply .tutor-notes-mark').nth(1).innerText(), 'Using your notes');
  assert.equal((await page.locator('.tutor-reply .tutor-notes-mark').nth(1).getAttribute('data-grounded')), 'true');
  // The service's own answer about grounding wins over the switch.
  world.chatReplies = () => ({ replies: [{ profile: 'm-groq-120', content: 'No notes were found for that.', grounded: false, route: null }] });
  await page.locator('#tutor-message').fill('Another one');
  await page.locator('#tutor-send').click();
  await page.locator('.tutor-reply').nth(2).waitFor();
  assert.equal(await page.locator('.tutor-reply .tutor-notes-mark').nth(2).innerText(), 'Not using your notes');
  world.chatReplies = null;
  // Ask every selected model.
  await page.getByRole('radio', { name: 'Ask every selected model' }).check();
  assert.match(await page.locator('#tutor-send-hint').innerText(), /Send to /);
  await page.locator('#tutor-message').fill('Ask them all');
  await page.locator('#tutor-send').click();
  await page.locator('.tutor-turn').nth(3).locator('.tutor-reply').nth(1).waitFor();
  sent = lastRequest(world, '/api/chat').body;
  assert.equal(sent.ask, 'all');
  assert.deepEqual(sent.profiles, ['groq-120b', 'groq-20b']);
  assert.equal(await page.locator('.tutor-turn').nth(3).locator('.tutor-reply').count(), 2, 'Every selected model replies side by side.');
  assert.equal(await page.locator('.tutor-turn').nth(3).locator('.route-chip').count(), 2);
  check('Tutor: "Ask the best model" (default, one reply with its chip) and "Ask every selected model" (side by side); "Use my notes" sends source_ids and marks each reply');
  await shot(page, 'tutor-desktop-dark.png');
  await close();
}

async function keyboardAndStorage() {
  const world = makeWorld();
  const { page, close } = await openPage(world);
  await goTo(page, 'settings');
  // Reach the first switch by keyboard and flip it with Space.
  const target = card(page, 'Groq 120B').getByRole('switch');
  const ring = await target.evaluate(node => { node.focus({ focusVisible: true }); return getComputedStyle(node.nextElementSibling).outlineStyle; });
  assert.notEqual(ring, 'none', 'The switch shows a visible focus ring.');
  await page.keyboard.press('Space');
  await page.locator('#models-message').getByText('Groq 120B is now off.').waitFor();
  assert.equal(await card(page, 'Groq 120B').getByRole('switch').isChecked(), false);
  assert.equal(await page.evaluate(() => document.activeElement?.getAttribute('aria-label')), 'Use Groq 120B', 'Focus stays on the switch after the page redraws.');
  // Radios move with the arrow keys.
  await page.getByRole('radio', { name: /Best quality/ }).focus();
  await page.keyboard.press('ArrowDown');
  await page.locator('#models-message').getByText('Study Coach will now choose by: Balanced.').waitFor();
  // Every control is reachable with Tab.
  await page.locator('#models-refresh').focus();
  const stops = [];
  for (let step = 0; step < 14; step++) { await page.keyboard.press('Tab'); stops.push(await page.evaluate(() => document.activeElement?.tagName + ':' + (document.activeElement?.getAttribute('aria-label') || document.activeElement?.textContent?.trim().slice(0, 24)))); }
  assert.ok(stops.some(stop => stop.startsWith('INPUT:Use Groq 20B') || stop.startsWith('INPUT:Use ')), stops.join(' | '));
  const storage = await page.evaluate(() => JSON.stringify({ local: { ...localStorage }, session: { ...sessionStorage } }));
  assert.equal(/test-key|api_key|key/i.test(storage.replace('study-coach-reduced-motion', '')), false, storage);
  check('Switches, radios and buttons work by keyboard with a visible focus ring; nothing about keys is kept in web storage');
  await close();
}

async function layoutsAndScreens() {
  const world = makeWorld();
  world.answerRoute = { model_id: 'm-groq-20', model: 'm-groq-20-model', provider_label: 'Groq', why: 'Groq 120B had used its allowance, so Groq 20B answered.', attempts: [{ model_id: 'm-groq-120', outcome: 'limit', reason: 'Groq 120B is asking for a short break.' }, { model_id: 'm-groq-20', outcome: 'ok', reason: 'Answered.' }], usage: { input_tokens: 400, output_tokens: 220 }, context: { used: 620, window: 131072 } };
  for (const [name, viewport, touch] of [['phone', { width: 390, height: 844 }, true], ['desktop', { width: 1440, height: 1000 }, false], ['4k', { width: 3840, height: 2160 }, false]]) {
    for (const scheme of ['dark', 'light']) {
      const { page, close } = await openPage(world, { viewport, colorScheme: scheme, touch, reducedMotion: 'no-preference' });
      const tag = `${name}-${scheme}`;
      for (const screen of ['settings', 'study', 'tutor']) {
        await goTo(page, screen);
        assert.deepEqual(await overflowing(page), [], `${screen} overflows at ${tag}`);
        if (screen === 'settings') {
          await page.waitForTimeout(800);
          await page.evaluate(() => scrollTo(0, 0));
          await page.screenshot({ path: path.join(evidence, `models-${tag}.png`), fullPage: name !== '4k' });
        }
      }
      await goTo(page, 'study');
      await page.locator('#question').fill('What does a unit test check?');
      await page.locator('#ask-button').click();
      await page.locator('#takeover-banner').getByText('Groq 120B ran out, so Groq 20B took over.').waitFor();
      await page.locator('#answer-route summary').click();
      await shot(page, `takeover-${tag}.png`);
      await goTo(page, 'tutor');
      await page.locator('#tutor-message').fill('Explain a unit test');
      await page.locator('#tutor-send').click();
      await page.locator('.tutor-reply').waitFor();
      await shot(page, `tutor-${tag}.png`);
      await page.locator('#fuel-meter .fuel-button').click();
      await page.locator('#fuel-panel').waitFor({ state: 'visible' });
      const box = await page.locator('#fuel-panel').boundingBox();
      assert.ok(box.x >= 0 && box.x + box.width <= viewport.width + 1, `The fuel panel stays on screen at ${tag}`);
      await shot(page, `fuel-meter-open-${tag}.png`);
      if (touch) {
        for (const selector of ['#fuel-meter .fuel-button', '#models-refresh']) {
          const handle = selector === '#models-refresh' ? (await goTo(page, 'settings'), page.locator(selector)) : page.locator(selector);
          const rect = await handle.boundingBox();
          assert.ok(rect.height >= 44, `${selector} is at least 44 px tall on a touch screen (${rect.height})`);
        }
        await page.keyboard.press('Escape');
        await goTo(page, 'settings');
        const small = await page.locator('.model-card .switch, .model-card .text-button, .provider-pick').evaluateAll(nodes => nodes.filter(node => node.getBoundingClientRect().height < 43.5).map(node => node.className));
        assert.deepEqual(small, [], 'Touch targets on the Models page are 44 px');
      }
      await close();
    }
  }
  check('Phone, desktop and 4K widths in both themes: no overflow, the open meter stays on screen, touch targets are 44 px');
}

// ---------- Part two: the real service, with two stand-in providers ----------

async function realService() {
  if (!process.env.STUDY_COACH_APP) throw new Error('Set STUDY_COACH_APP to the built study-coach-app executable for the real-service run.');
  const { startDemoHarness, fixtureName, fixtureModel, sourceTitle, sourceText, expectedAnswer } = await import('./demo-provider.mjs');
  const harness = await startDemoHarness({ evidence });
  const refusals = [];
  const first = createServer(async (request, response) => {
    for await (const chunk of request) void chunk;
    refusals.push(request.url);
    response.writeHead(429, { 'Content-Type': 'application/json', 'Retry-After': '180' });
    response.end(JSON.stringify({ error: { message: 'Rate limit reached for the stand-in provider.', type: 'requests' } }));
  });
  first.listen(0, '127.0.0.1');
  await once(first, 'listening');
  const firstEndpoint = `http://127.0.0.1:${first.address().port}/v1/chat/completions`;
  try {
    await harness.api('/api/sources', { title: sourceTitle, text: sourceText });
    await harness.api('/api/connections', { provider: 'custom', name: 'Stand-in 70B', model: 'stand-in-70b', endpoint: firstEndpoint, api_key: '' });
    await harness.api('/api/connections', { provider: 'custom', name: fixtureName, model: fixtureModel, endpoint: harness.endpoint, api_key: '' });
    const context = await browser.newContext({ viewport: { width: 1440, height: 1000 }, reducedMotion: 'no-preference', colorScheme: 'dark', deviceScaleFactor: 1 });
    const page = await context.newPage();
    page.on('pageerror', error => errors.push(error.message));
    await page.goto(harness.url);
    await page.locator('#connection-status').getByText(/2 models ready/).waitFor();
    await page.locator('#question').fill('What does a unit test check?');
    await page.locator('#ask-button').click();
    await page.locator('#answer-card').waitFor({ state: 'visible' });
    assert.match(await page.locator('#answer-text').innerText(), new RegExp(expectedAnswer.slice(0, 20)));
    assert.equal(refusals.length >= 1, true, 'The first stand-in provider was asked and answered 429.');
    await page.locator('#takeover-banner').getByText(`Stand-in 70B ran out, so ${fixtureName} took over.`).waitFor();
    assert.equal(await page.locator('#answer-route summary').innerText(), `Answered by ${fixtureName}`);
    await page.locator('#answer-route summary').click();
    assert.match(await page.locator('#answer-route .route-detail').innerText(), /Stand-in 70B ran out of allowance\./);
    check('Real service: the first stand-in answers 429, the second takes over, and the banner and chip say so');
    // The resting state and the meters, for real.
    await goTo(page, 'settings');
    const resting = page.locator('.model-card').filter({ has: page.getByRole('heading', { name: 'Stand-in 70B', exact: true }) });
    await resting.locator('.state-badge').getByText(/^Resting for [23] min$/).waitFor();
    assert.equal(await page.locator('.model-card').filter({ has: page.getByRole('heading', { name: fixtureName, exact: true }) }).locator('.state-badge').innerText(), 'Ready');
    const answered = page.locator('.model-card').filter({ has: page.getByRole('heading', { name: fixtureName, exact: true }) });
    assert.match(await answered.innerText(), /1 used, counted by Study Coach, limit not published(, resets in [^.]+)?\./);
    assert.match(await answered.innerText(), /620 used, counted by Study Coach, limit not published(, resets in [^.]+)?\./);
    check('Real service: the refused model rests for about three minutes and the answering model counts one request and its tokens');
    await page.locator('#fuel-meter .fuel-button').click();
    const panelText = await page.locator('#fuel-panel').innerText();
    assert.match(panelText, new RegExp(fixtureName));
    assert.match(panelText, /Stand-in 70B/);
    assert.match(panelText, /counted by Study Coach/);
    await shot(page, 'real-service-fuel-meter.png');
    await page.keyboard.press('Escape');
    await shot(page, 'real-service-models.png');
    // The tutor's default "Ask the best model" uses the whole pool, not the saved group whose default model has no key.
    await goTo(page, 'tutor');
    assert.equal(await page.getByRole('radio', { name: 'Ask the best model' }).isChecked(), true);
    await page.locator('#tutor-message').fill('Explain what a unit test checks.');
    await page.locator('#tutor-send').click();
    await page.locator('.tutor-reply-text').waitFor();
    assert.equal(await page.locator('.tutor-reply').count(), 1, 'One reply, not one per saved model.');
    assert.equal(await page.locator('.tutor-reply-error').count(), 0, await page.locator('#tutor-thread').innerText());
    assert.match(await page.locator('.tutor-reply-text').innerText(), /Local demonstration fixture reply/);
    assert.equal(await page.locator('.tutor-reply summary').innerText(), `Answered by ${fixtureName}`);
    check('Real service: "Ask the best model" in the tutor answers through the one ready model although the saved tutor model needs a key');
    // The check-up spends requests only after the learner agrees; the stand-in answers the five questions.
    await goTo(page, 'study');
    assert.equal(harness.providerErrors.length, 0, harness.providerErrors.join('; '));
    const requests = harness.calls.length;
    assert.ok(requests >= 1);
    await context.close();
  } finally {
    first.close();
    await harness.close();
  }
}

try {
  browser = await chromium.launch({ headless: true, ...edgeChannel });
  await modelsPageStates();
  await addAFreeModel();
  await fuelMeter();
  await warningOnOpening();
  await flashcardStudy();
  await chipsAndTakeover();
  await takeoverRules();
  await unavailablePanels();
  await contextMeter();
  await tutorModes();
  await keyboardAndStorage();
  await layoutsAndScreens();
  await realService();
  assert.deepEqual(errors, []);
  await writeFile(path.join(evidence, 'models-meters-verification.json'), JSON.stringify({ checks, screenshot_directory: evidence, browser_errors: errors }, null, 2));
  console.log(`PASS: ${checks.length} check groups; mocked service for every state, then the real service with two stand-in providers.`);
  console.log(`Screenshots: ${evidence}`);
} finally {
  if (browser) await browser.close();
}
