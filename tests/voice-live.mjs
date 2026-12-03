// The Voice room with live speech to speech, against a local stand-in for the Gemini Live socket.
// The real service runs, with a saved Google connection holding a made-up key. Only the request
// for the short-lived token is answered by the test, so no key and no sound ever leaves this PC.
// The page's own Content-Security-Policy is rewritten for the stand-in socket; the real header is
// checked first.
import assert from 'node:assert/strict';
import { mkdir } from 'node:fs/promises';
import path from 'node:path';
import { chromium, startDemoHarness } from './demo-provider.mjs';
import { replySound, startFakeLive, waitFor } from './fake-live-socket.mjs';
import { FAKE_KEY, GEMINI_ADDRESS, holdMicrophone, instrumentSound, launchOptions, liveTracks, overflowing, readConversations, releaseMicrophone, stateWord, stubSpeech, trackMicrophone, voiceFrame, waitForState } from './voice-support.mjs';

const harness = await startDemoHarness({ evidence: process.env.STUDY_COACH_UI_EVIDENCE });
const evidence = harness.evidence;
await mkdir(evidence, { recursive: true });
const checks = [];
const check = name => checks.push(name);
const live = await startFakeLive();
const consoleLines = [];
const current = {};
let browser;
try {
  await harness.api('/api/connections', { provider: 'custom', name: 'Gemini test', model: 'gemini-test', endpoint: GEMINI_ADDRESS, api_key: FAKE_KEY });
  const note = await harness.api('/api/sources', { title: 'Heart notes', text: 'The heart has four chambers.' });
  const noteId = note.sources.find(source => source.title === 'Heart notes').id;

  browser = await chromium.launch(launchOptions);
  const context = await browser.newContext({ viewport: { width: 1440, height: 1000 }, permissions: ['microphone'] });
  await context.addInitScript(instrumentSound);
  await context.addInitScript(stubSpeech, { recognition: true });
  await context.addInitScript(trackMicrophone);
  let sessionGate = null;
  const sessionRequests = [];
  // The voice in the setup message is the one the real service has saved, read from its options,
  // so the stand-in socket sees what the page's picker chose.
  const setupFor = (mode, instruction, voice) => ({ setup: {
    model: 'models/gemini-3.8-live',
    generationConfig: { responseModalities: ['AUDIO'], speechConfig: { voiceConfig: { prebuiltVoiceConfig: { voiceName: voice } } } },
    systemInstruction: { parts: [{ text: instruction }] },
    realtimeInputConfig: { automaticActivityDetection: mode === 'push-to-talk' ? { disabled: true } : { silenceDurationMs: 700 } },
    inputAudioTranscription: {},
    outputAudioTranscription: {},
  } });
  // The real route would ask Google for the token, so the test answers it with the stand-in socket.
  await context.route('**/api/voice/session', async route => {
    const request = JSON.parse(route.request().postData());
    sessionRequests.push(request);
    if (sessionGate) await sessionGate;
    const voice = (await harness.api('/api/voice/options')).engines[0].voice;
    await route.fulfill({ json: {
      engine: 'gemini-live', mode: request.mode, model: 'gemini-3.8-live', url: live.address, token: live.token,
      expires_at: Math.floor(Date.now() / 1000) + 1200, session_seconds: 900,
      voice,
      setup: setupFor(request.mode, 'You are a patient voice tutor for anyone who studies.', voice),
      notes: { shared: request.source_ids ? request.source_ids.length : 0, trimmed: false },
    } });
  });
  const page = await context.newPage();
  const pageErrors = [];
  page.on('pageerror', error => pageErrors.push(error.message));
  context.on('console', message => consoleLines.push(`${message.type()}: ${message.text()}`));

  // The security headers: only the voice document may open the live socket.
  const main = await page.request.get(harness.url);
  const voiceDocument = await page.request.get(`${harness.url}voice`);
  assert.doesNotMatch(main.headers()['content-security-policy'], /wss:|googleapis/);
  assert.match(main.headers()['content-security-policy'], /connect-src 'self';/);
  assert.match(main.headers()['content-security-policy'], /frame-src 'self'/);
  assert.match(voiceDocument.headers()['content-security-policy'], /connect-src 'self' wss:\/\/generativelanguage\.googleapis\.com;/);
  assert.match(voiceDocument.headers()['content-security-policy'], /frame-ancestors 'self'/);
  assert.equal(main.headers()['permissions-policy'], 'microphone=(self)');
  assert.equal(voiceDocument.headers()['permissions-policy'], 'microphone=(self)');
  check('security headers per document');

  await page.goto(`${harness.url}#voice`);
  assert.match(await page.locator('#voice-frame').getAttribute('allow'), /microphone/);
  let frame = await voiceFrame(page);
  current.frame = frame;
  await frame.locator('#engine-name').filter({ hasText: 'Gemini Live' }).waitFor();
  assert.match(await frame.locator('#engine-leaves').innerText(), /voice.*Google/);
  assert.equal(await page.locator('#page-label').innerText(), 'Voice room');
  check('Voice room opens in a frame with the microphone allowed and names Gemini Live');

  // With the real policy the stand-in socket is blocked. The page says why and offers the relay,
  // but never starts it, and never listens, until the learner chooses it.
  await frame.locator('#hands-free').click();
  await frame.locator('#notice').filter({ hasText: /Live voice could not/ }).waitFor();
  const offer = await frame.locator('#notice-text').innerText();
  assert.match(offer, /talk through the relay instead/);
  assert.match(offer, /speech service/, 'the offer says what the relay sends away');
  assert.equal(await frame.locator('#notice-action').innerText(), 'Use the relay instead');
  assert.equal(live.sessions.length, 0);
  assert.match(await frame.locator('#engine-name').innerText(), /^Gemini Live/);
  await frame.waitForTimeout(400);
  assert.equal(await frame.evaluate(() => window.__speech.recognitions.length), 0, 'the browser speech service was not started');
  assert.equal(await liveTracks(frame), 0, 'the microphone was closed again');
  assert.equal(await frame.locator('#hands-free').getAttribute('aria-pressed'), 'false');
  await frame.locator('#notice-action').click();
  await waitForState(frame, 'Listening');
  assert.match(await frame.locator('#engine-name').innerText(), /^Relay/);
  assert.equal(await frame.evaluate(() => window.__speech.recognitions.at(-1).started), true);
  check('the real policy blocks other sockets; the relay is offered with what it sends away and starts only when chosen');

  // Now let the voice document reach the stand-in socket.
  await context.route(`${harness.url}voice`, async route => {
    const response = await route.fetch();
    const headers = response.headers();
    headers['content-security-policy'] = headers['content-security-policy'].replace("connect-src 'self'", `connect-src 'self' ws://127.0.0.1:${live.port}`);
    await route.fulfill({ response, headers });
  });
  await page.reload();
  frame = await voiceFrame(page);
  current.frame = frame;
  await frame.locator('#engine-name').filter({ hasText: 'Gemini Live' }).waitFor();
  await frame.locator('#hands-free').click();
  await waitFor(() => live.sessions.length === 1, 'the first live session');
  const session = live.current();
  await waitFor(() => session.setup, 'the setup message');
  assert.equal(session.setup.model, 'models/gemini-3.8-live');
  assert.deepEqual(session.setup.generationConfig.responseModalities, ['AUDIO']);
  assert.deepEqual(session.setup.inputAudioTranscription, {});
  assert.deepEqual(session.setup.outputAudioTranscription, {});
  assert.match(session.setup.systemInstruction.parts[0].text, /patient voice tutor/);
  assert.equal(session.messages[0].setup !== undefined, true, 'setup is the first message');
  assert.equal(live.refused.length, 0);
  assert.ok(session.request.url.includes(encodeURIComponent(live.token)) || session.request.url.includes(live.token.replace('/', '%2F')));
  await waitForState(frame, 'Listening');
  assert.equal(await frame.locator('#hands-free').getAttribute('aria-pressed'), 'true');
  assert.equal(sessionRequests.at(-1).source_ids, undefined);
  check('setup is the first message and the token is passed to the socket');

  // The microphone reaches the socket as 16 kHz 16-bit sound in blocks of 50 milliseconds.
  await waitFor(() => session.audio.length >= 12, 'microphone frames');
  for (const frameData of session.audio.slice(0, 12)) {
    assert.equal(frameData.mimeType, 'audio/pcm;rate=16000');
    assert.equal(Buffer.from(frameData.data, 'base64').length, 1600);
  }
  await waitFor(() => session.audio.some(frameData => Buffer.from(frameData.data, 'base64').some(byte => byte !== 0)), 'sound in the microphone frames', 20000);
  check('audio frames flow as 16 kHz 16-bit PCM');

  // The service transcribes the learner and replies with sound; both sides are captioned.
  const send = message => session.send(message);
  const chunk = milliseconds => ({ serverContent: { modelTurn: { parts: [{ inlineData: { mimeType: 'audio/pcm;rate=24000', data: replySound(milliseconds) } }] } } });
  send({ serverContent: { inputTranscription: { text: 'What is a ' } } });
  send({ serverContent: { inputTranscription: { text: 'chamber?' } } });
  for (let index = 0; index < 3; index++) send(chunk(300));
  send({ serverContent: { outputTranscription: { text: 'A chamber is a room ' } } });
  send({ serverContent: { outputTranscription: { text: 'in the heart.' } } });
  await frame.locator('.line.user .said').filter({ hasText: 'What is a chamber?' }).waitFor();
  await frame.locator('.line.tutor .said').filter({ hasText: 'A chamber is a room in the heart.' }).waitFor();
  await waitForState(frame, 'Speaking');
  const played = await frame.evaluate(() => window.__sound.started);
  assert.equal(played.length, 3);
  for (const piece of played) { assert.equal(piece.rate, 24000); assert.ok(piece.peak > 0.1, 'the reply is real sound'); }
  for (let index = 0; index < 2; index++) {
    assert.ok(Math.abs(played[index + 1].when - (played[index].when + played[index].duration)) < 0.001, 'replies play without gaps');
  }
  await waitForState(frame, 'Listening');
  check('reply audio plays gaplessly at 24 kHz and both sides are captioned');

  // An interruption stops the sound at once; what comes after it plays again.
  send({ serverContent: { interrupted: true } });
  await frame.waitForTimeout(100);
  for (let index = 0; index < 6; index++) send(chunk(400));
  await waitForState(frame, 'Speaking');
  const stoppedBefore = await frame.evaluate(() => window.__sound.stopped);
  send({ serverContent: { interrupted: true } });
  await waitForState(frame, 'Listening');
  assert.ok(await frame.evaluate(before => window.__sound.stopped > before, stoppedBefore), 'playing sound was stopped');
  const startedAfterInterrupt = await frame.evaluate(() => window.__sound.started.length);
  send(chunk(200));
  await waitForState(frame, 'Speaking');
  assert.equal(await frame.evaluate(() => window.__sound.started.length), startedAfterInterrupt + 1);
  await waitForState(frame, 'Listening');
  check('an interruption stops playback at once and later replies play');

  // The Escape key stops the tutor too, and the rest of that reply is thrown away.
  for (let index = 0; index < 6; index++) send(chunk(400));
  await waitForState(frame, 'Speaking');
  const stoppedByKey = await frame.evaluate(() => window.__sound.stopped);
  await frame.locator('body').press('Escape');
  await waitForState(frame, 'Listening');
  assert.ok(await frame.evaluate(before => window.__sound.stopped > before, stoppedByKey));
  const startedByKey = await frame.evaluate(() => window.__sound.started.length);
  send(chunk(300));
  await frame.waitForTimeout(300);
  assert.equal(await frame.evaluate(() => window.__sound.started.length), startedByKey, 'the rest of the stopped reply is not played');
  check('the Escape key stops the tutor');

  // The transcript and the usage are saved.
  send({ serverContent: { inputTranscription: { text: 'Thank you.' } } });
  send({ serverContent: { outputTranscription: { text: 'You are welcome.' } } });
  send({ usageMetadata: { promptTokenCount: 50, responseTokenCount: 20, totalTokenCount: 70 } });
  send({ serverContent: { turnComplete: true } });
  await frame.locator('#saved-note').filter({ hasText: 'Saved on this computer.' }).waitFor();
  const saved = await waitFor(async () => {
    const found = (await readConversations(harness.dataDir)).conversations;
    return found.some(conversation => conversation.turns.some(turn => turn.role === 'tutor' && turn.text === 'You are welcome.')) ? found : null;
  }, 'the saved transcript');
  assert.equal(saved.length, 1);
  assert.equal(saved[0].engine, 'gemini-live');
  assert.ok(saved[0].turns.some(turn => turn.role === 'user' && turn.text === 'What is a chamber?'));
  assert.ok(saved[0].turns.some(turn => turn.role === 'tutor' && turn.text === 'A chamber is a room in the heart.'));
  assert.ok(saved[0].turns.some(turn => turn.role === 'user' && turn.text === 'Thank you.'));
  const usage = await harness.api('/api/usage');
  const voiceEvent = usage.recent.find(event => event.task === 'voice');
  assert.equal(voiceEvent.input_tokens, 50);
  assert.equal(voiceEvent.output_tokens, 20);
  check('the transcript is saved to conversations.json and the usage is recorded');

  // The time limit shows a notice with a one-click restart.
  send({ goAway: { timeLeft: '5s' } });
  await frame.locator('#notice').filter({ hasText: /time limit/ }).waitFor();
  session.close();
  await frame.locator('#notice-text').filter({ hasText: /reached its time limit/ }).waitFor();
  assert.equal(await frame.locator('#notice-action').innerText(), 'Restart');
  await waitForState(frame, 'Ready');
  assert.equal(await frame.locator('#hands-free').getAttribute('aria-pressed'), 'false');
  await frame.locator('#notice-action').click();
  await waitFor(() => live.sessions.length === 2, 'the restarted session');
  await waitForState(frame, 'Listening');
  assert.equal(await frame.locator('#notice').isHidden(), true);
  assert.ok(live.sessions[0].closed);
  check('the time limit shows a notice and one click restarts the session');

  // Push-to-talk: sound flows only while the button is held, in one session.
  await frame.locator('#hands-free').click();
  await waitForState(frame, 'Ready');
  const talk = frame.locator('#talk');
  await talk.hover();
  await page.mouse.down();
  await waitFor(() => live.sessions.length === 3, 'the push-to-talk session');
  const pushed = live.current();
  await waitFor(() => pushed.activity.length === 1 && pushed.audio.length >= 4, 'activity start and sound');
  assert.equal(pushed.setup.realtimeInputConfig.automaticActivityDetection.disabled, true);
  assert.equal(await talk.getAttribute('aria-pressed'), 'true');
  await page.mouse.up();
  await waitFor(() => pushed.activity.length === 2, 'activity end');
  assert.deepEqual(pushed.activity, ['start', 'end']);
  await frame.waitForTimeout(250);
  const afterRelease = pushed.audio.length;
  await frame.waitForTimeout(500);
  assert.equal(pushed.audio.length, afterRelease, 'no sound is sent while the button is up');
  await talk.focus();
  await page.keyboard.down('Space');
  await waitFor(() => pushed.activity.length === 3, 'a second hold from the keyboard');
  await page.keyboard.up('Space');
  await waitFor(() => pushed.activity.length === 4, 'the second release');
  assert.equal(live.sessions.length, 3, 'push-to-talk keeps one session');
  check('push-to-talk sends sound only while held, by mouse and by keyboard');

  // Notes are shared only when ticked.
  await frame.locator('#end').click();
  await waitForState(frame, 'Ready');
  await frame.locator('#notes summary').click();
  await frame.locator('#notes-list label').filter({ hasText: 'Heart notes' }).locator('input').check();
  await frame.locator('#hands-free').click();
  await waitFor(() => live.sessions.length === 4, 'a session with notes');
  assert.deepEqual(sessionRequests.at(-1).source_ids, [noteId]);
  assert.equal(await frame.locator('#notes-summary').innerText(), '1 chosen');
  check('only ticked notes are named in the session request');

  // The Tutor voice panel: the service's table of voices, the saved choice, and the restart offer.
  const panel = frame.locator('#voice-panel');
  const picker = frame.locator('#live-voice');
  assert.equal(await panel.isVisible(), true);
  assert.equal(await frame.locator('#voice-title').innerText(), 'Tutor voice');
  assert.equal(await frame.locator('#voice-relay').isHidden(), true, 'the relay controls are hidden for live voice');
  assert.equal(await frame.locator('#relay-sample').isHidden(), true, 'no sample button where sampling costs a session');
  assert.equal(await picker.locator('option').count(), 30);
  assert.equal(await picker.inputValue(), 'Kore');
  assert.equal(await picker.locator('option[value="Kore"]').innerText(), 'Kore, firm');
  assert.match(await frame.locator('#live-voice-desc').innerText(), /^Kore sounds firm\./);
  assert.match(await frame.locator('#voice-when').innerText(), /from your next session/);
  assert.equal(await frame.locator('#voice-restart').isHidden(), true);
  check('the panel lists the thirty voices, preselects Kore and says when a change takes effect');

  const before = live.sessions.length;
  await picker.selectOption('Puck');
  await frame.locator('#voice-status').filter({ hasText: /^Saved\. Puck will speak from your next session/ }).waitFor();
  assert.equal((await harness.api('/api/voice/options')).engines[0].voice, 'Puck');
  assert.equal(live.sessions.length, before, 'changing the voice does not touch the open session');
  const restart = frame.locator('#voice-restart');
  await restart.waitFor();
  assert.equal(await restart.innerText(), 'Restart with this voice');
  await restart.click();
  await waitFor(() => live.sessions.length === before + 1, 'the restarted session');
  const puck = live.current();
  await waitFor(() => puck.setup, 'the setup message with the new voice');
  assert.equal(puck.setup.generationConfig.speechConfig.voiceConfig.prebuiltVoiceConfig.voiceName, 'Puck');
  await waitForState(frame, 'Listening');
  assert.equal(await restart.isHidden(), true, 'the offer goes away once the session uses the voice');
  await frame.locator('#voice-status').filter({ hasText: 'The tutor now speaks with Puck.' }).waitFor();
  check('a mid-session change offers "Restart with this voice" and the new session carries it to the socket');

  await picker.focus();
  await page.keyboard.press('ArrowDown');
  await frame.locator('#voice-status').filter({ hasText: /^Saved\./ }).waitFor();
  const byKeyboard = await picker.inputValue();
  assert.notEqual(byKeyboard, 'Puck');
  assert.equal((await harness.api('/api/voice/options')).engines[0].voice, byKeyboard);
  assert.equal(await picker.evaluate(node => node === document.activeElement), true);
  assert.notEqual(await picker.evaluate(node => getComputedStyle(node).outlineStyle), 'none', 'the focus ring is visible');
  check('the picker works from the keyboard and shows a focus ring');

  await context.route('**/api/voice/settings', route => route.fulfill({ status: 400, json: { error: 'That voice is not one the tutor can speak with. Choose one from the list.' } }));
  await picker.selectOption('Zephyr');
  await frame.locator('#voice-status.error').filter({ hasText: /not one the tutor can speak with/ }).waitFor();
  assert.equal(await picker.inputValue(), byKeyboard, 'a refused choice puts the picker back');
  await context.unroute('**/api/voice/settings');
  check('a refused voice shows the sentence and keeps the saved one');

  await picker.selectOption('Puck');
  await frame.locator('#voice-status').filter({ hasText: /^Saved\./ }).waitFor();
  await page.reload();
  frame = await voiceFrame(page);
  current.frame = frame;
  await frame.locator('#engine-name').filter({ hasText: 'Gemini Live' }).waitFor();
  assert.equal(await frame.locator('#live-voice').inputValue(), 'Puck', 'the choice survived a reload');
  await frame.locator('#hands-free').click();
  await waitFor(() => live.sessions.length === before + 2, 'a session after the reload');
  await waitForState(frame, 'Listening');
  await waitFor(() => live.current().setup, 'the setup message after the reload');
  assert.equal(live.current().setup.generationConfig.speechConfig.voiceConfig.prebuiltVoiceConfig.voiceName, 'Puck');
  check('the choice survives a reload and reaches the next session');

  // Layout: phone to 5K, light and dark, motion settings, 44 px targets.
  for (const [width, height] of [[360, 740], [768, 1024], [1440, 1000], [2560, 1440], [5120, 1440]]) {
    await page.setViewportSize({ width, height });
    await frame.waitForTimeout(150);
    assert.equal(await overflowing(frame), false, `the room fits at ${width}`);
    assert.equal(await overflowing(page), false, `the page fits at ${width}`);
    for (const id of ['#talk', '#hands-free', '#live-voice']) {
      const box = await frame.locator(id).boundingBox();
      assert.ok(box.height >= 44 && box.width >= 44, `${id} is at least 44 px at ${width}`);
    }
    await page.screenshot({ path: path.join(evidence, `voice-${width}.png`) });
  }
  await page.setViewportSize({ width: 1440, height: 1000 });
  await page.emulateMedia({ colorScheme: 'light' });
  const light = await frame.evaluate(() => getComputedStyle(document.body).backgroundColor);
  await page.emulateMedia({ colorScheme: 'dark' });
  const dark = await frame.evaluate(() => getComputedStyle(document.body).backgroundColor);
  assert.notEqual(light, dark);
  await page.emulateMedia({ reducedMotion: 'no-preference' });
  await frame.waitForFunction(() => document.documentElement.dataset.motion === 'full');
  assert.equal(await frame.locator('.ring-one').evaluate(node => getComputedStyle(node).animationName), 'ring');
  await page.emulateMedia({ reducedMotion: 'reduce' });
  await frame.waitForFunction(() => document.documentElement.dataset.motion === 'reduced');
  assert.equal(await frame.locator('.ring-one').evaluate(node => getComputedStyle(node).animationName), 'none');
  check('no overflow from 360 to 5120 px, 44 px controls, both themes, motion respected');

  // Leaving the page ends the conversation and releases the microphone.
  const last = live.current();
  await page.locator('.nav-item[data-page="notes"]').click();
  await waitFor(() => last.closed, 'the socket to close after leaving');
  check('leaving the page closes the live connection');

  // Leaving while the browser is still asking for the microphone must not turn it on afterwards.
  await page.goto(`${harness.url}#voice`);
  await page.reload();
  frame = await voiceFrame(page);
  current.frame = frame;
  await frame.locator('#engine-name').filter({ hasText: 'Gemini Live' }).waitFor();
  const sessionsBefore = live.sessions.length;
  const requestsBefore = sessionRequests.length;
  await holdMicrophone(frame);
  await frame.locator('#hands-free').click();
  await waitForState(frame, 'Connecting');
  await page.locator('.nav-item[data-page="notes"]').click();
  await frame.waitForTimeout(300);
  await releaseMicrophone(frame);
  await waitFor(async () => (await frame.evaluate(() => window.__mic.streams.length)) === 1, 'the late microphone');
  await frame.waitForTimeout(800);
  assert.equal(await liveTracks(frame), 0, 'the late microphone was closed');
  assert.equal(sessionRequests.length, requestsBefore, 'no session was asked for after the room was left');
  assert.equal(live.sessions.length, sessionsBefore);
  assert.equal(await frame.locator('#hands-free').getAttribute('aria-pressed'), 'false');
  assert.equal(await frame.locator('#notice').isHidden(), true, 'leaving is not an error');
  check('leaving while the microphone prompt is open leaves the microphone off');

  // The same while the session itself is still being set up.
  await page.goto(`${harness.url}#voice`);
  await page.reload();
  frame = await voiceFrame(page);
  current.frame = frame;
  await frame.locator('#engine-name').filter({ hasText: 'Gemini Live' }).waitFor();
  let openSession;
  sessionGate = new Promise(resolve => { openSession = resolve; });
  const connectingRequests = sessionRequests.length;
  await frame.locator('#hands-free').click();
  await waitFor(() => sessionRequests.length === connectingRequests + 1, 'the session request');
  await page.locator('.nav-item[data-page="notes"]').click();
  await waitFor(async () => (await liveTracks(frame)) === 0, 'the microphone to close as soon as the room is left');
  openSession();
  sessionGate = null;
  await frame.waitForTimeout(1000);
  assert.equal(live.sessions.length, sessionsBefore, 'no live connection was opened after the room was left');
  assert.equal(await liveTracks(frame), 0);
  assert.equal(await frame.locator('#hands-free').getAttribute('aria-pressed'), 'false');
  assert.equal(await stateWord(frame), 'Ready');
  assert.equal(await frame.locator('#notice').isHidden(), true);
  check('leaving while the session is still connecting never opens the live connection or the microphone');

  assert.deepEqual(pageErrors, []);
  console.log(`PASS: ${checks.length} voice room live checks (${checks.join('; ')}).`);
  console.log(`Screenshots: ${evidence}`);
} catch (error) {
  if (current.frame) console.error('The page showed:', await current.frame.locator('#state-word').innerText().catch(() => '?'), '|', await current.frame.locator('#notice-text').innerText().catch(() => '?'));
  console.error(`Browser console during the failure:\n${consoleLines.slice(-20).join('\n')}`);
  throw error;
} finally {
  if (browser) await browser.close();
  await live.close();
  await harness.close();
}
