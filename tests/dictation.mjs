// Hold-to-talk dictation in the main window and the Voice room. Edge's fake microphone supplies
// the sound; the Groq clip upload is answered by the test, so nothing leaves this PC. The real
// service, the real settings route and the real history run.
import assert from 'node:assert/strict';
import { mkdir } from 'node:fs/promises';
import path from 'node:path';
import { chromium, fixtureModel, fixtureName, startDemoHarness } from './demo-provider.mjs';
import { FAKE_KEY, launchOptions, overflowing, stubSpeech, trackMicrophone, voiceFrame, waitForState } from './voice-support.mjs';

const harness = await startDemoHarness({ evidence: process.env.STUDY_COACH_UI_EVIDENCE });
const evidence = harness.evidence;
await mkdir(evidence, { recursive: true });
const checks = [];
const check = name => checks.push(name);
const consoleLines = [];
let browser;

/** Counts the tones the page plays. */
function instrumentTones() {
  window.__tones = 0;
  const start = OscillatorNode.prototype.start;
  OscillatorNode.prototype.start = function (...args) { window.__tones += 1; return start.apply(this, args); };
}

try {
  await harness.api('/api/connections', { provider: 'custom', name: fixtureName, model: fixtureModel, endpoint: harness.endpoint, api_key: '' });
  const note = await harness.api('/api/sources', { title: 'Heart notes', text: 'The heart has four chambers.' });
  assert.ok(note.sources.some(source => source.title === 'Heart notes'));
  const groq = await harness.api('/api/connections', { provider: 'groq', name: 'Groq test', model: 'llama-test-8b', api_key: FAKE_KEY });
  const groqId = groq.profiles.find(profile => profile.name === 'Groq test').id;
  await harness.api('/api/models/preferences', { enabled: { [groqId]: false } });

  browser = await chromium.launch(launchOptions);
  let spoken = 'Dictated words';
  const open = async (options = {}) => {
    const context = await browser.newContext({ viewport: options.viewport || { width: 1440, height: 1000 }, permissions: ['microphone', 'clipboard-read', 'clipboard-write'], colorScheme: options.colorScheme || 'light' });
    await context.addInitScript(stubSpeech, { recognition: false });
    await context.addInitScript(trackMicrophone);
    await context.addInitScript(instrumentTones);
    context.uploads = [];
    context.voiceUploads = [];
    await context.route('**/api/dictation/transcribe', async route => {
      context.uploads.push(JSON.parse(route.request().postData()));
      const reply = await route.fetch({ url: `${harness.url}api/dictation/text`, postData: JSON.stringify({ text: spoken }) }).catch(() => null);
      if (reply) { await route.fulfill({ response: reply }); return; }
      await route.fulfill({ json: { text: spoken, engine: 'groq', saved: true, history: [] } });
    });
    await context.route('**/api/voice/transcribe', async route => {
      context.voiceUploads.push(JSON.parse(route.request().postData()));
      await route.fulfill({ json: { text: 'Spoken in the room' } });
    });
    const page = await context.newPage();
    page.errors = [];
    page.on('pageerror', error => page.errors.push(error.message));
    context.on('console', message => consoleLines.push(`${message.type()}: ${message.text()}`));
    await page.goto(`${harness.url}${options.hash || ''}`);
    await page.waitForFunction(() => window.dictation && window.dictation.settings && window.dictation.listening);
    return { context, page };
  };
  const pill = page => page.locator('#dictation-pill');
  const settle = page => page.waitForTimeout(250);
  const tap = async (page, key = 'ControlRight', ms = 90) => { await page.keyboard.down(key); await page.waitForTimeout(ms); await page.keyboard.up(key); };
  const live = page => page.locator('#dictation-live').innerText();
  const words = page => page.locator('#dictation-words').innerText();
  const savedEvents = page => page.evaluate(() => window.__inputs);
  const watchInputs = (page, selector) => page.evaluate(selector => { window.__inputs = 0; document.querySelector(selector).addEventListener('input', () => { window.__inputs += 1; }); }, selector);

  // ---- the settings the page starts from -------------------------------------------------
  let { context, page } = await open();
  const state = await harness.api('/api/dictation');
  assert.equal(state.settings.key, 'ControlRight');
  assert.equal(state.listening.engine, 'groq');
  assert.match(await page.locator('#dictation-who-line').innerText(), /Groq is listening/);
  assert.match(await page.locator('#dictation-who-line').innerText(), /deleted from this computer/);
  check('the page asks the service who listens and says it in one plain line');

  // ---- a short press or a chord does nothing ---------------------------------------------
  await page.locator('#question').fill('Why does the heart beat?');
  await page.locator('#question').focus();
  await tap(page, 'ControlRight', 120);
  await settle(page);
  assert.equal(await pill(page).isVisible(), false);
  assert.equal(context.uploads.length, 0);
  await page.keyboard.down('ControlRight');
  await page.keyboard.press('c');
  await page.waitForTimeout(600);
  assert.equal(await pill(page).isVisible(), false, 'Ctrl with another key never starts listening');
  await page.keyboard.up('ControlRight');
  await page.keyboard.down('ControlRight');
  await page.waitForTimeout(700);
  assert.equal(await pill(page).isVisible(), true);
  await page.keyboard.press('v');
  await settle(page);
  assert.equal(await pill(page).isVisible(), false, 'another key during listening cancels it');
  await page.keyboard.up('ControlRight');
  await settle(page);
  assert.equal(context.uploads.length, 0);
  assert.equal(await page.locator('#question').inputValue(), 'Why does the heart beat?');
  check('a press shorter than the threshold, or together with another key, does nothing');

  // ---- hold and release inserts at the cursor ---------------------------------------------
  await watchInputs(page, '#question');
  await page.evaluate(() => { const box = document.getElementById('question'); box.focus(); box.setSelectionRange(8, 8); });
  spoken = 'really';
  const tonesStart = await page.evaluate(() => window.__tones);
  await page.keyboard.down('ControlRight');
  await page.locator('#dictation-pill').waitFor({ state: 'visible' });
  assert.equal(await words(page), 'Listening. Let go to finish.');
  assert.equal(await page.locator('.dictation-meter').isVisible(), true);
  assert.match(await page.locator('#dictation-who').innerText(), /Groq is listening/);
  assert.equal(await live(page), 'Listening');
  await page.waitForTimeout(1400);
  await page.keyboard.up('ControlRight');
  await page.waitForFunction(() => document.getElementById('question').value.includes('really'));
  assert.equal(await page.locator('#question').inputValue(), 'Why does really the heart beat?');
  assert.ok((await savedEvents(page)) >= 1, 'the usual input event fires so counters update');
  assert.equal(context.uploads.length, 1);
  assert.match(context.uploads[0].mime, /^audio\//);
  assert.ok(context.uploads[0].audio_base64.length > 200);
  assert.match(await live(page), /Added: really/);
  assert.equal(await page.evaluate(() => document.activeElement.id), 'question');
  assert.equal(await page.evaluate(() => document.getElementById('question').selectionStart), 'Why does really'.length);
  assert.equal(await page.evaluate(() => window.__tones) - tonesStart, 2, 'one start cue and one stop cue');
  check('hold and release inserts at the cursor, keeps the rest, fires input and plays the two cues');

  // Selected text is what gets replaced; nothing else is.
  await page.evaluate(() => { const box = document.getElementById('question'); box.focus(); box.setSelectionRange(16, 25); });
  spoken = 'a lot';
  await page.keyboard.down('ControlRight');
  await page.waitForTimeout(1300);
  await page.keyboard.up('ControlRight');
  await page.waitForFunction(() => document.getElementById('question').value.includes('a lot'));
  assert.equal(await page.locator('#question').inputValue(), 'Why does really a lot beat?');
  check('only a selection is replaced');

  // ---- the other boxes -------------------------------------------------------------------
  for (const [hash, selector] of [['#tutor', '#tutor-message'], ['#notes', '#note-text']]) {
    await page.goto(`${harness.url}${hash}`);
    await page.waitForFunction(() => window.dictation && window.dictation.settings);
    await page.locator(selector).fill('Existing');
    await page.locator(selector).focus();
    spoken = 'and more';
    await page.keyboard.down('ControlRight');
    await page.waitForTimeout(1300);
    await page.keyboard.up('ControlRight');
    await page.waitForFunction(selector => document.querySelector(selector).value.includes('and more'), selector);
    assert.equal(await page.locator(selector).inputValue(), 'Existing and more', selector);
  }
  await page.goto(`${harness.url}#quiz`);
  await page.waitForFunction(() => window.dictation && window.dictation.settings);
  await page.locator('#open-navigator').click();
  await page.locator('#navigator-search').focus();
  spoken = 'voice';
  await page.keyboard.down('ControlRight');
  await page.waitForTimeout(1300);
  await page.keyboard.up('ControlRight');
  await page.waitForFunction(() => document.getElementById('navigator-search').value.includes('voice'));
  assert.equal(await page.locator('#navigator-search').inputValue(), 'voice');
  await page.locator('#close-navigator').click();
  await page.locator('#workspace-navigator').waitFor({ state: 'hidden' });
  check('the tutor message, the notes editor and the page finder take dictation too');

  // ---- double tap locks, one more tap finishes --------------------------------------------
  await page.goto(`${harness.url}#home`);
  await page.waitForFunction(() => window.dictation && window.dictation.settings);
  await page.locator('#question').fill('');
  await page.locator('#question').focus();
  spoken = 'locked words';
  const uploadsBefore = context.uploads.length;
  await tap(page);
  await page.waitForTimeout(120);
  await tap(page);
  await page.locator('#dictation-pill').waitFor({ state: 'visible' });
  assert.equal(await words(page), 'Listening. Tap Right Ctrl again to finish.');
  await page.waitForTimeout(1500);
  assert.equal(await words(page), 'Listening. Tap Right Ctrl again to finish.', 'listening continues with the key up');
  assert.equal(context.uploads.length, uploadsBefore);
  await tap(page);
  await page.waitForFunction(() => document.getElementById('question').value === 'locked words', null, { timeout: 8000 }).catch(async error => {
    console.error('DEBUG', JSON.stringify(await page.evaluate(() => ({ value: document.getElementById('question').value, state: window.dictation.state, words: document.getElementById('dictation-words').textContent, gesture: window.dictation.gesture.state, active: document.activeElement.id }))));
    throw error;
  });
  assert.equal(context.uploads.length, uploadsBefore + 1);
  check('two quick taps keep listening until one more tap');

  // ---- Esc cancels and inserts nothing -----------------------------------------------------
  await page.locator('#question').fill('Keep this');
  await page.locator('#question').focus();
  const beforeEsc = context.uploads.length;
  await page.keyboard.down('ControlRight');
  await page.locator('#dictation-pill').waitFor({ state: 'visible' });
  await page.waitForTimeout(500);
  await page.keyboard.press('Escape');
  await page.keyboard.up('ControlRight');
  await settle(page);
  assert.equal(await pill(page).isVisible(), false);
  assert.equal(context.uploads.length, beforeEsc);
  assert.equal(await page.locator('#question').inputValue(), 'Keep this');
  assert.match(await live(page), /cancelled/);
  await tap(page);
  await page.waitForTimeout(120);
  await tap(page);
  await page.locator('#dictation-pill').waitFor({ state: 'visible' });
  await page.keyboard.press('Escape');
  await settle(page);
  assert.equal(await pill(page).isVisible(), false, 'Esc also ends a locked session');
  assert.equal(context.uploads.length, beforeEsc);
  check('Esc cancels, sends nothing and leaves the text alone');

  // ---- no focused text box: Copy and Ask this on Home ---------------------------------------
  await page.goto(`${harness.url}#quiz`);
  await page.waitForFunction(() => window.dictation && window.dictation.settings);
  await page.evaluate(() => document.activeElement && document.activeElement.blur());
  spoken = 'What is a chamber?';
  await page.keyboard.down('ControlRight');
  await page.waitForTimeout(1300);
  await page.keyboard.up('ControlRight');
  await page.locator('#dictation-copy').waitFor({ state: 'visible' });
  assert.equal(await page.locator('#dictation-text').innerText(), 'What is a chamber?');
  assert.equal(await page.locator('#dictation-ask').isVisible(), true);
  assert.equal(await page.evaluate(() => document.activeElement.id), 'dictation-copy');
  await page.screenshot({ path: path.join(evidence, 'dictation-pill-result-1440-light.png') });
  await page.locator('#dictation-copy').click();
  assert.equal(await page.locator('#dictation-copy').innerText(), 'Copied');
  assert.equal(await page.evaluate(() => navigator.clipboard.readText()), 'What is a chamber?');
  await page.locator('#dictation-ask').click();
  await page.waitForFunction(() => document.getElementById('question').value.includes('What is a chamber?'));
  assert.equal(await pill(page).isVisible(), false);
  assert.match(await page.evaluate(() => location.hash), /home|^$/);
  check('with no text box the panel offers Copy and Ask this on Home');

  // ---- markup in a transcript stays plain text ---------------------------------------------
  const markup = '<img src=x onerror="window.__pwned=1"> <b>bold</b> <script>window.__pwned=2</script>';
  spoken = markup;
  await page.goto(`${harness.url}#quiz`);
  await page.waitForFunction(() => window.dictation && window.dictation.settings);
  await page.evaluate(() => document.activeElement && document.activeElement.blur());
  await page.keyboard.down('ControlRight');
  await page.waitForTimeout(1300);
  await page.keyboard.up('ControlRight');
  await page.locator('#dictation-copy').waitFor({ state: 'visible' });
  assert.equal(await page.locator('#dictation-text').innerText(), markup);
  assert.equal(await page.locator('#dictation-text').evaluate(node => node.children.length), 0);
  await page.locator('#dictation-close').click();
  await page.goto(`${harness.url}#settings`);
  await page.waitForFunction(() => window.dictation && window.dictation.settings);
  const rows = page.locator('#dictation-history li p');
  await rows.first().waitFor();
  assert.ok((await rows.allInnerTexts()).includes(markup));
  assert.equal(await page.locator('#dictation-history img, #dictation-history b, #dictation-history script, #dictation-text img').count(), 0);
  assert.equal(await page.evaluate(() => window.__pwned), undefined);
  await page.goto(`${harness.url}#home`);
  await page.waitForFunction(() => window.dictation && window.dictation.settings);
  await page.locator('#question').fill('');
  await page.locator('#question').focus();
  await page.keyboard.down('ControlRight');
  await page.waitForTimeout(1300);
  await page.keyboard.up('ControlRight');
  await page.waitForFunction(() => document.getElementById('question').value.length > 10);
  assert.equal(await page.locator('#question').inputValue(), markup);
  assert.equal(await page.evaluate(() => window.__pwned), undefined);
  check('a transcript containing markup stays plain text in the panel, the box and the history');

  // ---- the microphone button ----------------------------------------------------------------
  await page.goto(`${harness.url}#home`);
  await page.waitForFunction(() => window.dictation && window.dictation.settings);
  await page.locator('#question').fill('');
  spoken = 'clicked words';
  const mic = page.locator('.dictate-mic').first();
  const box = await mic.boundingBox();
  assert.ok(box.width >= 36 && box.height >= 36);
  assert.match(await mic.getAttribute('aria-label'), /^Dictate into: /);
  await mic.click();
  await page.locator('#dictation-pill').waitFor({ state: 'visible' });
  assert.equal(await mic.getAttribute('aria-pressed'), 'true');
  assert.match(await words(page), /Click the microphone again/);
  await page.waitForTimeout(1300);
  await mic.click();
  await page.waitForFunction(() => document.getElementById('question').value === 'clicked words');
  assert.equal(await mic.getAttribute('aria-pressed'), 'false');
  check('the microphone button beside the box does the same by click');

  // ---- sounds can be switched off, the key can be changed ------------------------------------
  await page.goto(`${harness.url}#settings`);
  await page.waitForFunction(() => window.dictation && window.dictation.settings);
  const tonesBefore = await page.evaluate(() => window.__tones);
  await page.locator('#dictation-sounds').uncheck();
  await page.locator('#dictation-message').filter({ hasText: 'Saved.' }).waitFor();
  await page.goto(`${harness.url}#home`);
  await page.waitForFunction(() => window.dictation && window.dictation.settings && !window.dictation.settings.sounds);
  await page.locator('#question').fill('');
  await page.locator('#question').focus();
  spoken = 'quiet words';
  const quietBase = await page.evaluate(() => window.__tones);
  await page.keyboard.down('ControlRight');
  await page.waitForTimeout(1300);
  await page.keyboard.up('ControlRight');
  await page.waitForFunction(() => document.getElementById('question').value === 'quiet words');
  assert.equal(await page.evaluate(() => window.__tones), quietBase, 'no cue plays with sounds off');
  assert.ok(tonesBefore >= 0);
  await page.goto(`${harness.url}#settings`);
  await page.waitForFunction(() => window.dictation && window.dictation.settings);
  await page.locator('#dictation-key').click();
  await page.keyboard.press('KeyQ');
  await page.locator('#dictation-message').filter({ hasText: 'used for typing' }).waitFor();
  await page.locator('#dictation-key').click();
  await page.keyboard.press('F8');
  await page.locator('#dictation-message').filter({ hasText: 'Saved.' }).waitFor();
  assert.match(await page.locator('#dictation-key').innerText(), /^F8/);
  assert.equal((await harness.api('/api/dictation')).settings.key, 'F8');
  await page.reload();
  await page.waitForFunction(() => window.dictation && window.dictation.settings && window.dictation.settings.key === 'F8');
  await page.goto(`${harness.url}#home`);
  await page.waitForFunction(() => window.dictation && window.dictation.settings);
  await page.locator('#question').fill('');
  await page.locator('#question').focus();
  const beforeKeys = context.uploads.length;
  await page.keyboard.down('ControlRight');
  await page.waitForTimeout(700);
  assert.equal(await pill(page).isVisible(), false, 'the old key no longer starts listening');
  await page.keyboard.up('ControlRight');
  spoken = 'new key words';
  await page.keyboard.down('F8');
  await page.locator('#dictation-pill').waitFor({ state: 'visible' });
  await page.waitForTimeout(1300);
  await page.keyboard.up('F8');
  await page.waitForFunction(() => document.getElementById('question').value === 'new key words');
  assert.equal(context.uploads.length, beforeKeys + 1);
  check('the key can be changed by pressing it, is saved, and is honoured after a reload');

  // ---- the Voice room answers the same key ---------------------------------------------------
  await page.goto(`${harness.url}#voice`);
  let frame = await voiceFrame(page);
  await frame.locator('#engine-name').filter({ hasText: 'Relay' }).waitFor();
  await page.evaluate(() => document.activeElement && document.activeElement.blur());
  await page.keyboard.down('F8');
  await waitForState(frame, 'Listening');
  await page.waitForTimeout(1200);
  await page.keyboard.up('F8');
  await frame.locator('.line.user .said').first().waitFor();
  assert.equal(context.voiceUploads.length, 1);
  assert.equal(await frame.locator('.line.user .said').first().innerText(), 'Spoken in the room');
  assert.equal(context.uploads.length, beforeKeys + 1, 'the main window did not also record');
  // With the keyboard inside the room itself the same key works.
  await frame.locator('body').click({ position: { x: 5, y: 5 } });
  await page.keyboard.down('F8');
  await waitForState(frame, 'Listening');
  await page.waitForTimeout(1200);
  await page.keyboard.up('F8');
  await page.waitForFunction(() => document.getElementById('voice-frame') !== null);
  await frame.waitForFunction(() => document.querySelectorAll('.line.user').length >= 2);
  assert.equal(context.voiceUploads.length, 2);
  check('the Voice room push-to-talk responds to the same key');
  assert.deepEqual(page.errors, []);
  await context.close();

  await harness.api('/api/dictation/settings', { key: 'ControlRight', sounds: true });

  // ---- motion levels, sizes, themes ------------------------------------------------------------
  for (const motion of ['full', 'reduced', 'off']) {
    ({ context, page } = await open());
    await page.evaluate(level => { document.documentElement.dataset.motion = level; }, motion);
    await page.locator('#question').focus();
    await page.keyboard.down('ControlRight');
    await page.locator('#dictation-pill').waitFor({ state: 'visible' });
    const meterShown = await page.locator('.dictation-meter').isVisible();
    assert.equal(meterShown, motion !== 'off', `the meter is ${motion === 'off' ? 'hidden' : 'shown'} at motion ${motion}`);
    const transition = await page.locator('.dictation-meter i').first().evaluate(node => getComputedStyle(node).transitionDuration);
    if (motion !== 'full') assert.match(transition, /^0s/, `no meter transition at ${motion}`);
    await page.waitForTimeout(500);
    await page.keyboard.press('Escape');
    await page.keyboard.up('ControlRight');
    await context.close();
  }
  check('the level meter and the panel follow the three motion levels');

  for (const [width, height, scheme] of [[390, 844, 'light'], [390, 844, 'dark'], [1440, 1000, 'light'], [1440, 1000, 'dark'], [360, 740, 'light'], [2560, 1440, 'dark']]) {
    ({ context, page } = await open({ viewport: { width, height }, colorScheme: scheme, hash: '#home' }));
    await page.locator('#question').focus();
    spoken = 'A shot of the panel';
    await page.keyboard.down('ControlRight');
    await page.locator('#dictation-pill').waitFor({ state: 'visible' });
    await page.waitForTimeout(400);
    assert.equal(await overflowing(page), false, `no sideways scroll at ${width}`);
    const pillBox = await pill(page).boundingBox();
    assert.ok(pillBox.x >= 0 && pillBox.x + pillBox.width <= width, `the panel fits at ${width}`);
    await page.screenshot({ path: path.join(evidence, `dictation-pill-listening-${width}-${scheme}.png`) });
    await page.keyboard.press('Escape');
    await page.keyboard.up('ControlRight');
    const micBox = await page.locator('.dictate-mic').first().boundingBox();
    if (width <= 400) assert.ok(micBox.width >= 44 && micBox.height >= 44, `the microphone button is 44 px at ${width}`);
    await page.goto(`${harness.url}#settings`);
    await page.waitForFunction(() => window.dictation && window.dictation.settings);
    await page.locator('#dictation-settings').scrollIntoViewIfNeeded();
    assert.equal(await overflowing(page), false, `the settings fit at ${width}`);
    for (const id of ['#dictation-key', '#dictation-mode', '#dictation-look', '#dictation-add-pair']) {
      const target = await page.locator(id).boundingBox();
      assert.ok(target.height >= 36, `${id} is tall enough at ${width}`);
      if (width <= 400) assert.ok(target.height >= 44, `${id} is 44 px tall at ${width}`);
    }
    await page.locator('#dictation-settings').screenshot({ path: path.join(evidence, `dictation-settings-${width}-${scheme}.png`) });
    await context.close();
  }
  check('the panel and the settings fit from 360 to 2560 px in both themes, with 44 px targets on a phone');

  // ---- word fixes in the settings ------------------------------------------------------------------
  ({ context, page } = await open({ hash: '#settings' }));
  await page.locator('#dictation-say').fill('pie thon');
  await page.locator('#dictation-write').fill('Python');
  await page.locator('#dictation-add-pair').click();
  await page.locator('#dictation-settings li').filter({ hasText: 'write “Python”' }).waitFor();
  await page.locator('#dictation-add-fillers').click();
  await page.locator('#dictation-settings li').filter({ hasText: 'Never write “um”' }).waitFor();
  const saved = await harness.api('/api/dictation');
  assert.deepEqual(saved.settings.replacements, [{ say: 'pie thon', write: 'Python' }]);
  assert.ok(saved.settings.removals.includes('um'));
  await page.locator('#dictation-clear').click();
  await page.locator('#dictation-clear-yes').click();
  await page.locator('#dictation-history li.muted').waitFor();
  assert.deepEqual((await harness.api('/api/dictation')).history, []);
  assert.deepEqual(page.errors, []);
  await context.close();
  check('word fixes and the history are edited and deleted from the settings');

  console.log(`PASS: ${checks.length} dictation checks (${checks.join('; ')}).`);
  console.log(`Screenshots: ${evidence}`);
} catch (error) {
  console.error(`Browser console during the failure:\n${consoleLines.filter(line => !line.startsWith('verbose')).slice(-20).join('\n')}`);
  throw error;
} finally {
  if (browser) await browser.close();
  await harness.close();
}
